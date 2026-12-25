//! The export dialog, laid out as Lightroom's is: presets down the left, settings in
//! collapsible sections on the right, and a footer that stays put with what the export will
//! make and what's wrong with it. Progress lives in the top bar, not here.

use super::{
    export_controls::pane,
    export_sections::{self, Focus, Requests},
    title,
};
use crate::{
    action::Action,
    export_checks::{self, Notice, Severity},
    export_plan,
    export_prefs::ExportPrefs,
    state::{
        AppState, Effect, FolderUse,
        export::{ExportForm, NameEdit, PendingName},
        transfer::count_of,
    },
    ui::{
        theme,
        widgets::{
            controls::{note, text_button},
            icons::{self, Icon},
        },
    },
};
use eframe::egui::{
    self, Align, Align2, Layout, Rect, RichText, ScrollArea, Sense, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use unlight_output::ImageMetadata;

const MIN_SIZE: egui::Vec2 = vec2(620.0, 380.0);
const MAX_SIZE: egui::Vec2 = vec2(900.0, 580.0);
const SCREEN_MARGIN: f32 = 96.0;
const PRESETS_WIDTH: f32 = 200.0;
/// What the footer needs with no notices: a line of estimate and the buttons.
const FOOTER_BASE: f32 = 40.0;
const NOTICE_HEIGHT: f32 = 18.0;
const TITLE_HEIGHT: f32 = 32.0;
const PANE_GAP: f32 = 16.0;
const NOTICE_LINES: usize = 2;
const BUTTON_WIDTH: f32 = 112.0;
const TICK_BOX: f32 = 14.0;

/// What a frame of the dialog decided.
#[derive(Default)]
struct Outcome {
    start: bool,
    close: bool,
    requests: Requests,
}

fn dialog_size(ui: &Ui) -> egui::Vec2 {
    let screen = ui.ctx().content_rect().size();
    (screen - vec2(SCREEN_MARGIN, SCREEN_MARGIN)).clamp(MIN_SIZE, MAX_SIZE)
}

/// The focused photo's size after its crop and turns, which is what a resize starts from.
fn focused_size(state: &AppState) -> Option<[u32; 2]> {
    let photo = state.photo.as_ref()?;
    let recipe = state.edit()?.effective();
    let share = |low: f32, high: f32, edge: u32| (((high - low) * edge as f32).round() as u32).max(1);
    let cropped = [
        share(recipe.crop.left, recipe.crop.right, photo.width),
        share(recipe.crop.top, recipe.crop.bottom, photo.height),
    ];
    let turn = unlight_recipe::Orientation::from_libraw(photo.orientation).then(recipe.orientation);
    Some(turn.display_size(cropped))
}

fn example_metadata(state: &AppState) -> ImageMetadata {
    match (state.photo.as_ref(), state.focused()) {
        (Some(photo), Some(row)) => export_plan::metadata_from_catalog(photo, row.rating),
        (Some(photo), None) => export_plan::metadata_from_catalog(photo, 0),
        _ => ImageMetadata {
            source_name: "IMG_0001".to_owned(),
            ..ImageMetadata::default()
        },
    }
}

fn tick_box(ui: &mut Ui, area: Rect, ticked: bool, locked: bool, hovered: bool) {
    let fill = match (ticked, locked) {
        (true, true) => theme::TRACK_FILL,
        (true, false) => theme::ACCENT,
        _ => theme::PANEL_DEEP,
    };
    ui.painter().rect_filled(area, 3.0, fill);
    if ticked {
        icons::paint(ui.painter(), area, Icon::Tick, theme::PANEL_DEEP);
    } else {
        let edge = if hovered { theme::TEXT_FAINT } else { theme::TRACK };
        ui.painter().rect_stroke(area, 3.0, (1.0, edge), StrokeKind::Inside);
    }
}

struct RowEvents {
    chosen: bool,
    toggled: bool,
}

fn preset_row(ui: &mut Ui, name: &str, current: bool, ticked: bool, edited: bool) -> RowEvents {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW_HEIGHT), Sense::click());
    if current {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_RAISED);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::PANEL_HOVER);
    }
    let box_area = Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(TICK_BOX, TICK_BOX));
    let toggle = ui.interact(box_area.expand(4.0), response.id.with("tick"), Sense::click());
    tick_box(ui, box_area, ticked || current, current, toggle.hovered());
    let toggle = if current {
        toggle
    } else {
        toggle.on_hover_text("Also export with this preset")
    };
    let color = if current { theme::TEXT } else { theme::TEXT_DIM };
    ui.painter().text(
        pos2(box_area.right() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        name,
        theme::body(),
        color,
    );
    if edited {
        ui.painter().text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "edited",
            theme::small(),
            theme::TEXT_FAINT,
        );
    }
    RowEvents {
        chosen: response.clicked() && !toggle.hovered(),
        toggled: toggle.clicked() && !current,
    }
}

