//! The Masks panel in each of its states, written out for looking at when `UNLIGHT_SNAPSHOTS`
//! is set, and checked to stay reachable in a small window.

mod support;

use eframe::egui::vec2;
use egui_kittest::kittest::Queryable;
use support::{editing_app, recipe, save};
use unlight_app::{
    action::Action,
    state::{Tool, local::MaskKind},
};

type Harness = egui_kittest::Harness<'static, unlight_app::app::App>;

fn settle(harness: &mut Harness) {
    harness.run_steps(4);
}

fn masks_open() -> support::TestApp {
    let mut harness = editing_app();
    harness.state_mut().state.apply(Action::ToggleTool(Tool::Masks));
    settle(&mut harness);
    harness
}

#[test]
fn the_panel_in_each_state() {
    let mut harness = masks_open();
    save(&mut harness, "mask-panel-empty");

    for kind in [MaskKind::Radial, MaskKind::Linear, MaskKind::Brush, MaskKind::Luminance, MaskKind::Colour] {
        harness.state_mut().state.add_mask(kind);
    }
    harness.state_mut().state.select_mask(1);
    harness.state_mut().state.add_component(MaskKind::Radial, true);
    if let Some(edit) = harness.state_mut().state.edit_mut() {
        edit.recipe.masks[1].adjustments.exposure = 0.8;
        edit.recipe.masks[1].adjustments.saturation = -25.0;
        edit.recipe.masks[3].enabled = false;
    }
    settle(&mut harness);
    save(&mut harness, "mask-panel-several");

    harness.state_mut().state.local.menu_open = true;
    settle(&mut harness);
    save(&mut harness, "mask-panel-menu");
    harness.state_mut().state.local.menu_open = false;

    harness.state_mut().state.select_mask(3);
    harness.state_mut().state.select_component(0);
    settle(&mut harness);
    save(&mut harness, "mask-panel-luminance");

    harness.state_mut().state.select_mask(2);
    settle(&mut harness);
    save(&mut harness, "mask-panel-brush");

    harness.set_size(vec2(960.0, 600.0));
    harness.state_mut().state.select_mask(1);
    settle(&mut harness);
    save(&mut harness, "mask-panel-small-window");
    assert_eq!(recipe(&harness).masks.len(), 5);
}

#[cfg(feature = "ai")]
#[test]
fn the_ai_card_in_each_state() {
    use unlight_ai::{MaskStore, ModelStore};
    use unlight_app::ai_tools::AiTools;
    let directory = tempfile::TempDir::new().unwrap();
    let mut harness = editing_app();
    harness.state_mut().state.ai = AiTools::with_stores(
        ModelStore::new(directory.path().join("models")),
        MaskStore::new(directory.path().join("masks")),
    )
    .unwrap();
    harness.state_mut().state.apply(Action::ToggleTool(Tool::Masks));
    settle(&mut harness);
    harness.get_by_label("Select Sky").click();
    settle(&mut harness);
    save(&mut harness, "mask-panel-ai-asking");

    harness.get_by_label("Not now").click();
    harness.state_mut().state.ai.message = Some("The download failed: no network.".into());
    settle(&mut harness);
    save(&mut harness, "mask-panel-ai-failed");
}
