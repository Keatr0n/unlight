//! AI Denoise: pick a strength, look at a sample of the result next to the original, see how
//! long it will take on this machine, and send it off to run in the background.

use super::{button_row, title};
use crate::{
    action::Action,
    denoise::{ModelState, cancel_run},
    state::{
        AppState, Effect,
        denoise::{DenoiseForm, DenoiseRun, Preview, PreviewImages, Quality, describe_duration},
        transfer::count_of,
    },
    ui::{
        theme,
        widgets::{
            controls::{note, progress_bar, segmented, text_button},
            slider::{Slider, Spec},
        },
    },
};
use eframe::egui::{
    self, Color32, ColorImage, Id, Image, Rect, RichText, Sense, TextureHandle, TextureOptions, Ui,
    pos2, vec2,
};

const WIDTH: f32 = 520.0;
const PREVIEW_HEIGHT: f32 = 300.0;
const STRENGTH: Spec = Spec::amount("Strength", 100.0).named("Denoise Strength");
const QUALITIES: [(Quality, &str); 2] = [(Quality::Fast, "Fast"), (Quality::Best, "Best")];

/// The two pictures as textures, remade when the preview or the strength changes.
#[derive(Clone)]
struct Shown {
    serial: u64,
    strength: u32,
    before: TextureHandle,
    after: TextureHandle,
}

fn texture(ui: &Ui, name: &str, preview: &PreviewImages, pixels: &[u8]) -> TextureHandle {
    let size = [preview.width as usize, preview.height as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, pixels);
    ui.ctx().load_texture(name, image, TextureOptions::LINEAR)
}

/// The result at `strength`, as the original moved that far towards the cleaned picture.
fn blended(preview: &PreviewImages, strength: f32) -> Vec<u8> {
    preview
        .before
        .iter()
        .zip(&preview.after)
        .map(|(before, after)| {
            let (before, after) = (f32::from(*before), f32::from(*after));
            (before + (after - before) * strength)
                .round()
                .clamp(0.0, 255.0) as u8
        })
        .collect()
}

fn shown(ui: &mut Ui, preview: &PreviewImages, strength: f32) -> Shown {
    let id = Id::unique("denoise preview textures");
    let bucket = strength.round() as u32;
    if let Some(found) = ui.data(|data| data.get_temp::<Shown>(id))
        && found.serial == preview.serial
        && found.strength == bucket
    {
        return found;
    }
    let before = texture(ui, "denoise before", preview, &preview.before);
    let after = texture(
        ui,
        "denoise after",
        preview,
        &blended(preview, strength / 100.0),
    );
    let made = Shown {
        serial: preview.serial,
        strength: bucket,
        before,
        after,
    };
    ui.data_mut(|data| data.insert_temp(id, made.clone()));
    made
}

/// The middle of the sample at full size, which is how noise has to be judged. Pressing and
/// holding shows the original.
fn preview_picture(ui: &mut Ui, preview: &PreviewImages, strength: f32) {
    let textures = shown(ui, preview, strength);
    let size = vec2(
        (preview.width as f32).min(WIDTH),
        (preview.height as f32).min(PREVIEW_HEIGHT),
    );
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, size.y), Sense::click_and_drag());
    let held = response.is_pointer_button_down_on();
    let source = if held {
        &textures.before
    } else {
        &textures.after
    };
    let (fraction_x, fraction_y) = (
        size.x / preview.width as f32,
        size.y / preview.height as f32,
    );
    let uv = Rect::from_min_max(
        pos2((1.0 - fraction_x) / 2.0, (1.0 - fraction_y) / 2.0),
        pos2((1.0 + fraction_x) / 2.0, (1.0 + fraction_y) / 2.0),
    );
    let picture = Rect::from_center_size(rect.center(), size);
    ui.painter().rect_filled(rect, 4.0, theme::PANEL_DEEP);
    Image::new(source).uv(uv).paint_at(ui, picture);
    let caption = if held { "Original" } else { "Denoised" };
    let label = ui
        .painter()
        .layout_no_wrap(caption.to_owned(), theme::small(), Color32::WHITE);
    let tag = Rect::from_min_size(
        picture.left_top() + vec2(6.0, 6.0),
        label.size() + vec2(10.0, 4.0),
    );
    ui.painter()
        .rect_filled(tag, 3.0, Color32::from_black_alpha(160));
    ui.painter()
        .galley(tag.min + vec2(5.0, 2.0), label, Color32::WHITE);
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
    note(ui, "Press and hold the picture to see the original.");
}

fn model_section(ui: &mut Ui, state: &mut AppState, quality: Quality) -> bool {
    match state.denoise.model_state(quality) {
        ModelState::Ready => true,
        ModelState::Missing { prompt } => {
            note(ui, &prompt);
            ui.add_space(theme::GRID);
            if text_button(ui, "Download", false, WIDTH).clicked() {
                state.denoise.download(quality);
            }
            false
        }
        ModelState::Downloading(progress) => {
            note(ui, "Downloading the model…");
            let fraction =
                (progress.total > 0).then(|| progress.done as f32 / progress.total as f32);
            progress_bar(ui, fraction, WIDTH);
            ui.add_space(theme::GRID);
            if text_button(ui, "Cancel Download", false, WIDTH).clicked() {
                state.denoise.cancel_download();
            }
            false
        }
        ModelState::Unavailable => {
            note(ui, "AI Denoise isn't available.");
            false
        }
    }
}

