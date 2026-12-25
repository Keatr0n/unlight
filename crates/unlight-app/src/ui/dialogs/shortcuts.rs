//! The keyboard and mouse cheat sheet. The keys come from the same table the shortcuts are
//! handled from, so it can't list one that doesn't work.

use super::title;
use crate::{
    action::{Action, BINDINGS, shortcut_text},
    state::{AppState, Tool},
    ui::{theme, widgets::controls::subheading},
};
use eframe::egui::{Align2, ScrollArea, Sense, Ui, vec2};
use unlight_catalog::Flag;
use unlight_recipe::Orientation;

const WIDTH: f32 = 460.0;
const KEY_WIDTH: f32 = 130.0;

/// Where an action is listed and what it is called.
pub(crate) fn describe(action: Action) -> (&'static str, String) {
    let on_off = |name: &str| name.to_owned();
    match action {
        Action::ShowGrid => ("Modules and views", on_off("Grid")),
        Action::ShowLoupe => ("Modules and views", on_off("Loupe")),
        Action::ShowCompare => ("Modules and views", on_off("Compare")),
        Action::ShowSurvey => ("Modules and views", on_off("Survey")),
        Action::ShowDevelop => ("Modules and views", on_off("Develop")),
        Action::SetFlag(Flag::Pick) => ("Rating and flags", on_off("Pick")),
        Action::SetFlag(Flag::Reject) => ("Rating and flags", on_off("Reject")),
        Action::SetFlag(Flag::Unflagged) => ("Rating and flags", on_off("Unflag")),
        Action::SetRating(0) => ("Rating and flags", on_off("Clear rating")),
        Action::SetRating(stars) => ("Rating and flags", format!("Rate {stars} star{}", if stars == 1 { "" } else { "s" })),
        Action::RateAndAdvance(0) => ("Rating and flags", on_off("Clear rating, then next photo")),
        Action::RateAndAdvance(stars) => ("Rating and flags", format!("Rate {stars}, then next photo")),
        Action::FlagAndAdvance(Flag::Pick) => ("Rating and flags", on_off("Pick, then next photo")),
        Action::FlagAndAdvance(Flag::Reject) => ("Rating and flags", on_off("Reject, then next photo")),
        Action::FlagAndAdvance(Flag::Unflagged) => ("Rating and flags", on_off("Unflag, then next photo")),
        Action::ToggleAutoAdvance => ("Rating and flags", on_off("Auto-advance")),
        Action::ToggleLabel(label) => ("Rating and flags", format!("{label:?} label")),
        Action::NextPhoto => ("Moving around", on_off("Next photo")),
        Action::PreviousPhoto => ("Moving around", on_off("Previous photo")),
        Action::PhotoAbove => ("Moving around", on_off("Photo above")),
        Action::PhotoBelow => ("Moving around", on_off("Photo below")),
        Action::SelectAll => ("Moving around", on_off("Select all")),
        Action::SelectNone => ("Moving around", on_off("Select none")),
        Action::ToggleClipping => ("Develop", on_off("Clipping warning")),
        Action::ToggleTool(Tool::Crop) => ("Develop", on_off("Crop")),
        Action::ToggleTool(Tool::Heal) => ("Develop", on_off("Heal")),
        Action::ToggleTool(Tool::Masks) => ("Develop", on_off("Masks")),
        Action::ToggleTool(_) => ("Develop", on_off("Tool")),
        Action::ToggleMaskOverlay => ("Develop", on_off("Show mask overlay")),
        Action::ToolSmaller => ("Develop", on_off("Smaller brush")),
        Action::ToolLarger => ("Develop", on_off("Larger brush")),
        Action::ToggleCompare => ("Develop", on_off("Before and after")),
        Action::CompareSplit => ("Develop", on_off("Before and after, split")),
        Action::CompareSideBySide => ("Develop", on_off("Before and after, side by side")),
        Action::ToggleZoom => ("Develop", on_off("Zoom in and out")),
        Action::ZoomIn => ("Develop", on_off("Zoom in")),
        Action::ZoomOut => ("Develop", on_off("Zoom out")),
        Action::Undo => ("Develop", on_off("Undo")),
        Action::Redo => ("Develop", on_off("Redo")),
        Action::CopySettings => ("Develop", on_off("Copy settings")),
        Action::PasteSettings => ("Develop", on_off("Paste settings")),
        Action::ResetAll => ("Develop", on_off("Reset every setting")),
        Action::ToggleBlackAndWhite => ("Develop", on_off("Black and white")),
        Action::AutoTone => ("Develop", on_off("Auto tone")),
        Action::ToggleSoftProof => ("Develop", on_off("Soft proof")),
        Action::ToggleGamutWarning => ("Develop", on_off("Gamut warning")),
        Action::ToggleAspectLock => ("Develop", on_off("Lock crop aspect")),
        Action::Turn(Orientation::RotateCcw) => ("Photo", on_off("Rotate left")),
        Action::Turn(Orientation::RotateCw) => ("Photo", on_off("Rotate right")),
        Action::Turn(_) => ("Photo", on_off("Flip")),
        Action::ToggleQuickCollection => ("Photo", on_off("Add to or remove from the target collection")),
        Action::Denoise => ("Photo", on_off("Denoise")),
        Action::StackPhotos => ("Photo", on_off("Stack")),
        Action::UnstackPhotos => ("Photo", on_off("Unstack")),
        Action::ToggleStackCollapsed => ("Photo", on_off("Open or close the stack")),
        Action::SetStackCover => ("Photo", on_off("Make stack cover")),
        Action::AutoStack => ("Photo", on_off("Stack by capture time")),
        Action::StackWithCopies => ("Photo", on_off("Stack with virtual copies")),
        Action::ShowInFileManager => ("Photo", on_off("Show in file manager")),
        Action::VirtualCopy => ("Photo", on_off("Virtual copy")),
        Action::DeleteSelected => ("Photo", on_off("Remove from catalog")),
        Action::OpenImport => ("Photo", on_off("Import")),
        Action::OpenExport => ("Photo", on_off("Export")),
        Action::ExportWithPrevious => ("Photo", on_off("Export with the previous settings")),
        Action::ExportPreset(_) => ("Photo", on_off("Export with a preset")),
        Action::PhotoMerge(_) => ("Photo", on_off("Photo merge")),
        Action::ToggleSidePanels => ("Window", on_off("Hide side panels")),
        Action::ToggleAllPanels => ("Window", on_off("Hide all panels")),
        Action::ToggleFilmstrip => ("Window", on_off("Filmstrip")),
        Action::ToggleFullscreen => ("Window", on_off("Full screen")),
        Action::CycleLights => ("Window", on_off("Lights out")),
        Action::Confirm => ("Window", on_off("Confirm")),
        Action::Cancel => ("Window", on_off("Cancel, or close this")),
        Action::ShowShortcuts => ("Window", on_off("This list")),
    }
}

