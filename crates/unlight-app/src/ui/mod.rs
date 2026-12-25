//! Drawing. Everything here reads and writes `AppState`; the logic it calls lives in `state`.

#[cfg(feature = "ai")]
pub mod ai_tools;
pub mod crop_overlay;
pub mod dialogs;
pub mod dnd;
pub mod export_status;
pub mod filmstrip;
pub mod guides_overlay;
pub mod histogram_zones;
pub mod left_panel;
pub mod library;
pub mod local_overlay;
pub mod local_panels;
pub mod mask_icons;
pub mod mask_list;
pub mod panels;
pub mod photo_menu;
pub mod proof_panel;
pub mod right_panel;
pub mod stack_badge;
pub mod theme;
pub mod toolbar;
pub mod top_bar;
pub mod viewport;
pub mod widgets;
