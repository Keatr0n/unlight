//! Everything the user can trigger by name, and Lightroom's keyboard bindings for it. Tooltips
//! read the same table, so a shortcut shown is always a shortcut that works.

use crate::state::Tool;
use eframe::egui::{Key, KeyboardShortcut, ModifierNames, Modifiers};
use unlight_catalog::{Flag, Label};
use unlight_raw::MergeKind;
use unlight_recipe::Orientation;

/// The turns on offer, in menu order.
pub const TURNS: [(&str, Orientation); 4] = [
    ("Rotate Left", Orientation::RotateCcw),
    ("Rotate Right", Orientation::RotateCw),
    ("Flip Horizontal", Orientation::MirrorX),
    ("Flip Vertical", Orientation::MirrorY),
];

pub fn turn_label(turn: Orientation) -> &'static str {
    TURNS.iter().find(|(_, each)| *each == turn).map_or("Turn", |(label, _)| label)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ShowGrid,
    ShowLoupe,
    ShowCompare,
    ShowSurvey,
    ShowDevelop,
    SetFlag(Flag),
    SetRating(u8),
    ToggleLabel(Label),
    NextPhoto,
    PreviousPhoto,
    PhotoAbove,
    PhotoBelow,
    SelectAll,
    SelectNone,
    ToggleClipping,
    ToggleTool(Tool),
    ToggleCompare,
    CompareSplit,
    CompareSideBySide,
    ToggleZoom,
    ZoomIn,
    ZoomOut,
    Undo,
    Redo,
    ToggleSidePanels,
    ToggleAllPanels,
    ToggleFilmstrip,
    ToggleFullscreen,
    CycleLights,
    CopySettings,
    PasteSettings,
    ResetAll,
    ToggleBlackAndWhite,
    AutoTone,
    ToggleSoftProof,
    ToggleGamutWarning,
    VirtualCopy,
    OpenImport,
    OpenExport,
    /// Exports the selection with the settings of the last export, without asking.
    ExportWithPrevious,
    /// Exports the selection with a preset, by its place in the preset list.
    ExportPreset(usize),
    PhotoMerge(MergeKind),
    /// Opens AI Denoise for the selected photos.
    Denoise,
    /// Turns or flips the selection, as seen on screen.
    Turn(Orientation),
    Confirm,
    Cancel,
    ToggleAspectLock,
    ToggleMaskOverlay,
    ToolSmaller,
    ToolLarger,
    DeleteSelected,
    ShowShortcuts,
    ToggleQuickCollection,
    /// Rates, then moves to the next photo, whatever the auto-advance setting.
    RateAndAdvance(u8),
    FlagAndAdvance(Flag),
    ToggleAutoAdvance,
    StackPhotos,
    UnstackPhotos,
    /// Collapses or expands the focused photo's stack. `S` does this in the Library.
    ToggleStackCollapsed,
    SetStackCover,
    AutoStack,
    StackWithCopies,
    ShowInFileManager,
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};

const CTRL_ALT_SHIFT: Modifiers = Modifiers {
    shift: true,
    alt: true,
    ..Modifiers::COMMAND
};