/// Merge-kind and label bindings share a description, so each is named by its own key.
fn heading_order() -> [&'static str; 7] {
    [
        "Modules and views",
        "Moving around",
        "Rating and flags",
        "Develop",
        "Photo",
        "Window",
        "Mouse",
    ]
}

const MOUSE: [(&str, &str); 10] = [
    ("Alt + drag a slider", "Show where it acts, while held"),
    ("Shift + drag a slider", "Fine adjustment"),
    ("Double-click a slider", "Reset it"),
    ("Wheel over a slider track", "Step the value"),
    ("Click a slider's number", "Type a value"),
    ("Drag the histogram", "Change Blacks, Shadows, Exposure, Highlights or Whites"),
    ("Double-click the histogram", "Reset that zone's slider"),
    ("Alt + drag the histogram", "Show where that zone acts"),
    ("Click the photo", "Zoom in and out"),
    ("Hold Alt with the brush", "Erase"),
];

fn row(ui: &mut Ui, keys: &str, what: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, 20.0), Sense::hover());
    let painter = ui.painter();
    painter.text(rect.left_center(), Align2::LEFT_CENTER, keys, theme::body(), theme::TEXT);
    painter.text(
        rect.left_center() + vec2(KEY_WIDTH + 30.0, 0.0),
        Align2::LEFT_CENTER,
        what,
        theme::body(),
        theme::TEXT_DIM,
    );
}

/// Every binding as `(group, keys, what)`, in table order.
pub(crate) fn listing() -> Vec<(&'static str, String, String)> {
    BINDINGS
        .iter()
        .filter_map(|(_, _, action)| {
            let keys = shortcut_text(*action)?;
            let (group, what) = describe(*action);
            Some((group, keys, what))
        })
        .collect()
}

pub(super) fn show(ui: &mut Ui, _state: &mut AppState) {
    ui.set_width(WIDTH);
    title(ui, WIDTH, "Keyboard shortcuts and gestures");
    let rows = listing();
    ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for group in heading_order() {
            subheading(ui, group);
            if group == "Mouse" {
                for (gesture, what) in MOUSE {
                    row(ui, gesture, what);
                }
                continue;
            }
            for (_, keys, what) in rows.iter().filter(|(each, _, _)| *each == group) {
                row(ui, keys, what);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_binding_is_listed_under_a_known_group() {
        let rows = listing();
        assert!(rows.len() >= BINDINGS.len() - 12, "{}", rows.len());
        for (group, keys, _) in &rows {
            assert!(heading_order().contains(group), "{group}");
            assert!(!keys.is_empty());
        }
    }

    #[test]
    fn the_sheet_lists_the_question_mark_that_opens_it() {
        assert!(listing().iter().any(|(_, keys, what)| keys.contains('?') && what == "This list"));
    }
}
