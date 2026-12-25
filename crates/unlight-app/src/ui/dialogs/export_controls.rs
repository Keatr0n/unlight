//! The few controls the export dialog needs that the shared ones don't cover: a labelled row,
//! a number box that can be emptied while typing, and clickable token chips.

use crate::ui::{
    theme,
    widgets::{
        controls::{segmented, text_button},
        slider::{Slider, Spec},
    },
};
use eframe::egui::{
    self, Align2, Response, Sense, TextEdit, Ui, UiBuilder, vec2,
};
use std::{fmt::{Debug, Display}, hash::Hash, str::FromStr};

pub(super) const LABEL_WIDTH: f32 = 112.0;
const NUMBER_WIDTH: f32 = 84.0;
const CHIP_HEIGHT: f32 = 20.0;
const CHOICE_PADDING: f32 = 28.0;

/// A dim label with its control to the right, on one row.
pub(super) fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let result = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::GRID * 2.0;
            let (rect, _) = ui.allocate_exact_size(vec2(LABEL_WIDTH, theme::ROW_HEIGHT), Sense::hover());
            ui.painter()
                .text(rect.left_center(), Align2::LEFT_CENTER, label, theme::body(), theme::TEXT_DIM);
            add(ui)
        })
        .inner;
    ui.add_space(theme::GRID);
    result
}

/// A text field filling the rest of its row.
pub(super) fn text_row(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> Response {
    row(ui, label, |ui| {
        let width = ui.available_width();
        ui.add(TextEdit::singleline(text).desired_width(width).hint_text(hint))
    })
}

/// Options side by side, no wider than they need to be.
pub(super) fn choice<T: Copy + PartialEq>(ui: &mut Ui, label: &str, value: &mut T, options: &[(T, &str)]) -> bool {
    row(ui, label, |ui| {
        let measure = |label: &str| {
            ui.painter().layout_no_wrap(label.to_owned(), theme::body(), theme::TEXT).size().x
        };
        let wanted: f32 = options.iter().map(|(_, label)| measure(label) + CHOICE_PADDING).sum();
        let width = wanted.min(ui.available_width());
        ui.allocate_ui(vec2(width, theme::ROW_HEIGHT), |ui| segmented(ui, value, options))
            .inner
    })
}

/// A box for a number. Typing something that isn't one yet, or is out of range, leaves the
/// value alone, and the box shows the value again once it loses focus.
pub(super) fn number<T>(ui: &mut Ui, id: impl Hash + Debug, value: &mut T, range: (T, T)) -> bool
where
    T: Copy + PartialOrd + Display + FromStr,
{
    let id = ui.make_persistent_id(id);
    let edit_id = id.with("edit");
    let focused = ui.memory(|memory| memory.has_focus(edit_id));
    let mut text: String = if focused {
        ui.data(|data| data.get_temp(id)).unwrap_or_else(|| value.to_string())
    } else {
        value.to_string()
    };
    let response = ui.add(
        TextEdit::singleline(&mut text)
            .id(edit_id)
            .desired_width(NUMBER_WIDTH)
            .align(Align2::RIGHT_CENTER),
    );
    let mut changed = false;
    if response.changed()
        && let Ok(parsed) = text.trim().parse::<T>()
        && parsed >= range.0
        && parsed <= range.1
        && parsed != *value
    {
        *value = parsed;
        changed = true;
    }
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text));
    }
    changed
}

/// A number with a unit after it, on a labelled row.
pub(super) fn number_row<T>(ui: &mut Ui, label: &str, unit: &str, value: &mut T, range: (T, T)) -> bool
where
    T: Copy + PartialOrd + Display + FromStr,
{
    row(ui, label, |ui| {
        let changed = number(ui, label, value, range);
        ui.label(egui::RichText::new(unit).color(theme::TEXT_DIM));
        changed
    })
}

/// A Develop-style slider on whole numbers.
pub(super) fn whole_slider(ui: &mut Ui, label: &'static str, value: &mut u8, range: (u8, u8), default: u8) -> bool {
    let spec = Spec::range(label, f32::from(range.0), f32::from(range.1)).decimals(0, 1.0);
    let mut shown = f32::from(*value);
    Slider::new(&spec, &mut shown, f32::from(default)).show(ui);
    let rounded = shown.round().clamp(f32::from(range.0), f32::from(range.1)) as u8;
    let changed = rounded != *value;
    *value = rounded;
    changed
}

/// A slider on a fraction, shown as a percentage.
pub(super) fn percent_slider(ui: &mut Ui, label: &'static str, value: &mut f32, range: (f32, f32), default: f32) -> bool {
    let spec = Spec::range(label, range.0 * 100.0, range.1 * 100.0).decimals(0, 1.0).suffix("%");
    let mut shown = *value * 100.0;
    Slider::new(&spec, &mut shown, default * 100.0).show(ui);
    let new = (shown / 100.0).clamp(range.0, range.1);
    let changed = (new - *value).abs() > 1e-4;
    *value = new;
    changed
}

pub(super) fn slider_f32(ui: &mut Ui, spec: &Spec, value: &mut f32, default: f32) -> bool {
    let before = *value;
    Slider::new(spec, value, default).show(ui);
    (*value - before).abs() > f32::EPSILON
}

/// A small clickable tag. Returns whether it was clicked.
pub(super) fn chip(ui: &mut Ui, text: &str, hint: &str) -> bool {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::small(), theme::TEXT_DIM);
    let size = vec2(galley.size().x + theme::GRID * 4.0, CHIP_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() { theme::PANEL_RAISED } else { theme::PANEL_DEEP };
    ui.painter().rect_filled(rect, 4.0, fill);
    let color = if response.hovered() { theme::TEXT } else { theme::TEXT_DIM };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, text, theme::small(), color);
    let response = response.on_hover_text(hint);
    response.clicked()
}

/// A text field with a Browse button, for a path.
pub(super) fn path_row(ui: &mut Ui, label: &str, text: &mut String, hint: &str) -> bool {
    row(ui, label, |ui| {
        let width = ui.available_width() - 84.0 - theme::GRID * 2.0;
        ui.add(TextEdit::singleline(text).desired_width(width).hint_text(hint));
        text_button(ui, "Browse…", false, 84.0).clicked()
    })
}

/// Lays `add` out in a fixed rectangle, so panes can sit side by side at exact sizes.
pub(super) fn pane<R>(ui: &mut Ui, rect: egui::Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}