/// Checked in order, so longer chords come first.
pub const BINDINGS: &[(Modifiers, Key, Action)] = &[
    (CTRL_ALT_SHIFT, Key::E, Action::ExportWithPrevious),
    (CTRL_SHIFT, Key::Z, Action::Redo),
    (CTRL_SHIFT, Key::C, Action::CopySettings),
    (CTRL_SHIFT, Key::V, Action::PasteSettings),
    (CTRL_SHIFT, Key::R, Action::ResetAll),
    (CTRL_SHIFT, Key::G, Action::UnstackPhotos),
    (CTRL_SHIFT, Key::E, Action::OpenExport),
    (CTRL_SHIFT, Key::I, Action::OpenImport),
    (CTRL, Key::OpenBracket, Action::Turn(Orientation::RotateCcw)),
    (CTRL, Key::CloseBracket, Action::Turn(Orientation::RotateCw)),
    (CTRL, Key::G, Action::StackPhotos),
    (CTRL, Key::H, Action::PhotoMerge(MergeKind::Hdr)),
    (CTRL, Key::M, Action::PhotoMerge(MergeKind::Panorama)),
    (CTRL, Key::Z, Action::Undo),
    (CTRL, Key::U, Action::AutoTone),
    (CTRL, Key::O, Action::OpenImport),
    (CTRL, Key::A, Action::SelectAll),
    (CTRL, Key::D, Action::SelectNone),
    (CTRL, Key::Quote, Action::VirtualCopy),
    (CTRL, Key::Equals, Action::ZoomIn),
    (CTRL, Key::Plus, Action::ZoomIn),
    (CTRL, Key::Minus, Action::ZoomOut),
    (SHIFT, Key::Tab, Action::ToggleAllPanels),
    (SHIFT, Key::S, Action::ToggleGamutWarning),
    (SHIFT, Key::P, Action::FlagAndAdvance(Flag::Pick)),
    (SHIFT, Key::X, Action::FlagAndAdvance(Flag::Reject)),
    (SHIFT, Key::U, Action::FlagAndAdvance(Flag::Unflagged)),
    (SHIFT, Key::Num0, Action::RateAndAdvance(0)),
    (SHIFT, Key::Num1, Action::RateAndAdvance(1)),
    (SHIFT, Key::Num2, Action::RateAndAdvance(2)),
    (SHIFT, Key::Num3, Action::RateAndAdvance(3)),
    (SHIFT, Key::Num4, Action::RateAndAdvance(4)),
    (SHIFT, Key::Num5, Action::RateAndAdvance(5)),
    (ALT, Key::Y, Action::CompareSplit),
    (NONE, Key::G, Action::ShowGrid),
    (NONE, Key::D, Action::ShowDevelop),
    (NONE, Key::E, Action::ShowLoupe),
    (NONE, Key::C, Action::ShowCompare),
    (NONE, Key::N, Action::ShowSurvey),
    (NONE, Key::B, Action::ToggleQuickCollection),
    (NONE, Key::P, Action::SetFlag(Flag::Pick)),
    (NONE, Key::X, Action::SetFlag(Flag::Reject)),
    (NONE, Key::U, Action::SetFlag(Flag::Unflagged)),
    (NONE, Key::Num0, Action::SetRating(0)),
    (NONE, Key::Num1, Action::SetRating(1)),
    (NONE, Key::Num2, Action::SetRating(2)),
    (NONE, Key::Num3, Action::SetRating(3)),
    (NONE, Key::Num4, Action::SetRating(4)),
    (NONE, Key::Num5, Action::SetRating(5)),
    (NONE, Key::Num6, Action::ToggleLabel(Label::Red)),
    (NONE, Key::Num7, Action::ToggleLabel(Label::Yellow)),
    (NONE, Key::Num8, Action::ToggleLabel(Label::Green)),
    (NONE, Key::Num9, Action::ToggleLabel(Label::Blue)),
    (NONE, Key::ArrowRight, Action::NextPhoto),
    (NONE, Key::ArrowLeft, Action::PreviousPhoto),
    (NONE, Key::ArrowUp, Action::PhotoAbove),
    (NONE, Key::ArrowDown, Action::PhotoBelow),
    (NONE, Key::J, Action::ToggleClipping),
    (NONE, Key::R, Action::ToggleTool(Tool::Crop)),
    (NONE, Key::Q, Action::ToggleTool(Tool::Heal)),
    (NONE, Key::M, Action::ToggleTool(Tool::Masks)),
    (NONE, Key::O, Action::ToggleMaskOverlay),
    (NONE, Key::OpenBracket, Action::ToolSmaller),
    (NONE, Key::CloseBracket, Action::ToolLarger),
    (NONE, Key::Delete, Action::DeleteSelected),
    (NONE, Key::Backslash, Action::ToggleCompare),
    (NONE, Key::Y, Action::CompareSideBySide),
    (NONE, Key::Z, Action::ToggleZoom),
    (NONE, Key::Tab, Action::ToggleSidePanels),
    (NONE, Key::F, Action::ToggleFullscreen),
    (NONE, Key::L, Action::CycleLights),
    (NONE, Key::V, Action::ToggleBlackAndWhite),
    (NONE, Key::S, Action::ToggleSoftProof),
    (NONE, Key::T, Action::ToggleFilmstrip),
    (NONE, Key::A, Action::ToggleAspectLock),
    (NONE, Key::Enter, Action::Confirm),
    (NONE, Key::Escape, Action::Cancel),
    (NONE, Key::Questionmark, Action::ShowShortcuts),
];

/// The key for an action as text, such as `Ctrl+Shift+Z`.
pub fn shortcut_text(action: Action) -> Option<String> {
    let (modifiers, key, _) = BINDINGS.iter().find(|(_, _, bound)| *bound == action)?;
    let shortcut = KeyboardShortcut::new(*modifiers, *key);
    let text = shortcut.format(&ModifierNames::NAMES, false);
    Some(text.replace("OpenBracket", "[").replace("CloseBracket", "]").replace("Questionmark", "?"))
}

/// Tooltip text that teaches the shortcut.
pub fn tip(label: &str, action: Action) -> String {
    match shortcut_text(action) {
        Some(keys) => format!("{label}  ({keys})"),
        None => label.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_two_bindings_share_a_key() {
        for (index, (modifiers, key, _)) in BINDINGS.iter().enumerate() {
            let duplicate = BINDINGS[index + 1..]
                .iter()
                .any(|(other_modifiers, other_key, _)| other_modifiers == modifiers && other_key == key);
            assert!(!duplicate, "{modifiers:?} {key:?} is bound twice");
        }
    }

    #[test]
    fn tooltips_show_the_real_binding() {
        assert_eq!(tip("Undo", Action::Undo), "Undo  (Ctrl+Z)");
        assert_eq!(tip("Redo", Action::Redo), "Redo  (Ctrl+Shift+Z)");
        let right = Action::Turn(Orientation::RotateCw);
        assert_eq!(tip("Rotate Right", right), "Rotate Right  (Ctrl+])");
        assert_eq!(tip("Smaller", Action::ToolSmaller), "Smaller  ([)");
        assert_eq!(tip("Crop", Action::ToggleTool(Tool::Crop)), "Crop  (R)");
    }
}