fn group_heading(ui: &mut Ui, text: &str) {
    ui.add_space(theme::GRID * 2.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(
        rect.left_center() + vec2(2.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        theme::small(),
        theme::TEXT_FAINT,
    );
}

fn preset_list(ui: &mut Ui, form: &mut ExportForm) {
    let modified = form.modified();
    let mut chosen = None;
    let mut toggled = None;
    for builtin in [true, false] {
        let members: Vec<usize> = (0..form.presets.len())
            .filter(|index| form.presets[*index].builtin == builtin)
            .collect();
        if members.is_empty() {
            continue;
        }
        group_heading(ui, if builtin { "Built-in" } else { "User presets" });
        for index in members {
            let current = form.selected == Some(index);
            let events = preset_row(
                ui,
                &form.presets[index].name,
                current,
                form.ticked.contains(&index),
                current && modified,
            );
            if events.chosen {
                chosen = Some(index);
            }
            if events.toggled {
                toggled = Some(index);
            }
        }
    }
    if let Some(index) = toggled
        && !form.ticked.remove(&index)
    {
        form.ticked.insert(index);
    }
    if let Some(index) = chosen {
        form.choose_preset(index);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresetAction {
    Add,
    Rename,
    Update,
    Delete,
}

fn name_editor(ui: &mut Ui, form: &mut ExportForm, prefs: &mut ExportPrefs) {
    let width = ui.available_width();
    let Some(pending) = &mut form.name else {
        return;
    };
    let edit = ui.add(TextEdit::singleline(&mut pending.text).desired_width(width).hint_text("Preset name"));
    if !edit.has_focus() && !edit.lost_focus() {
        edit.request_focus();
    }
    ui.add_space(theme::GRID);
    let enter = edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    let escape = edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Escape));
    let half = (width - theme::GRID) / 2.0;
    let (mut accepted, mut dismissed) = (enter, escape);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID;
        accepted |= text_button(ui, "Save", true, half).clicked();
        dismissed |= text_button(ui, "Cancel", false, half).clicked();
    });
    if accepted {
        finish_name_edit(form, prefs);
    } else if dismissed {
        form.name = None;
    }
}

