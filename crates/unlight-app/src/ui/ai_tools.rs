//! Subject, Sky and Background in the Masks panel: what a click on one does, and the card
//! under the kind menu that carries the first-run question about downloading a model, the
//! progress and any failure. The card sits below the menu, so the menu never moves.

use crate::{
    ai_tools::{AiTools, ToolStatus, tool_name},
    state::local::MaskKind,
    ui::{
        theme,
        widgets::controls::{note, progress_bar, text_button},
    },
};
use eframe::egui::{Align2, Sense, Ui, vec2};
use unlight_ai::Task;
use unlight_catalog::VariantId;

const TASKS: [Task; 2] = [Task::Subject, Task::Sky];

pub fn task_of(kind: MaskKind) -> Option<Task> {
    match kind {
        MaskKind::Subject | MaskKind::Background => Some(Task::Subject),
        MaskKind::Sky => Some(Task::Sky),
        _ => None,
    }
}

/// Whether the model for a kind is there to use, for the menu to say so.
pub fn available(tools: &mut AiTools, kind: MaskKind) -> bool {
    task_of(kind).is_some_and(|task| tools.status(task) != ToolStatus::Unavailable)
}

/// A click on a kind: select straight away if the model is here, otherwise ask first.
pub fn choose(tools: &mut AiTools, kind: MaskKind, variant: Option<VariantId>) {
    let Some(task) = task_of(kind) else { return };
    match tools.status(task) {
        ToolStatus::Ready => {
            let Some(variant) = variant else { return };
            if kind == MaskKind::Background {
                tools.select_inverted(task, variant);
            } else {
                tools.select(task, variant);
            }
        }
        ToolStatus::NeedsModel => tools.ask_to_download(task),
        _ => {}
    }
}

fn active(tools: &mut AiTools) -> Option<(Task, ToolStatus)> {
    TASKS.into_iter().find_map(|task| match tools.status(task) {
        status @ (ToolStatus::Asking { .. } | ToolStatus::Downloading(_) | ToolStatus::Working) => {
            Some((task, status))
        }
        _ => None,
    })
}

fn headline(ui: &mut Ui, left: &str, right: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let painter = ui.painter();
    painter.text(rect.left_center(), Align2::LEFT_CENTER, left, theme::body(), theme::TEXT);
    painter.text(rect.right_center(), Align2::RIGHT_CENTER, right, theme::small(), theme::TEXT_DIM);
}

fn buttons(ui: &mut Ui, labels: [&str; 2]) -> [bool; 2] {
    let width = (ui.available_width() - theme::GRID) / 2.0;
    let mut hit = [false; 2];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::GRID;
        for (label, hit) in labels.into_iter().zip(&mut hit) {
            *hit = text_button(ui, label, false, width).clicked();
        }
    });
    hit
}

fn asking(ui: &mut Ui, tools: &mut AiTools, task: Task, prompt: &str) {
    headline(ui, &format!("{} needs a model", tool_name(task)), "");
    note(ui, prompt);
    ui.add_space(theme::GRID * 2.0);
    let [download, decline] = buttons(ui, ["Download", "Not now"]);
    if download {
        tools.download(task);
    }
    if decline {
        tools.decline_download();
    }
}

fn downloading(ui: &mut Ui, tools: &mut AiTools, progress: unlight_ai::Progress) {
    let fraction = (progress.total > 0).then(|| progress.done as f32 / progress.total as f32);
    let percent = fraction.map_or_else(String::new, |fraction| format!("{:.0}%", fraction * 100.0));
    headline(ui, "Downloading the model", &percent);
    ui.add_space(theme::GRID);
    progress_bar(ui, fraction, ui.available_width());
    ui.add_space(theme::GRID * 2.0);
    let width = ui.available_width();
    if text_button(ui, "Cancel", false, width).clicked() {
        tools.cancel();
    }
}

fn working(ui: &mut Ui, tools: &mut AiTools, task: Task) {
    headline(ui, &format!("{}…", tool_name(task)), "");
    ui.add_space(theme::GRID);
    progress_bar(ui, None, ui.available_width());
    ui.add_space(theme::GRID * 2.0);
    let width = ui.available_width();
    if text_button(ui, "Cancel", false, width).clicked() {
        tools.cancel();
    }
}

/// The failure of the last try, with a way to try again. Returns whether to retry.
fn failure(ui: &mut Ui, tools: &mut AiTools, message: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        "Couldn't finish",
        theme::body(),
        theme::ERROR,
    );
    note(ui, message);
    ui.add_space(theme::GRID * 2.0);
    let [retry, dismiss] = buttons(ui, ["Retry", "Dismiss"]);
    if dismiss {
        tools.message = None;
    }
    retry
}

/// A recessed tray the card's contents sit in.
fn tray(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    eframe::egui::Frame::new()
        .fill(theme::PANEL_DEEP)
        .corner_radius(4)
        .inner_margin(eframe::egui::Margin::same(8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            contents(ui);
        });
}

/// Draws whatever the tools have to say, or nothing. Returns a kind to try again.
pub fn status_card(ui: &mut Ui, tools: &mut AiTools, retry: Option<MaskKind>) -> Option<MaskKind> {
    let busy = active(tools);
    let message = tools.message.clone();
    if busy.is_none() && message.is_none() {
        return None;
    }
    let mut again = None;
    ui.add_space(theme::GRID * 2.0);
    tray(ui, |ui| match busy {
        Some((task, ToolStatus::Asking { prompt })) => asking(ui, tools, task, &prompt),
        Some((_, ToolStatus::Downloading(progress))) => downloading(ui, tools, progress),
        Some((task, _)) => working(ui, tools, task),
        None => {
            if let Some(message) = message
                && failure(ui, tools, &message)
            {
                again = retry;
                tools.message = None;
            }
        }
    });
    ui.add_space(theme::GRID);
    again
}