fn estimate_line(state: &mut AppState, form: &DenoiseForm, seconds_per_tile: f32) -> String {
    let seconds: f32 = form
        .sources
        .iter()
        .filter_map(|source| {
            state
                .denoise
                .estimate(form.quality, source.size, seconds_per_tile)
        })
        .sum();
    let photos = count_of(form.sources.len(), "photo", "photos");
    format!(
        "{photos}: {}, measured on this computer. You can keep editing meanwhile.",
        describe_duration(seconds)
    )
}

fn form_view(ui: &mut Ui, state: &mut AppState) {
    let Some(mut form) = state.denoise_form.take() else {
        return;
    };
    let heading = match form.sources.len() {
        1 => "Denoise".to_owned(),
        count => format!("Denoise {count} Photos"),
    };
    title(ui, WIDTH, &heading);
    if segmented(ui, &mut form.quality, &QUALITIES) {
        form.preview = Preview::None;
    }
    note(
        ui,
        match form.quality {
            Quality::Fast => "Several times quicker. A 124 MB model.",
            Quality::Best => {
                "The larger model: a little more fine detail, several times slower. A 468 MB model."
            }
        },
    );
    ui.add_space(theme::GRID * 2.0);

    let ready = model_section(ui, state, form.quality);
    if let Some(message) = &state.denoise.message {
        ui.label(RichText::new(message).color(theme::ERROR));
    }
    if ready {
        if form.preview == Preview::None
            && !state.denoise.previewing(form.quality)
            && let Some(first) = form.sources.first()
        {
            state.denoise.start_preview(&first.path, form.quality);
            form.preview = Preview::Working;
        }
        let mut retry = false;
        match &form.preview {
            Preview::Ready(images) => {
                preview_picture(ui, images, form.strength);
                ui.add_space(theme::GRID);
            }
            Preview::Failed(message) => {
                ui.label(
                    RichText::new(format!("The preview failed: {message}")).color(theme::ERROR),
                );
                ui.add_space(theme::GRID);
                retry = text_button(ui, "Try Again", false, WIDTH).clicked();
            }
            Preview::None | Preview::Working => {
                note(ui, "Making a preview from the middle of the photo…");
                progress_bar(ui, None, WIDTH);
            }
        }
        if retry {
            form.preview = Preview::None;
        }
        ui.add_space(theme::GRID * 2.0);
        Slider::new(&STRENGTH, &mut form.strength, 100.0).show(ui);
        ui.add_space(theme::GRID);
        if let Preview::Ready(images) = &form.preview {
            let line = estimate_line(state, &form, images.seconds_per_tile);
            note(ui, &line);
        }
        note(
            ui,
            "The result is a new file beside the original, named with -Denoised.",
        );
    }
    ui.add_space(theme::GRID * 3.0);

    let preview_ready = matches!(form.preview, Preview::Ready(_));
    let label = match form.sources.len() {
        1 => "Denoise".to_owned(),
        count => format!("Denoise {count} Photos"),
    };
    let buttons: Vec<(&str, bool)> = if ready && preview_ready {
        vec![("Cancel", false), (&label, true)]
    } else {
        vec![("Cancel", false)]
    };
    let clicked = button_row(ui, WIDTH, &buttons);
    state.denoise_form = Some(form);
    match clicked {
        Some(0) => state.apply(Action::Cancel),
        Some(1) => {
            let total = state
                .denoise_form
                .as_ref()
                .map_or(0, |form| form.sources.len());
            state.denoise_run = Some(DenoiseRun {
                total,
                ..DenoiseRun::default()
            });
            state.effects.push(Effect::StartDenoise);
        }
        _ => {}
    }
}

/// What is left on screen when a run had photos that didn't work, with the reasons.
fn summary_view(ui: &mut Ui, state: &mut AppState, run: &DenoiseRun) {
    title(ui, WIDTH, "Denoise finished");
    let worked = run.total.saturating_sub(run.failures.len());
    note(
        ui,
        &format!(
            "{worked} of {} photos denoised, {} didn't work:",
            run.total,
            run.failures.len()
        ),
    );
    ui.add_space(theme::GRID);
    for failure in &run.failures {
        ui.label(RichText::new(failure).color(theme::ERROR));
    }
    ui.add_space(theme::GRID * 3.0);
    if button_row(ui, WIDTH, &[("Done", true)]).is_some() {
        state.denoise_run = None;
        state.dialog = None;
    }
}

fn run_view(ui: &mut Ui, state: &mut AppState, run: &DenoiseRun) {
    if run.finished {
        return summary_view(ui, state, run);
    }
    title(ui, WIDTH, "Denoising");
    let current = if run.current.is_empty() {
        "Starting…"
    } else {
        &run.current
    };
    ui.label(RichText::new(current).color(theme::TEXT_DIM));
    ui.add_space(theme::GRID * 2.0);
    let finished = (run.done as f32 + run.fraction) / run.total.max(1) as f32;
    progress_bar(ui, Some(finished), WIDTH);
    ui.add_space(theme::GRID);
    note(ui, &format!("{} of {} done", run.done, run.total));
    for failure in &run.failures {
        ui.label(RichText::new(failure).color(theme::ERROR));
    }
    ui.add_space(theme::GRID * 3.0);
    match button_row(
        ui,
        WIDTH,
        &[("Run in Background", false), ("Cancel", false)],
    ) {
        Some(0) => state.dialog = None,
        Some(1) => cancel_run(state),
        _ => {}
    }
}

pub(super) fn show(ui: &mut Ui, state: &mut AppState) {
    ui.set_width(WIDTH);
    match state.denoise_run.clone() {
        Some(run) => run_view(ui, state, &run),
        None => form_view(ui, state),
    }
}
