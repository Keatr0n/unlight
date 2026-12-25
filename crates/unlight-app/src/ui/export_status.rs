//! Export progress away from the dialog: a chip in the top bar with the count, the time left and
//! a cancel button, the list of runs it opens, and the toast announcing a finished one.

use crate::{
    state::{
        AppState, Effect,
        export::{ExportRun, describe_wait},
    },
    ui::{
        theme,
        widgets::{
            controls::{card, icon_button, note, progress_bar, text_button},
            icons::Icon,
        },
    },
};
use eframe::egui::{
    self, Align2, Area, Context, Frame, Id, Key, Margin, Order, Response, RichText, ScrollArea, Sense, Ui, vec2,
};
use std::time::Duration;

const PANEL_WIDTH: f32 = 380.0;
const FAILURE_LIST_HEIGHT: f32 = 120.0;
const EDGE: f32 = 12.0;

fn chip_text(state: &AppState) -> Option<String> {
    let queue = &state.export;
    if !queue.is_busy() {
        return None;
    }
    let Some(current) = queue.current() else {
        return Some("Export queued".to_owned());
    };
    let mut text = format!("Exporting {} of {}", (current.done + 1).min(current.total), current.total);
    if let Some(seconds) = queue.seconds_left(state.now) {
        text.push_str(&format!(" · {} left", describe_wait(seconds)));
    }
    if queue.waiting() > 0 {
        text.push_str(&format!(" · {} waiting", queue.waiting()));
    }
    Some(text)
}

/// The top bar's note about exports. Returns the chip's response, so the panel can sit under it.
pub fn chip(ui: &mut Ui, state: &mut AppState) {
    let Some(text) = chip_text(state) else {
        return;
    };
    ui.add_space(theme::GRID * 3.0);
    let label = egui::Label::new(RichText::new(text).font(theme::small()).color(theme::TEXT_DIM)).sense(Sense::click());
    let response = ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        state.export.panel_open = !state.export.panel_open;
    }
    if let Some(run) = state.export.current() {
        ui.add_space(theme::GRID * 2.0);
        let (rect, _) = ui.allocate_exact_size(vec2(48.0, 4.0), Sense::hover());
        ui.painter().rect_filled(rect, 2.0, theme::PANEL);
        let mut filled = rect;
        filled.set_width(rect.width() * run.fraction().clamp(0.0, 1.0));
        ui.painter().rect_filled(filled, 2.0, theme::ACCENT);
        ui.add_space(theme::GRID * 2.0);
    }
    let cancel = icon_button(ui, Icon::Close, "Cancel the exports", false);
    if cancel.clicked() {
        let ids: Vec<u64> = state.export.runs.iter().filter(|run| run.is_active()).map(|run| run.id).collect();
        state.effects.extend(ids.into_iter().map(Effect::CancelExport));
    }
    ui.ctx().request_repaint_after(Duration::from_millis(500));
}

fn run_summary(run: &ExportRun) -> String {
    if run.finished {
        run.summary()
    } else if run.started {
        format!("{} of {}", run.done, run.total)
    } else {
        "Waiting".to_owned()
    }
}

fn failures(ui: &mut Ui, run: &ExportRun) {
    ui.add_space(theme::GRID);
    ScrollArea::vertical()
        .id_salt(("export-failures", run.id))
        .max_height(FAILURE_LIST_HEIGHT)
        .show(ui, |ui| {
            for failure in &run.failures {
                ui.label(RichText::new(&failure.name).color(theme::ERROR));
                ui.add(egui::Label::new(RichText::new(&failure.message).font(theme::small()).color(theme::TEXT_DIM)).wrap());
                ui.add_space(theme::GRID);
            }
        });
}

