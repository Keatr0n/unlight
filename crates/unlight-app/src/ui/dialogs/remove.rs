//! Confirming that photos should leave the catalog, since their edits can't be brought back.

use super::{button_row, title};
use crate::{
    action::Action,
    state::{AppState, transfer::count_of},
    ui::{theme, widgets::controls::note},
};
use eframe::egui::Ui;
use unlight_catalog::{FolderId, VariantId};

const WIDTH: f32 = 400.0;

/// Cancel or Remove, returning true for Remove.
fn confirmed(ui: &mut Ui, state: &mut AppState) -> bool {
    ui.add_space(theme::GRID * 3.0);
    match button_row(ui, WIDTH, &[("Cancel", false), ("Remove", true)]) {
        Some(0) => {
            state.apply(Action::Cancel);
            false
        }
        Some(1) => true,
        _ => false,
    }
}

pub(super) fn photos(ui: &mut Ui, state: &mut AppState, variants: Vec<VariantId>) {
    ui.set_width(WIDTH);
    let rows = state.library.selected_rows();
    let copies = rows.iter().filter(|row| row.copy_name.is_some()).count();
    let (heading, explanation) = if copies == variants.len() {
        (
            format!("Remove {}?", count_of(copies, "Virtual Copy", "Virtual Copies")),
            "Their edits are lost, but the original photos stay in the catalog.",
        )
    } else {
        let name = rows.first().filter(|_| variants.len() == 1).and_then(|row| row.path.file_name());
        let heading = name.map_or_else(
            || format!("Remove {}?", count_of(variants.len(), "Photo", "Photos")),
            |name| format!("Remove {}?", name.to_string_lossy()),
        );
        let explanation = if variants.len() == 1 {
            "This takes it out of the catalog with its edits and any virtual copies, and can't be \
             undone. The file stays on disk."
        } else {
            "This takes them out of the catalog with their edits and any virtual copies, and \
             can't be undone. The files stay on disk."
        };
        (heading, explanation)
    };
    title(ui, WIDTH, &heading);
    note(ui, explanation);
    if confirmed(ui, state) {
        state.remove_variants(variants);
    }
}

pub(super) fn folder(ui: &mut Ui, state: &mut AppState, folder: FolderId, name: &str) {
    ui.set_width(WIDTH);
    title(ui, WIDTH, &format!("Remove {name}?"));
    note(
        ui,
        "This takes the folder and its subfolders out of the catalog with all their photos and \
         edits, and can't be undone. The files stay on disk.",
    );
    if confirmed(ui, state) {
        state.remove_folder(folder);
    }
}

/// Refining the rejects. Taking them out of the catalog is the default; sending the files to
/// the trash is a separate choice that has to be ticked, and never deletes for good.
pub(super) fn rejected(
    ui: &mut Ui,
    state: &mut AppState,
    mut trash: bool,
    variants: Vec<VariantId>,
    hidden: usize,
    source: &str,
) {
    ui.set_width(WIDTH);
    let count = variants.len();
    title(ui, WIDTH, &format!("Remove {} Rejected?", count_of(count, "Photo", "Photos")));
    note(ui, &format!("Rejected photos in {source} leave the catalog with their edits. This can't be undone."));
    if hidden > 0 {
        note(ui, &format!("{hidden} of them are folded away inside stacks."));
    }
    note(ui, "A photo with a virtual copy that isn't rejected is kept.");
    ui.add_space(theme::GRID * 2.0);
    let before = trash;
    crate::ui::widgets::controls::check_row(ui, &mut trash, "Also move the files to the trash");
    if trash {
        note(ui, "Each file and its sidecar go to your desktop trash, where you can restore them.");
    } else {
        note(ui, "The files stay on disk.");
    }
    ui.add_space(theme::GRID * 3.0);
    let confirm = if trash { "Remove and Trash" } else { "Remove from Catalog" };
    match button_row(ui, WIDTH, &[("Cancel", false), (confirm, true)]) {
        Some(0) => state.apply(Action::Cancel),
        Some(1) => {
            state.remove_rejected(variants, trash);
            return;
        }
        _ => {}
    }
    if trash != before {
        let source = source.to_owned();
        state.dialog = Some(crate::state::Dialog::RemoveRejected { trash, variants, hidden, source });
    }
}
