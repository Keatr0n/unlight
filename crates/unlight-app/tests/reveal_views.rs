//! What the Alt views actually show: pixel checks on synthetic photos, and on real raws a set
//! of PNGs to look at, written to `~/.cache/unlight-wt/shots/develop/reveal` or wherever
//! `UNLIGHT_REVEAL_SHOTS` points. The real-raw tests skip without `UNLIGHT_SAMPLES`.

mod support;

use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use image::{RgbaImage, imageops};
use std::{env, fs, path::PathBuf, time::Duration};
use support::{WINDOW, app, editing_raw, live, sample, settle, synthetic_raw};
use unlight_app::{
    action::Action,
    app::App,
    state::{Tool, local::MaskKind, sections::Section, view::Zoom},
};
use unlight_raw::RawImage;

type TestHarness = Harness<'static, App>;

fn hold(harness: &TestHarness, modifiers: Modifiers) {
    harness.event(Event::ModifiersChanged(modifiers));
}

fn button(harness: &TestHarness, pos: Pos2, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

fn photo_rect(harness: &TestHarness) -> Rect {
    harness
        .state()
        .viewport
        .photo_rect
        .expect("a photo on screen")
}

fn crop_photo(harness: &mut TestHarness) -> RgbaImage {
    let rect = photo_rect(harness);
    let frame = harness.render().expect("frame");
    imageops::crop_imm(
        &frame,
        rect.left().round() as u32,
        rect.top().round() as u32,
        rect.width().round() as u32,
        rect.height().round() as u32,
    )
    .to_image()
}

/// The photo as shown, with nothing held.
fn plain(harness: &mut TestHarness) -> RgbaImage {
    harness.run_steps(4);
    crop_photo(harness)
}

/// Holds Alt on the slider named `label` with only `section` open, and returns what the photo
/// area shows meanwhile. `None` as the section is for sliders in a tool's panel.
fn alt_view(harness: &mut TestHarness, section: Option<Section>, label: &str) -> RgbaImage {
    harness.state_mut().state.open_sections.clear();
    if let Some(section) = section {
        harness.state_mut().state.set_section_open(section, true);
    }
    harness.run_steps(4);
    let at = harness.get_by_label(label).rect().center();
    harness.hover_at(at);
    harness.step();
    hold(harness, Modifiers::ALT);
    button(harness, at, true);
    for _ in 0..40 {
        harness.step();
        let ready = harness.state().viewport.reveal_tag.is_some();
        if ready {
            break;
        }
    }
    assert!(
        harness.state().viewport.reveal_tag.is_some(),
        "{label} has no view"
    );
    harness.run_steps(60);
    let shown = crop_photo(harness);
    if env::var_os("UNLIGHT_REVEAL_SHOTS").is_some() {
        shown
            .save(shots_dir().join(format!("test_{}.png", label.replace(' ', "_"))))
            .expect("writing");
    }
    button(harness, at, false);
    hold(harness, Modifiers::NONE);
    harness.run_steps(4);
    shown
}

/// Where the tag naming the view sits, which isn't part of the view.
fn under_tag(x: u32, y: u32) -> bool {
    x < 300 && y < 40
}

fn luma(pixel: &image::Rgba<u8>) -> f32 {
    (f32::from(pixel.0[0]) + f32::from(pixel.0[1]) + f32::from(pixel.0[2])) / 3.0
}

/// Mean brightness of the part of an image between two corners given as shares of its size.
fn mean_in(image: &RgbaImage, from: (f32, f32), to: (f32, f32)) -> f32 {
    let (width, height) = (image.width() as f32, image.height() as f32);
    let mut total: f32 = 0.0;
    let mut count: f32 = 0.0;
    for y in (from.1 * height) as u32..(to.1 * height) as u32 {
        for x in (from.0 * width) as u32..(to.0 * width) as u32 {
            total += luma(image.get_pixel(x, y));
            count += 1.0;
        }
    }
    total / count.max(1.0)
}

fn set_basic(harness: &mut TestHarness, change: impl FnOnce(&mut unlight_recipe::Recipe)) {
    let edit = harness.state_mut().state.edit_mut().expect("a photo");
    change(&mut edit.recipe);
    harness.run_steps(4);
}

/// Left half at `dark`, right half at `light`, as shares of full scale, with a hard edge.
fn two_tone_raw(tint: [f32; 3], dark: f32, light: f32) -> RawImage {
    let mut raw = synthetic_raw(600, 400, 0, tint);
    let (width, black, white) = (raw.width as usize, 64.0f32, 16383.0f32);
    let cfa = raw.cfa;
    for (index, sample) in raw.samples.iter_mut().enumerate() {
        let (x, y) = ((index % width) as u32, (index / width) as u32);
        let level = if (x as usize) < width / 2 {
            dark
        } else {
            light
        };
        let value = level * tint[cfa.color_at(x, y) as usize];
        *sample = (black + value.clamp(0.0, 1.0) * (white - black)).round() as u16;
    }
    raw
}

#[test]
fn exposure_lights_only_the_channels_that_have_clipped() {
    let mut harness = editing_raw(&two_tone_raw([1.0, 0.7, 0.4], 0.3, 1.6), 1);
    let normal = plain(&mut harness);
    let view = alt_view(&mut harness, Some(Section::Basic), "Exposure");
    let (mut lit, mut unlit, mut partial) = (0, 0, 0);
    for ((x, y, shown), real) in view.enumerate_pixels().zip(normal.pixels()) {
        if under_tag(x, y) {
            continue;
        }
        for channel in 0..3 {
            let clipped = real.0[channel] >= 254;
            assert_eq!(shown.0[channel] == 255, clipped, "{shown:?} vs {real:?}");
            assert!(
                shown.0[channel] == 255 || shown.0[channel] == 0,
                "{shown:?}"
            );
        }
        let count = (0..3).filter(|channel| shown.0[*channel] == 255).count();
        match count {
            0 => unlit += 1,
            3 => lit += 1,
            _ => partial += 1,
        }
    }
    assert!(
        unlit > 0 && partial > 0,
        "lit {lit}, partial {partial}, unlit {unlit}"
    );
}

#[test]
fn blacks_is_white_except_where_shadows_have_clipped() {
    let mut harness = editing_raw(&two_tone_raw([1.0, 0.7, 0.5], 0.0, 0.5), 1);
    let normal = plain(&mut harness);
    let view = alt_view(&mut harness, Some(Section::Basic), "Blacks");
    let (mut white, mut marked) = (0, 0);
    for ((x, y, shown), real) in view.enumerate_pixels().zip(normal.pixels()) {
        if under_tag(x, y) {
            continue;
        }
        for channel in 0..3 {
            let clipped = real.0[channel] <= 1;
            assert_eq!(shown.0[channel] == 0, clipped, "{shown:?} vs {real:?}");
        }
        if shown.0[..3] == [255, 255, 255] {
            white += 1;
        } else {
            marked += 1;
        }
    }
    assert!(white > 0 && marked > 0, "white {white}, marked {marked}");
}

#[test]
fn masking_is_white_on_edges_and_dark_on_flat_areas() {
    let mut harness = editing_raw(&two_tone_raw([1.0; 3], 0.12, 0.8), 1);
    set_basic(&mut harness, |recipe| {
        recipe.detail.sharpening.amount = 80.0;
        recipe.detail.sharpening.masking = 50.0;
    });
    let view = alt_view(&mut harness, Some(Section::Detail), "Sharpening Masking");
    let mut peak = 0.0f32;
    for y in view.height() / 5..view.height() * 4 / 5 {
        for x in view.width() * 47 / 100..view.width() * 53 / 100 {
            peak = peak.max(luma(view.get_pixel(x, y)));
        }
    }
    let flat = mean_in(&view, (0.1, 0.2), (0.4, 0.8)).max(mean_in(&view, (0.6, 0.2), (0.9, 0.8)));
    assert!(peak > 200.0, "edge {peak}");
    assert!(flat < 20.0, "flat {flat}");
}

#[test]
fn highlights_shows_more_over_a_bright_patch_than_a_dark_one() {
    let mut harness = editing_raw(&two_tone_raw([1.0; 3], 0.12, 0.8), 1);
    let view = alt_view(&mut harness, Some(Section::Basic), "Highlights");
    let dark = mean_in(&view, (0.1, 0.2), (0.4, 0.8));
    let bright = mean_in(&view, (0.6, 0.2), (0.9, 0.8));
    assert!(bright > dark + 40.0, "dark {dark}, bright {bright}");
}

#[test]
fn shadows_shows_more_over_a_dark_patch_than_a_bright_one() {
    let mut harness = editing_raw(&two_tone_raw([1.0; 3], 0.12, 0.8), 1);
    let view = alt_view(&mut harness, Some(Section::Basic), "Shadows");
    let dark = mean_in(&view, (0.1, 0.2), (0.4, 0.8));
    let bright = mean_in(&view, (0.6, 0.2), (0.9, 0.8));
    assert!(dark > bright + 40.0, "dark {dark}, bright {bright}");
}

#[test]
fn a_mask_adjustment_is_black_outside_its_mask() {
    let mut harness = editing_raw(&synthetic_raw(600, 400, 0, [1.0; 3]), 1);
    harness
        .state_mut()
        .state
        .apply(Action::ToggleTool(Tool::Masks));
    harness.run_steps(3);
    harness.state_mut().state.add_mask(MaskKind::Radial);
    harness.run_steps(3);
    let view = alt_view(&mut harness, None, "Mask Exposure");
    let outside =
        mean_in(&view, (0.8, 0.0), (1.0, 0.2)).max(mean_in(&view, (0.8, 0.8), (1.0, 1.0)));
    let inside = mean_in(&view, (0.46, 0.46), (0.54, 0.54));
    assert!(outside < 3.0, "outside {outside}");
    assert!(inside > 100.0, "inside {inside}");
}

#[test]
fn losing_the_gpu_with_a_reveal_held_hands_the_edit_over() {
    let mut harness = editing_raw(&synthetic_raw(600, 400, 0, [1.0; 3]), 1);
    set_basic(&mut harness, |recipe| recipe.basic.exposure = 0.5);
    harness.state_mut().state.open_sections.clear();
    harness
        .state_mut()
        .state
        .set_section_open(Section::Basic, true);
    harness.run_steps(4);
    let at = harness.get_by_label("Contrast").rect().center();
    harness.hover_at(at);
    harness.step();
    hold(&harness, Modifiers::ALT);
    button(&harness, at, true);
    harness.run_steps(4);
    assert!(harness.state().viewport.reveal_tag.is_some());

    harness.state_mut().context().simulate_device_loss();
    harness.run_steps(2);
    let kept = harness.state().handoff().take_state().expect("state kept");
    assert_eq!(
        kept.edit().map(|edit| edit.recipe.basic.exposure),
        Some(0.5)
    );
}

fn shots_dir() -> PathBuf {
    let directory = env::var_os("UNLIGHT_REVEAL_SHOTS").map_or_else(
        || {
            PathBuf::from(env::var_os("HOME").unwrap_or_default())
                .join(".cache/unlight-wt/shots/develop/reveal")
        },
        PathBuf::from,
    );
    fs::create_dir_all(&directory).expect("creating the shot directory");
    directory
}

/// Controls to look at, as `(file name, section, label)`.
const CONTROLS: [(&str, Option<Section>, &str); 20] = [
    ("exposure", Some(Section::Basic), "Exposure"),
    ("whites", Some(Section::Basic), "Whites"),
    ("blacks", Some(Section::Basic), "Blacks"),
    ("highlights", Some(Section::Basic), "Highlights"),
    ("shadows", Some(Section::Basic), "Shadows"),
    ("contrast", Some(Section::Basic), "Contrast"),
    ("texture", Some(Section::Basic), "Texture"),
    ("clarity", Some(Section::Basic), "Clarity"),
    ("dehaze", Some(Section::Basic), "Dehaze"),
    ("saturation", Some(Section::Basic), "Saturation"),
    ("hsl_blue_hue", Some(Section::ColorMixer), "Blue Hue"),
    (
        "grading_shadows_luminance",
        Some(Section::ColorGrading),
        "Shadows Luminance",
    ),
    ("vignette_amount", Some(Section::Effects), "Vignette Amount"),
    ("noise_luminance", Some(Section::Detail), "Luminance Noise"),
    ("sharpen_amount", Some(Section::Detail), "Sharpening Amount"),
    ("sharpen_radius", Some(Section::Detail), "Sharpening Radius"),
    ("sharpen_detail", Some(Section::Detail), "Sharpening Detail"),
    (
        "sharpen_masking",
        Some(Section::Detail),
        "Sharpening Masking",
    ),
    ("mask_exposure", None, "Mask Exposure"),
    (
        "defringe_purple",
        Some(Section::LensCorrections),
        "Purple Amount",
    ),
];

fn look_at(file: &str, name: &str) {
    let Some(path) = sample(file) else {
        return;
    };
    let directory = shots_dir();
    let mut harness = app(&[path], WINDOW, 1.0);
    settle(&mut harness, live);
    set_basic(&mut harness, |recipe| {
        recipe.detail.sharpening.amount = 60.0;
        recipe.detail.sharpening.masking = 30.0;
        recipe.detail.noise_reduction.luminance = 30.0;
    });
    plain(&mut harness)
        .save(directory.join(format!("{name}_photo.png")))
        .expect("writing");
    for (control, section, label) in CONTROLS {
        if section.is_none() {
            harness
                .state_mut()
                .state
                .apply(Action::ToggleTool(Tool::Masks));
            harness.run_steps(3);
            harness.state_mut().state.add_mask(MaskKind::Radial);
            harness.run_steps(3);
        }
        let close_up = control.starts_with("sharpen");
        if close_up {
            harness.state_mut().state.view.zoom = Zoom::Ratio(1.0);
            harness.run_steps(80);
        }
        let view = alt_view(&mut harness, section, label);
        if close_up {
            harness.state_mut().state.view.zoom = Zoom::Fit;
            harness.run_steps(4);
        }
        view.save(directory.join(format!("{name}_{control}.png")))
            .expect("writing");
        if section.is_none() {
            harness
                .state_mut()
                .state
                .apply(Action::ToggleTool(Tool::Masks));
            harness.run_steps(3);
        }
    }
}

#[test]
fn the_views_on_a_photo_with_sky() {
    look_at("sony-a7rm4.ARW", "a7rm4");
}

#[test]
fn the_views_on_a_high_iso_photo() {
    look_at("sony-a7c-iso12800.ARW", "iso12800");
}

#[test]
#[ignore = "timing wants a quiet machine and the real raws"]
fn what_a_reveal_costs_per_frame() {
    let Some(path) = sample("sony-a7rm4.ARW") else {
        return;
    };
    let mut harness = app(&[path], vec2(2900.0, 1700.0), 1.0);
    settle(&mut harness, live);
    harness.run_steps(6);
    let size = photo_rect(&harness).size();
    harness.state_mut().state.open_sections.clear();
    harness
        .state_mut()
        .state
        .set_section_open(Section::Basic, true);
    harness.run_steps(4);
    let at = harness.get_by_label("Contrast").rect().center();
    harness.hover_at(at);
    harness.step();
    hold(&harness, Modifiers::ALT);
    button(&harness, at, true);
    harness.run_steps(6);
    let mut times: Vec<Duration> = Vec::new();
    for tick in 0..40 {
        let moved = at + vec2((tick % 8) as f32, 0.0);
        harness.event(Event::PointerMoved(moved));
        harness.step();
        times.push(harness.state().renderer.reveal_time);
    }
    times.sort();
    println!(
        "reveal at {size:?}: median {:?}, p95 {:?}, max {:?}",
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        times[times.len() - 1]
    );
}