fn run_card(ui: &mut Ui, state: &mut AppState, run: &ExportRun) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(&run.label).color(theme::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(run_summary(run)).font(theme::small()).color(theme::TEXT_DIM));
        });
    });
    if run.started && !run.finished {
        ui.add_space(theme::GRID);
        progress_bar(ui, Some(run.fraction()), ui.available_width());
        if !run.current.is_empty() {
            note(ui, &run.current);
        }
    }
    if !run.failures.is_empty() {
        failures(ui, run);
    }
    ui.add_space(theme::GRID);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID;
        if run.is_active() && text_button(ui, "Cancel", false, 84.0).clicked() {
            state.effects.push(Effect::CancelExport(run.id));
        }
        let retryable = run.finished && !run.retried && run.failures.iter().any(|failure| failure.variant.is_some());
        if retryable && text_button(ui, "Try failed again", false, 120.0).clicked() {
            state.effects.push(Effect::RetryExport(run.id));
        }
        if let Some(directory) = &run.directory
            && run.started
            && text_button(ui, "Show in Files", false, 104.0).clicked()
        {
            state.effects.push(Effect::RevealFolder(directory.clone()));
        }
    });
}

/// The list of runs under the top bar, while the chip or a toast has opened it.
pub fn panel(ctx: &Context, state: &mut AppState) {
    if !state.export.panel_open {
        return;
    }
    if state.export.runs.is_empty() {
        state.export.panel_open = false;
        return;
    }
    let runs: Vec<ExportRun> = state.export.runs.iter().rev().cloned().collect();
    let frame = Frame::popup(&ctx.global_style()).fill(theme::PANEL).inner_margin(Margin::same(12));
    let shown = Area::new(Id::unique("export-panel"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_TOP, vec2(-EDGE, theme::TOP_BAR_HEIGHT + 4.0))
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(PANEL_WIDTH);
                for (index, run) in runs.iter().enumerate() {
                    if index > 0 {
                        ui.add_space(theme::GRID * 2.0);
                        crate::ui::widgets::controls::divider(ui);
                        ui.add_space(theme::GRID * 2.0);
                    }
                    run_card(ui, state, run);
                }
                if runs.iter().any(|run| run.finished) {
                    ui.add_space(theme::GRID * 2.0);
                    if text_button(ui, "Clear finished", false, ui.available_width()).clicked() {
                        state.export.clear_finished();
                    }
                }
            });
        });
    let clicked_away = ctx.input(|input| input.pointer.any_click())
        && !shown.response.contains_pointer()
        && !ctx.input(|input| input.pointer.hover_pos().is_some_and(|at| at.y < theme::TOP_BAR_HEIGHT));
    if clicked_away || ctx.input(|input| input.key_pressed(Key::Escape)) {
        state.export.panel_open = false;
    }
}

/// A line along the bottom of the window for a run that just finished.
pub fn toast(ctx: &Context, state: &mut AppState) {
    let Some((id, expires)) = state.export.toast else {
        return;
    };
    let Some(run) = state.export.run(id).cloned() else {
        state.export.toast = None;
        return;
    };
    if state.now >= expires {
        state.export.toast = None;
        return;
    }
    ctx.request_repaint_after(Duration::from_secs_f64((expires - state.now).max(0.05)));
    let color = if run.failures.is_empty() { theme::TEXT } else { theme::ERROR };
    let mut dismiss = false;
    let mut reveal = None;
    let mut details = false;
    Area::new(Id::unique("export-toast"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -20.0))
        .show(ctx, |ui| {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::GRID * 3.0;
                    ui.label(RichText::new(format!("Export finished: {}", run.summary())).color(color));
                    let written = run.done.saturating_sub(run.skipped + run.failures.len());
                    if let Some(directory) = run.directory.as_ref().filter(|_| written > 0)
                        && link(ui, "Show in Files").clicked()
                    {
                        reveal = Some(directory.clone());
                    }
                    if (!run.failures.is_empty() || state.export.waiting() > 0) && link(ui, "Details").clicked() {
                        details = true;
                    }
                    if icon_button(ui, Icon::Close, "Dismiss", false).clicked() {
                        dismiss = true;
                    }
                });
            });
        });
    if let Some(directory) = reveal {
        state.effects.push(Effect::RevealFolder(directory));
        dismiss = true;
    }
    if details {
        state.export.panel_open = true;
        dismiss = true;
    }
    if dismiss {
        state.export.toast = None;
    }
}

fn link(ui: &mut Ui, text: &str) -> Response {
    let label = egui::Label::new(RichText::new(text).color(theme::ACCENT)).sense(Sense::click());
    ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand)
}
