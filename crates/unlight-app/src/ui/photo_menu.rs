//! The organising items every photo's right-click menu shares: rating, flag, label, the
//! Quick Collection, collections, stacks and the file manager.

use crate::{
    action::Action,
    state::AppState,
};
use eframe::egui::Ui;
use unlight_catalog::{CollectionId, Flag, Label};

/// What the menu asked for. Applied after the frame's layout, since the menu only borrows
/// the state to read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Do(Action),
    AddToCollection(CollectionId),
}

pub fn apply(state: &mut AppState, choice: Choice) {
    match choice {
        Choice::Do(action) => state.apply(action),
        Choice::AddToCollection(collection) => {
            let ids = state.library.selection();
            state.drop_on_collection(collection, ids);
        }
    }
}

fn pick(ui: &mut Ui, label: &str, action: Action, chosen: &mut Option<Choice>) {
    if ui.button(label).clicked() {
        *chosen = Some(Choice::Do(action));
        ui.close();
    }
}

/// Adds the shared items to a menu that's already open.
pub fn items(ui: &mut Ui, state: &AppState) -> Option<Choice> {
    let mut chosen = None;
    ui.menu_button("Set Rating", |ui| {
        for stars in 0..=5u8 {
            let label = if stars == 0 { "None".to_owned() } else { "★".repeat(stars as usize) };
            pick(ui, &label, Action::SetRating(stars), &mut chosen);
        }
    });
    ui.menu_button("Set Flag", |ui| {
        pick(ui, "Pick", Action::SetFlag(Flag::Pick), &mut chosen);
        pick(ui, "Unflagged", Action::SetFlag(Flag::Unflagged), &mut chosen);
        pick(ui, "Rejected", Action::SetFlag(Flag::Reject), &mut chosen);
    });
    ui.menu_button("Set Color Label", |ui| {
        let labels =
            [Label::Red, Label::Yellow, Label::Green, Label::Blue, Label::Purple];
        for label in labels {
            pick(ui, crate::state::library::label_name(label), Action::ToggleLabel(label), &mut chosen);
        }
    });
    ui.separator();
    pick(ui, "Add to Quick Collection  (B)", Action::ToggleQuickCollection, &mut chosen);
    let manual: Vec<_> = state
        .lists
        .collections
        .iter()
        .filter(|each| !each.is_set && each.rules.is_none() && !each.quick)
        .collect();
    ui.add_enabled_ui(!manual.is_empty(), |ui| {
        ui.menu_button("Add to Collection", |ui| {
            for collection in manual.iter().take(40) {
                if ui.button(&collection.name).clicked() {
                    chosen = Some(Choice::AddToCollection(collection.id));
                    ui.close();
                }
            }
        });
    });
    ui.menu_button("Stacking", |ui| {
        pick(ui, "Group into Stack  (Ctrl+G)", Action::StackPhotos, &mut chosen);
        pick(ui, "Unstack  (Ctrl+Shift+G)", Action::UnstackPhotos, &mut chosen);
        pick(ui, "Collapse or Expand  (S)", Action::ToggleStackCollapsed, &mut chosen);
        pick(ui, "Make Cover of Stack", Action::SetStackCover, &mut chosen);
        ui.separator();
        pick(ui, "Auto-Stack by Capture Time", Action::AutoStack, &mut chosen);
        pick(ui, "Stack Virtual Copies with Master", Action::StackWithCopies, &mut chosen);
    });
    pick(ui, "Show in File Manager", Action::ShowInFileManager, &mut chosen);
    chosen
}