/// Add, rename, update and delete, for the user's presets.
fn preset_buttons(ui: &mut Ui, form: &mut ExportForm, prefs: &mut ExportPrefs) {
    if form.name.is_some() {
        name_editor(ui, form, prefs);
        return;
    }
    let user = form
        .selected_preset()
        .filter(|preset| !preset.builtin)
        .map(|preset| preset.name.clone());
    let modified = form.modified();
    let half = (ui.available_width() - theme::GRID) / 2.0;
    let mut action = None;
    let mut button = |ui: &mut Ui, label: &str, enabled: bool, which: PresetAction, hint: &str| {
        ui.add_enabled_ui(enabled, |ui| {
            if text_button(ui, label, false, half).on_hover_text(hint).clicked() {
                action = Some(which);
            }
        });
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID;
        button(ui, "Add…", true, PresetAction::Add, "Save these settings as a preset");
        button(ui, "Rename…", user.is_some(), PresetAction::Rename, "Rename this preset");
    });
    ui.add_space(theme::GRID);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID;
        let hint = "Replace the preset with the current settings";
        button(ui, "Update", user.is_some() && modified, PresetAction::Update, hint);
        button(ui, "Delete", user.is_some(), PresetAction::Delete, "Delete this preset");
    });
    match (action, user) {
        (Some(PresetAction::Add), _) => {
            form.name = Some(PendingName { kind: NameEdit::Save, text: String::new() });
        }
        (Some(PresetAction::Rename), Some(name)) => {
            form.name = Some(PendingName { kind: NameEdit::Rename, text: name });
        }
        (Some(PresetAction::Update), Some(name)) => {
            prefs.update_preset(&name, form.config.clone());
            form.reload_presets(prefs, Some(&name));
        }
        (Some(PresetAction::Delete), Some(name)) => {
            prefs.delete_preset(&name);
            form.selected = None;
            form.reload_presets(prefs, None);
        }
        _ => {}
    }
}

fn finish_name_edit(form: &mut ExportForm, prefs: &mut ExportPrefs) {
    let Some(pending) = form.name.take() else {
        return;
    };
    let name = match pending.kind {
        NameEdit::Save => Some(prefs.add_preset(&pending.text, form.config.clone())),
        NameEdit::Rename => {
            let old = form.selected_preset().map(|preset| preset.name.clone());
            old.and_then(|old| prefs.rename_preset(&old, &pending.text))
        }
    };
    form.reload_presets(prefs, name.as_deref());
}

fn presets_pane(ui: &mut Ui, form: &mut ExportForm, prefs: &mut ExportPrefs) {
    ui.label(RichText::new("Presets").font(theme::medium(12.0)).color(theme::TEXT));
    ui.add_space(theme::GRID);
    let buttons_height = if form.name.is_some() { 64.0 } else { 2.0 * theme::ROW_HEIGHT + theme::GRID * 2.0 };
    let list_height = (ui.available_height() - buttons_height - theme::GRID * 2.0).max(40.0);
    ScrollArea::vertical()
        .id_salt("export-presets")
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| preset_list(ui, form));
    ui.add_space(theme::GRID * 2.0);
    preset_buttons(ui, form, prefs);
}

fn notice_color(notice: &Notice) -> egui::Color32 {
    match notice.severity {
        Severity::Blocking => theme::ERROR,
        Severity::Warning => theme::LABEL_YELLOW,
        Severity::Info => theme::TEXT_DIM,
    }
}

fn estimate_line(form: &ExportForm, count: usize, source: Option<[u32; 2]>) -> String {
    let passes = form.passes().len();
    if form.config.original {
        return "Copies the raw files and their XMP sidecars.".to_owned();
    }
    let Some([width, height]) = source else {
        return String::new();
    };
    let (out_width, out_height) = export_checks::output_dimensions(&form.config, width, height);
    let each = export_checks::estimate_bytes(&form.config, width, height);
    let mut line = format!("{out_width} × {out_height} px, about {}", export_checks::format_bytes(each));
    if count > 1 {
        let total = each.saturating_mul(count as u64);
        line.push_str(&format!(" each, {} in all", export_checks::format_bytes(total)));
    }
    if passes > 1 {
        line.push_str(&format!(", in {passes} versions"));
    }
    line
}

/// How many lines of notices the footer shows, counting the "and N more" line.
fn notice_lines(form: &ExportForm, count: usize, source: Option<[u32; 2]>) -> usize {
    let total = form.notices(count, source).len();
    if total > NOTICE_LINES { NOTICE_LINES + 1 } else { total }
}

