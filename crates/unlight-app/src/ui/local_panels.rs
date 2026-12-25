//! The panels of the Masks, Healing and Red Eye tools.

use crate::{
    reveal::{self, Reveal},
    action::{Action, tip},
    state::{
        AppState,
        edit::{PhotoEdit, Step},
        local::BrushSettings,
    },
    ui::{
        mask_list, theme,
        widgets::{
            controls::{check_row, note, segmented, subheading, text_button},
            icons::{self, Icon},
            slider::{Slider, Spec},
        },
    },
};
use eframe::egui::{Align2, Rect, Role, Sense, Ui, WidgetInfo, collapsing_header::CollapsingState, pos2, vec2};
use unlight_recipe::{HealMode, LocalAdjustments, MaskComponent, MaskShape, Recipe};

const EXPOSURE: Spec = Spec::bipolar("Exposure", 4.0)
    .decimals(2, 0.05)
    .named("Mask Exposure");
const TEMPERATURE: Spec = Spec::bipolar("Temp", 100.0).named("Mask Temperature");
const TINT: Spec = Spec::bipolar("Tint", 100.0).named("Mask Tint");
const CONTRAST: Spec = Spec::bipolar("Contrast", 100.0).named("Mask Contrast");
const HIGHLIGHTS: Spec = Spec::bipolar("Highlights", 100.0).named("Mask Highlights");
const SHADOWS: Spec = Spec::bipolar("Shadows", 100.0).named("Mask Shadows");
const WHITES: Spec = Spec::bipolar("Whites", 100.0).named("Mask Whites");
const BLACKS: Spec = Spec::bipolar("Blacks", 100.0).named("Mask Blacks");
const TEXTURE: Spec = Spec::bipolar("Texture", 100.0).named("Mask Texture");
const CLARITY: Spec = Spec::bipolar("Clarity", 100.0).named("Mask Clarity");
const DEHAZE: Spec = Spec::bipolar("Dehaze", 100.0).named("Mask Dehaze");
const HUE: Spec = Spec::bipolar("Hue", 100.0).named("Mask Hue");
const SATURATION: Spec = Spec::bipolar("Saturation", 100.0).named("Mask Saturation");
const SHARPNESS: Spec = Spec::bipolar("Sharpness", 100.0).named("Mask Sharpness");
const NOISE: Spec = Spec::bipolar("Noise", 100.0).named("Mask Noise");

const AMOUNT: Spec = Spec::range("Amount", 0.0, 200.0).suffix("%").named("Mask Amount");

const SIZE: Spec = Spec::amount("Size", 100.0).decimals(1, 0.5).named("Brush Size");
const FEATHER: Spec = Spec::amount("Feather", 100.0).named("Brush Feather");
const FLOW: Spec = Spec::amount("Flow", 100.0).named("Brush Flow");
const RADIAL_FEATHER: Spec = Spec::amount("Feather", 100.0).named("Mask Feather");
const LOW: Spec = Spec::amount("Low", 100.0).named("Range Low");
const HIGH: Spec = Spec::amount("High", 100.0).named("Range High");
const SMOOTHNESS: Spec = Spec::amount("Smoothness", 100.0).named("Range Smoothness");
const TOLERANCE: Spec = Spec::amount("Tolerance", 100.0).named("Color Tolerance");

const SPOT_SIZE: Spec = Spec::amount("Size", 100.0).decimals(1, 0.2).named("Spot Size");
const SPOT_FEATHER: Spec = Spec::amount("Feather", 100.0).named("Spot Feather");
const SPOT_OPACITY: Spec = Spec::amount("Opacity", 100.0).named("Spot Opacity");
const PUPIL: Spec = Spec::amount("Pupil Size", 100.0).named("Pupil Size");
const DARKEN: Spec = Spec::amount("Darken", 100.0).named("Red Eye Darken");

/// Size sliders reach 100 at the largest radius, a fifth of the long edge.
const SIZE_SCALE: f32 = 500.0;

type Adjustment = fn(&mut LocalAdjustments) -> &mut f32;

const ADJUSTMENTS: [(&Spec, Adjustment); 15] = [
    (&TEMPERATURE, |a| &mut a.temperature),
    (&TINT, |a| &mut a.tint),
    (&EXPOSURE, |a| &mut a.exposure),
    (&CONTRAST, |a| &mut a.contrast),
    (&HIGHLIGHTS, |a| &mut a.highlights),
    (&SHADOWS, |a| &mut a.shadows),
    (&WHITES, |a| &mut a.whites),
    (&BLACKS, |a| &mut a.blacks),
    (&TEXTURE, |a| &mut a.texture),
    (&CLARITY, |a| &mut a.clarity),
    (&DEHAZE, |a| &mut a.dehaze),
    (&HUE, |a| &mut a.hue),
    (&SATURATION, |a| &mut a.saturation),
    (&SHARPNESS, |a| &mut a.sharpness),
    (&NOISE, |a| &mut a.noise),
];

