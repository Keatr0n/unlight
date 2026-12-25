//! Dragging the histogram, as in Lightroom: the tonal range under the pointer is a handle on
//! the Basic slider of the same name.

use crate::{
    renderer::Histogram,
    reveal::{self, Reveal},
    state::{
        AppState,
        edit::Step,
    },
    ui::{
        panels::zone_slider,
        widgets::histogram::{self, Input, Zone, ZoneDrag},
    },
};
use eframe::egui::{Context, Id, Ui};
use unlight_recipe::Recipe;

/// Share of a slider's range that a drag across the whole histogram covers.
const DRAG_REACH: f32 = 0.4;
const FINE: f32 = 0.1;

/// Where the slider would be without the rounding of what is stored, so slow drags still
/// make progress.
#[derive(Clone, Copy, Default)]
struct Exact(f32);

fn hovered_slot() -> Id {
    Id::unique("histogram hovered zone")
}

fn exact_slot() -> Id {
    Id::unique("histogram drag exact")
}

/// The zone the pointer is on, so its slider can light up.
pub fn hovered(ctx: &Context) -> Option<Zone> {
    ctx.data(|data| data.get_temp::<Option<Zone>>(hovered_slot())).flatten()
}

fn drag(ui: &Ui, state: &mut AppState, drag: ZoneDrag) {
    let Some(edit) = state.edit_mut() else {
        return;
    };
    let (spec, field) = zone_slider(drag.zone);
    let current = *field(&mut edit.recipe);
    let previous = ui.data(|data| data.get_temp::<Exact>(exact_slot()));
    let mut exact = match previous {
        Some(Exact(exact)) if !drag.started => exact,
        _ => current,
    };
    let scale = if drag.fine { FINE } else { 1.0 };
    exact = (exact + drag.moved * (spec.max - spec.min) * DRAG_REACH * scale).clamp(spec.min, spec.max);
    ui.data_mut(|data| data.insert_temp(exact_slot(), Exact(exact)));
    let target = spec.round(exact);
    if target != current {
        *field(&mut edit.recipe) = target;
        edit.note(spec.name, spec.format(target), Step::New);
    }
    if drag.reveal {
        let default = *field(&mut Recipe::default());
        if let Some(reveal) = Reveal::for_slider(spec, &edit.effective(), default, field) {
            reveal::publish(ui.ctx(), reveal);
        }
    }
}

fn reset(state: &mut AppState, zone: Zone) {
    let Some(edit) = state.edit_mut() else {
        return;
    };
    let (spec, field) = zone_slider(zone);
    let default = *field(&mut Recipe::default());
    if *field(&mut edit.recipe) != default {
        *field(&mut edit.recipe) = default;
        edit.note(spec.name, spec.format(default), Step::New);
    }
}

/// Draws the histogram and applies what was done to it. Returns true when a clip triangle was
/// clicked.
pub fn show(ui: &mut Ui, state: &mut AppState, histogram: Option<&Histogram>, clipping_tip: &str, editable: bool) -> bool {
    let texts = match state.edit_mut() {
        Some(edit) => Zone::ALL.map(|zone| {
            let (spec, field) = zone_slider(zone);
            spec.format(*field(&mut edit.recipe))
        }),
        None => Zone::ALL.map(|_| String::new()),
    };
    let value_text = |zone: Zone| {
        let index = Zone::ALL.iter().position(|each| *each == zone).unwrap_or(0);
        texts[index].clone()
    };
    let input = Input {
        histogram,
        clipping: state.clipping,
        clipping_tip,
        editable,
        value_text: &value_text,
    };
    let events = histogram::show(ui, &input);
    ui.data_mut(|data| data.insert_temp(hovered_slot(), events.hovered));
    match events.drag {
        Some(moved) => drag(ui, state, moved),
        None => {
            ui.data_mut(|data| data.remove_temp::<Exact>(exact_slot()));
        }
    }
    if let Some(zone) = events.reset {
        reset(state, zone);
    }
    events.clip_clicked
}