fn footer(ui: &mut Ui, form: &ExportForm, count: usize, source: Option<[u32; 2]>, outcome: &mut Outcome) {
    let mut notices = form.notices(count, source);
    notices.sort_by_key(|notice| match notice.severity {
        Severity::Blocking => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    });
    let blocked = export_checks::blocked(&notices);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID * 2.0;
        let left = ui.available_width() - BUTTON_WIDTH * 2.0 - theme::GRID * 3.0;
        ui.allocate_ui_with_layout(vec2(left.max(100.0), ui.available_height()), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let estimate = estimate_line(form, count, source);
            if !estimate.is_empty() {
                ui.label(RichText::new(estimate).color(theme::TEXT));
            }
            for notice in notices.iter().take(NOTICE_LINES) {
                let text = RichText::new(&notice.text).font(theme::small()).color(notice_color(notice));
                ui.add(egui::Label::new(text).truncate());
            }
            if notices.len() > NOTICE_LINES {
                note(ui, &format!("and {} more", notices.len() - NOTICE_LINES));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = theme::GRID;
            let ready = !blocked && count > 0;
            ui.add_enabled_ui(ready, |ui| {
                if text_button(ui, "Export", true, BUTTON_WIDTH).clicked() {
                    outcome.start = true;
                }
            });
            if text_button(ui, "Cancel", false, BUTTON_WIDTH).clicked() {
                outcome.close = true;
            }
        });
    });
}

pub(super) fn show(ui: &mut Ui, state: &mut AppState) {
    let Some(mut form) = state.export_form.take() else {
        return;
    };
    let count = state.library.selection_len();
    let source = focused_size(state);
    let example = example_metadata(state);
    let recent = state.export_prefs.recent_folders.clone();
    if form.refresh_probe(state.now) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(120));
    }

    let size = dialog_size(ui);
    let (frame, _) = ui.allocate_exact_size(size, Sense::hover());
    let title_rect = Rect::from_min_size(frame.min, vec2(size.x, TITLE_HEIGHT));
    // The footer is as tall as its notices need, so a dialog with none has no empty band.
    let footer_height = FOOTER_BASE + NOTICE_HEIGHT * notice_lines(&form, count, source) as f32;
    let footer_rect = Rect::from_min_max(pos2(frame.left(), frame.bottom() - footer_height), frame.max);
    let body = Rect::from_min_max(title_rect.left_bottom(), pos2(frame.right(), footer_rect.top() - PANE_GAP));
    let presets_rect = Rect::from_min_size(body.min, vec2(PRESETS_WIDTH, body.height()));
    let settings_rect = Rect::from_min_max(pos2(presets_rect.right() + PANE_GAP, body.top()), body.max);

    let mut outcome = Outcome::default();
    pane(ui, title_rect, |ui| {
        title(ui, size.x, &format!("Export {}", count_of(count, "Photo", "Photos")));
    });
    pane(ui, presets_rect, |ui| presets_pane(ui, &mut form, &mut state.export_prefs));
    let rule = (theme::hairline(ui.ctx()), theme::DIVIDER);
    ui.painter().vline(presets_rect.right() + PANE_GAP / 2.0, body.y_range(), rule);
    let focus = Focus { source, example: &example, recent_folders: &recent };
    pane(ui, settings_rect, |ui| {
        ScrollArea::vertical()
            .id_salt("export-settings")
            .auto_shrink([false, false])
            .show(ui, |ui| export_sections::show(ui, &mut form, &focus, &mut outcome.requests));
    });
    ui.painter().hline(frame.x_range(), footer_rect.top() - PANE_GAP / 2.0, rule);
    pane(ui, footer_rect, |ui| footer(ui, &form, count, source, &mut outcome));

    state.export_form = Some(form);
    if outcome.requests.browse_folder {
        state.effects.push(Effect::ChooseFolder(FolderUse::Export));
    }
    if outcome.requests.browse_font {
        state.effects.push(Effect::ChooseFolder(FolderUse::ExportFont));
    }
    if outcome.requests.browse_watermark_image {
        state.effects.push(Effect::ChooseFolder(FolderUse::ExportWatermark));
    }
    if outcome.start {
        state.start_export_from_form();
    }
    if outcome.close {
        state.apply(Action::Cancel);
    }
}