/// A 0..=1 setting on a 0..=100 slider. Returns whether it moved, and how.
fn share(ui: &mut Ui, spec: &Spec, value: &mut f32, default: f32) -> Option<Step> {
    let mut percent = *value * 100.0;
    let change = Slider::new(spec, &mut percent, default * 100.0).show(ui).change;
    if change.is_some() {
        *value = percent / 100.0;
    }
    change
}

/// The same, but bound to the recipe, so that moving it is an edit with a history step.
fn recipe_share(
    ui: &mut Ui,
    edit: &mut PhotoEdit,
    spec: &Spec,
    default: f32,
    field: impl Fn(&mut Recipe) -> Option<&mut f32>,
) {
    let Some(value) = field(&mut edit.recipe) else {
        return;
    };
    if let Some(step) = share(ui, spec, value, default) {
        let text = spec.format(*value * 100.0);
        edit.note(spec.name, text, step);
    }
}

fn brush_controls(ui: &mut Ui, brush: &mut BrushSettings) {
    subheading(ui, "Brush");
    let mut size = brush.radius * SIZE_SCALE;
    if Slider::new(&SIZE, &mut size, BrushSettings::default().radius * SIZE_SCALE)
        .tooltip("[ and ] change this")
        .show(ui)
        .change
        .is_some()
    {
        brush.radius = (size / SIZE_SCALE).max(1e-4);
    }
    share(ui, &FEATHER, &mut brush.feather, BrushSettings::default().feather);
    share(ui, &FLOW, &mut brush.flow, BrushSettings::default().flow);
    check_row(ui, &mut brush.auto_mask, "Auto Mask");
    check_row(ui, &mut brush.erase, "Erase  (or hold Alt)");
}

/// The controls of one component of a mask, for the shapes that have any.
/// Returns whether to sample another colour.
fn component_controls(ui: &mut Ui, edit: &mut PhotoEdit, mask: usize, index: usize) -> bool {
    let part = |recipe: &mut Recipe| {
        let component: Option<&mut MaskComponent> = recipe.masks.get_mut(mask)?.components.get_mut(index);
        component.map(|component| component.shape.clone())
    };
    match part(&mut edit.recipe) {
        Some(MaskShape::Radial { .. }) => {
            subheading(ui, "Radial");
            recipe_share(ui, edit, &RADIAL_FEATHER, 0.5, move |recipe| {
                match &mut recipe.masks.get_mut(mask)?.components.get_mut(index)?.shape {
                    MaskShape::Radial { feather, .. } => Some(feather),
                    _ => None,
                }
            });
        }
        Some(MaskShape::LuminanceRange { .. }) => {
            subheading(ui, "Luminance Range");
            range_slider(ui, edit, (mask, index), &LOW, 0.5, |low, _, _| low);
            range_slider(ui, edit, (mask, index), &HIGH, 1.0, |_, high, _| high);
            range_slider(ui, edit, (mask, index), &SMOOTHNESS, 0.3, |_, _, smoothness| {
                smoothness
            });
        }
        Some(MaskShape::ColorRange { samples, .. }) => {
            subheading(ui, "Color Range");
            note(ui, &format!("{} colors sampled", samples.len()));
            ui.add_space(theme::GRID);
            let width = ui.available_width();
            let sample = text_button(ui, "Sample Color", false, width).clicked();
            recipe_share(ui, edit, &TOLERANCE, 0.5, move |recipe| {
                match &mut recipe.masks.get_mut(mask)?.components.get_mut(index)?.shape {
                    MaskShape::ColorRange { tolerance, .. } => Some(tolerance),
                    _ => None,
                }
            });
            return sample;
        }
        _ => {}
    }
    false
}

fn range_slider(
    ui: &mut Ui,
    edit: &mut PhotoEdit,
    (mask, index): (usize, usize),
    spec: &Spec,
    default: f32,
    pick: for<'a> fn(&'a mut f32, &'a mut f32, &'a mut f32) -> &'a mut f32,
) {
    recipe_share(ui, edit, spec, default, move |recipe| {
        match &mut recipe.masks.get_mut(mask)?.components.get_mut(index)?.shape {
            MaskShape::LuminanceRange {
                low,
                high,
                smoothness,
            } => Some(pick(low, high, smoothness)),
            _ => None,
        }
    });
}

/// The adjustments in the order the groups show them, by place in `ADJUSTMENTS`.
const GROUPS: [(&str, &[usize]); 4] = [
    ("Light", &[2, 3, 4, 5, 6, 7]),
    ("Color", &[0, 1, 11, 12]),
    ("Effects", &[8, 9, 10]),
    ("Detail", &[13, 14]),
];

/// A collapsible heading, with a reset once anything under it has moved. Returns whether it
/// is open and whether reset was pressed.
fn group_header(ui: &mut Ui, title: &str, modified: bool) -> (CollapsingState, bool) {
    let id = ui.make_persistent_id(("mask group", title));
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, true);
    let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    row.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), state.is_open(), title));
    if row.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme::PANEL_HOVER);
    }
    let openness = state.openness(ui.ctx());
    icons::chevron(ui.painter(), pos2(rect.left() + 8.0, rect.center().y), openness, theme::TEXT_FAINT);
    ui.painter().text(
        pos2(rect.left() + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::medium(12.0),
        theme::TEXT,
    );
    let mut reset = false;
    if modified {
        let area = Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(20.0, 20.0));
        let label = format!("Reset {title}");
        let button = ui.interact(area, id.with("reset"), Sense::click());
        button.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), &label));
        let color = if button.hovered() { theme::TEXT } else { theme::TEXT_FAINT };
        icons::paint(ui.painter(), area, Icon::Reset, color);
        reset = button.clicked();
        let _ = button.on_hover_text(label);
        if !reset && row.clicked() && !area.contains(row.interact_pointer_pos().unwrap_or_default()) {
            state.toggle(ui);
        }
    } else if row.clicked() {
        state.toggle(ui);
    }
    (state, reset)
}

/// Shows on the photo where a mask's slider acts, while Alt is held on it.
fn reveal_adjustment(ui: &Ui, edit: &PhotoEdit, index: usize, spec: &Spec, field: Adjustment) {
    let base = edit.effective();
    if index < base.masks.len()
        && let Some(reveal) = Reveal::for_slider(spec, &base, 0.0, |recipe| field(&mut recipe.masks[index].adjustments))
    {
        reveal::publish(ui.ctx(), reveal);
    }
}

fn adjustment_group(ui: &mut Ui, edit: &mut PhotoEdit, index: usize, (title, members): (&str, &[usize])) {
    let Some(current) = edit.recipe.masks.get_mut(index) else {
        return;
    };
    let modified = members.iter().any(|place| *(ADJUSTMENTS[*place].1)(&mut current.adjustments) != 0.0);
    let (mut state, reset) = group_header(ui, title, modified);
    if reset {
        for place in members {
            *(ADJUSTMENTS[*place].1)(&mut current.adjustments) = 0.0;
        }
        edit.note(&format!("Reset {title}"), "", Step::New);
    }
    state.show_body_unindented(ui, |ui| {
        for place in members {
            let (spec, field) = ADJUSTMENTS[*place];
            let Some(mask) = edit.recipe.masks.get_mut(index) else {
                return;
            };
            let value = field(&mut mask.adjustments);
            let result = Slider::new(spec, value, 0.0).show(ui);
            let text = spec.format(*value);
            if let Some(step) = result.change {
                edit.note(spec.name, text, step);
            }
            if result.reveal {
                reveal_adjustment(ui, edit, index, spec, field);
            }
        }
        ui.add_space(theme::GRID);
    });
}

fn amount(ui: &mut Ui, edit: &mut PhotoEdit, index: usize) {
    let Some(mask) = edit.recipe.masks.get_mut(index) else {
        return;
    };
    let mut percent = mask.amount * 100.0;
    let Some(step) = Slider::new(&AMOUNT, &mut percent, 100.0)
        .tooltip("Scales every adjustment below")
        .show(ui)
        .change
    else {
        return;
    };
    mask.amount = percent / 100.0;
    let text = AMOUNT.format(percent);
    edit.note(AMOUNT.name, text, step);
}

fn adjustments(ui: &mut Ui, edit: &mut PhotoEdit, index: usize) {
    ui.add_space(theme::GRID * 2.0);
    amount(ui, edit, index);
    ui.push_id("mask adjustments", |ui| {
        for group in GROUPS {
            adjustment_group(ui, edit, index, group);
        }
    });
}

pub fn masks(ui: &mut Ui, state: &mut AppState) {
    mask_list::new_mask(ui, state);
    #[cfg(feature = "ai")]
    {
        let retry = crate::ui::ai_tools::status_card(ui, &mut state.ai, state.local.ai_kind);
        if let Some(kind) = retry {
            mask_list::start_kind(state, kind);
        }
    }
    mask_list::list(ui, state);
    let Some(index) = state.current_mask_index() else {
        if state.edit().is_some_and(|edit| edit.recipe.masks.is_empty()) {
            return;
        }
        ui.add_space(theme::GRID);
        note(ui, "Select a mask to adjust it.");
        return;
    };
    ui.add_space(theme::GRID);
    let mut overlay = state.local.overlay;
    check_row(ui, &mut overlay, "Show Overlay").on_hover_text(tip("Show the mask in red", Action::ToggleMaskOverlay));
    state.local.overlay = overlay;

    let count = state.current_mask().map_or(0, |mask| mask.components.len());
    let target = state.current_component().or((count == 1).then_some(0));
    let brush_target = target.is_some_and(|component| {
        state.current_mask().is_some_and(|mask| matches!(mask.components[component].shape, MaskShape::Brush { .. }))
    });
    if brush_target {
        brush_controls(ui, &mut state.local.brush);
    }
    if state.local.picking_colour {
        note(ui, "Click the color to select on the photo.");
    }
    let mut sample = false;
    if let (Some(component), Some(edit)) = (target, state.edit_mut()) {
        sample = component_controls(ui, edit, index, component);
    }
    if sample {
        state.local.picking_colour = true;
    }
    if let Some(edit) = state.edit_mut() {
        adjustments(ui, edit, index);
    }
}

pub fn heal(ui: &mut Ui, state: &mut AppState) {
    let selected = state.local.spot;
    subheading(ui, "Spot");
    let mut settings = state.local.heal;
    if segmented(
        ui,
        &mut settings.mode,
        &[(HealMode::Heal, "Heal"), (HealMode::Clone, "Clone")],
    ) && let Some(edit) = state.edit_mut()
        && let Some(spot) = selected.and_then(|index| edit.recipe.healing.get_mut(index))
    {
        spot.mode = settings.mode;
        edit.note("Spot Mode", "", Step::New);
    }
    ui.add_space(theme::GRID);
    let mut size = settings.radius * SIZE_SCALE;
    let size_change = Slider::new(&SPOT_SIZE, &mut size, 6.0)
        .tooltip("[ and ] change this")
        .show(ui)
        .change;
    settings.radius = (size / SIZE_SCALE).max(0.002);
    let feather_change = share(ui, &SPOT_FEATHER, &mut settings.feather, 0.5);
    let opacity_change = share(ui, &SPOT_OPACITY, &mut settings.opacity, 1.0);
    state.local.heal = settings;
    if let Some(step) = size_change.or(feather_change).or(opacity_change)
        && let Some(edit) = state.edit_mut()
        && let Some(spot) = selected.and_then(|index| edit.recipe.healing.get_mut(index))
    {
        spot.radius = settings.radius;
        spot.feather = settings.feather;
        spot.opacity = settings.opacity;
        edit.note("Spot", "", step);
    }
    if let Some(index) = selected.filter(|index| state.edit().is_some_and(|edit| *index < edit.recipe.healing.len())) {
        ui.add_space(theme::GRID * 2.0);
        let width = ui.available_width();
        if text_button(ui, "Remove Spot", false, width).clicked() {
            state.delete_spot(index);
        }
    }
    ui.add_space(theme::GRID * 2.0);
    note(
        ui,
        "Click a spot to heal it. Drag either circle to move it. Right-click removes it.",
    );
}

pub fn red_eye(ui: &mut Ui, state: &mut AppState) {
    let selected = state.local.eye;
    subheading(ui, "Red Eye");
    let mut settings = state.local.eyes;
    let pupil_change = share(ui, &PUPIL, &mut settings.pupil_size, 0.8);
    let darken_change = share(ui, &DARKEN, &mut settings.darken, 0.5);
    state.local.eyes = settings;
    if let Some(step) = pupil_change.or(darken_change)
        && let Some(edit) = state.edit_mut()
        && let Some(eye) = selected.and_then(|index| edit.recipe.red_eye.get_mut(index))
    {
        eye.pupil_size = settings.pupil_size;
        eye.darken = settings.darken;
        edit.note("Red Eye", "", step);
    }
    if let Some(index) = selected.filter(|index| state.edit().is_some_and(|edit| *index < edit.recipe.red_eye.len())) {
        ui.add_space(theme::GRID * 2.0);
        let width = ui.available_width();
        if text_button(ui, "Remove Eye", false, width).clicked() {
            state.delete_eye(index);
        }
    }
    ui.add_space(theme::GRID * 2.0);
    note(
        ui,
        "Click an eye. Drag to move it, right-click to remove it, [ and ] to resize.",
    );
}
