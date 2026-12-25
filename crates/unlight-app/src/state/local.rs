//! The Masks, Healing and Red Eye tools: what's selected, what the brush is set to, and the
//! edits they make to a recipe. Positions are all in source coordinates, as the recipe stores
//! them, so a tool's work follows the crop and every warp.

use super::{AppState, Module, Tool, edit::Step};
use unlight_recipe::{BrushDab, HealMode, HealSpot, Mask, MaskComponent, MaskShape, Recipe, RedEye};

const MIN_BRUSH: f32 = 0.0005;
const MAX_BRUSH: f32 = 0.2;
/// How much `[` and `]` change a size by, as Lightroom's steps do.
const SIZE_STEP: f32 = 1.2;
/// Gap between dabs as a share of the radius. Any wider and a soft stroke goes lumpy.
const DAB_SPACING: f32 = 0.2;
const MIN_SPOT: f32 = 0.002;
const MAX_SPOT: f32 = 0.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskKind {
    Subject,
    Sky,
    Background,
    Brush,
    Linear,
    Radial,
    Luminance,
    Colour,
}

impl MaskKind {
    pub const ALL: [Self; 8] = [
        Self::Subject,
        Self::Sky,
        Self::Background,
        Self::Brush,
        Self::Linear,
        Self::Radial,
        Self::Luminance,
        Self::Colour,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Subject => "Subject",
            Self::Sky => "Sky",
            Self::Background => "Background",
            Self::Brush => "Brush",
            Self::Linear => "Linear Gradient",
            Self::Radial => "Radial Gradient",
            Self::Luminance => "Luminance Range",
            Self::Colour => "Color Range",
        }
    }

    /// Found by a model rather than drawn, so it takes a moment and can only start a mask.
    pub fn is_ai(self) -> bool {
        matches!(self, Self::Subject | Self::Sky | Self::Background)
    }

    /// What the kind of mask a shape is, for naming and icons.
    pub fn of(shape: &MaskShape) -> Self {
        match shape {
            MaskShape::Brush { .. } => Self::Brush,
            MaskShape::Linear { .. } => Self::Linear,
            MaskShape::Radial { .. } => Self::Radial,
            MaskShape::LuminanceRange { .. } => Self::Luminance,
            MaskShape::ColorRange { .. } => Self::Colour,
            MaskShape::Raster { .. } => Self::Subject,
        }
    }

    fn shape(self, center: [f32; 2]) -> Option<MaskShape> {
        Some(match self {
            Self::Subject | Self::Sky | Self::Background => return None,
            Self::Brush => MaskShape::Brush { dabs: Vec::new() },
            Self::Linear => MaskShape::Linear {
                start: [center[0], center[1] - 0.2],
                end: [center[0], center[1] + 0.2],
            },
            Self::Radial => MaskShape::Radial {
                center,
                radii: [0.2, 0.15],
                angle: 0.0,
                feather: 0.5,
                inverted: false,
            },
            Self::Luminance => MaskShape::LuminanceRange {
                low: 0.5,
                high: 1.0,
                smoothness: 0.3,
            },
            Self::Colour => MaskShape::ColorRange {
                samples: Vec::new(),
                tolerance: 0.5,
            },
        })
    }
}

/// The name a component shows in the panel.
pub fn component_name(component: &MaskComponent) -> &'static str {
    if *component == whole_frame() {
        return "Everything";
    }
    match component.shape {
        MaskShape::Raster { .. } => "Selection",
        ref shape => MaskKind::of(shape).name(),
    }
}

/// What choosing a kind of mask does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaskAction {
    #[default]
    New,
    Add,
    Subtract,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrushSettings {
    /// Share of the image's long edge.
    pub radius: f32,
    pub feather: f32,
    pub flow: f32,
    pub auto_mask: bool,
    pub erase: bool,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            radius: 0.03,
            feather: 0.6,
            flow: 0.7,
            auto_mask: false,
            erase: false,
        }
    }
}

impl BrushSettings {
    pub fn dab(&self, position: [f32; 2], erase: bool) -> BrushDab {
        BrushDab {
            position,
            radius: self.radius,
            feather: self.feather,
            flow: self.flow,
            erase,
            auto_mask: self.auto_mask,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HealSettings {
    pub mode: HealMode,
    pub radius: f32,
    pub feather: f32,
    pub opacity: f32,
}

impl Default for HealSettings {
    fn default() -> Self {
        Self {
            mode: HealMode::Heal,
            radius: 0.012,
            feather: 0.5,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeSettings {
    pub radius: f32,
    pub pupil_size: f32,
    pub darken: f32,
}

impl Default for EyeSettings {
    fn default() -> Self {
        Self {
            radius: 0.012,
            pupil_size: 0.8,
            darken: 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LocalTools {
    pub mask: Option<usize>,
    pub mask_action: MaskAction,
    pub spot: Option<usize>,
    pub eye: Option<usize>,
    pub brush: BrushSettings,
    pub heal: HealSettings,
    pub eyes: EyeSettings,
    /// Shows the selected mask in red.
    pub overlay: bool,
    /// The next click on the photo samples a colour for the selected mask.
    pub picking_colour: bool,
    /// The component of the selected mask the photo's handles and the panel's controls are on.
    pub component: Option<usize>,
    /// The kind menu is open in the panel.
    pub menu_open: bool,
    /// The mask under the pointer in the panel, shown on the photo while it is.
    pub hover_mask: Option<usize>,
    /// A stroke or handle is being dragged, which shows the mask however the checkbox is set.
    pub dragging: bool,
    /// The Subject, Sky or Background last asked for, so a failure can offer to try again.
    pub ai_kind: Option<MaskKind>,
}

fn scaled(value: f32, steps: i32, range: (f32, f32)) -> f32 {
    (value * SIZE_STEP.powi(steps)).clamp(range.0, range.1)
}

/// Selects the whole frame: an ellipse of no size, inverted.
pub fn whole_frame() -> MaskComponent {
    let shape = MaskShape::Radial {
        center: [0.5, 0.5],
        radii: [0.0; 2],
        angle: 0.0,
        feather: 0.0,
        inverted: true,
    };
    MaskComponent {
        shape,
        subtract: false,
    }
}

/// Flips a shape that carries its own way of being inverted. Returns whether it did.
fn invert_shape(shape: &mut MaskShape) -> bool {
    match shape {
        MaskShape::Radial { inverted, .. } | MaskShape::Raster { inverted, .. } => *inverted = !*inverted,
        MaskShape::Linear { start, end } => std::mem::swap(start, end),
        _ => return false,
    }
    true
}

/// Flips what a mask selects. A single shape with a flag of its own uses that. Anything else
/// goes the long way round: the whole frame, less everything it selected.
pub fn invert_mask(mask: &mut Mask) {
    if let [MaskComponent { shape, subtract: false }] = mask.components.as_mut_slice()
        && invert_shape(shape)
    {
        return;
    }
    if mask.components.first() == Some(&whole_frame()) {
        mask.components.remove(0);
    } else {
        mask.components.insert(0, whole_frame());
        mask.components[1..]
            .iter_mut()
            .for_each(|component| component.subtract = !component.subtract);
        return;
    }
    mask.components
        .iter_mut()
        .for_each(|component| component.subtract = !component.subtract);
}

/// Dabs from just after `from` up to `to`, evenly spaced. Distances are in shares of the long
/// edge, so spacing stays even whichever way the stroke runs on a wide frame. `axes` converts a
/// normalised difference to those units.
pub fn dabs_between(from: [f32; 2], to: [f32; 2], axes: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
    let length = ((to[0] - from[0]) * axes[0]).hypot((to[1] - from[1]) * axes[1]);
    let spacing = (radius * DAB_SPACING).max(1e-5);
    let count = (length / spacing).floor() as usize;
    (1..=count)
        .map(|step| {
            let along = step as f32 * spacing / length;
            [
                from[0] + (to[0] - from[0]) * along,
                from[1] + (to[1] - from[1]) * along,
            ]
        })
        .collect()
}

fn crop_center(recipe: &Recipe) -> [f32; 2] {
    let crop = &recipe.crop;
    [(crop.left + crop.right) * 0.5, (crop.top + crop.bottom) * 0.5]
}

impl AppState {
    fn selected_mask(&self) -> Option<usize> {
        let count = self.edit()?.recipe.masks.len();
        self.local.mask.filter(|index| *index < count)
    }

    /// The mask the tools are working on, if it's still there after an undo.
    pub fn current_mask(&self) -> Option<&Mask> {
        self.edit()?.recipe.masks.get(self.selected_mask()?)
    }

    pub fn current_mask_index(&self) -> Option<usize> {
        self.selected_mask()
    }

    /// The component of the selected mask that the panel and the photo are working on.
    pub fn current_component(&self) -> Option<usize> {
        let count = self.current_mask()?.components.len();
        self.local.component.filter(|index| *index < count)
    }

    /// The mask to show on the photo: the one the pointer is over in the panel, else the
    /// selected one while it's switched on or being worked.
    pub fn overlay_mask(&self) -> Option<usize> {
        if self.tool != Tool::Masks {
            return None;
        }
        let count = self.edit()?.recipe.masks.len();
        let hovered = self.local.hover_mask.filter(|index| *index < count);
        hovered.or_else(|| {
            self.selected_mask()
                .filter(|_| self.local.overlay || self.local.dragging)
        })
    }

    pub fn select_mask(&mut self, index: usize) {
        if index < self.edit().map_or(0, |edit| edit.recipe.masks.len()) {
            self.local.mask = Some(index);
            self.local.component = None;
            self.local.picking_colour = false;
        }
    }

    pub fn select_component(&mut self, index: usize) {
        if self.current_mask().is_some_and(|mask| index < mask.components.len()) {
            self.local.component = Some(index);
            self.local.picking_colour = false;
        }
    }

    /// Esc in the Masks tool steps back one level: the menu, then the component, then the
    /// mask. Returns whether there was something to step back from.
    pub fn step_back_in_masks(&mut self) -> bool {
        if self.tool != Tool::Masks {
            return false;
        }
        if self.local.menu_open || self.local.mask_action != MaskAction::New {
            self.local.menu_open = false;
            self.local.mask_action = MaskAction::New;
        } else if self.local.picking_colour {
            self.local.picking_colour = false;
        } else if self.current_component().is_some() {
            self.local.component = None;
        } else if self.selected_mask().is_some() {
            self.local.mask = None;
        } else {
            return false;
        }
        true
    }

    fn fresh_name(recipe: &Recipe, base: &str) -> String {
        let used = recipe
            .masks
            .iter()
            .filter(|mask| mask.name.starts_with(base))
            .count();
        format!("{base} {}", used + 1)
    }

    pub fn add_mask(&mut self, kind: MaskKind) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(shape) = kind.shape(crop_center(&edit.recipe)) else {
            return;
        };
        let name = Self::fresh_name(&edit.recipe, kind.name());
        edit.recipe.masks.push(Mask {
            name,
            components: vec![MaskComponent {
                shape,
                subtract: false,
            }],
            ..Mask::default()
        });
        let index = edit.recipe.masks.len() - 1;
        edit.note("Add Mask", kind.name(), Step::New);
        self.local.mask = Some(index);
        self.local.component = Some(0);
        self.local.menu_open = false;
        self.local.mask_action = MaskAction::New;
        self.local.picking_colour = kind == MaskKind::Colour;
    }

    /// Does whatever the panel is set to with a kind of mask.
    pub fn choose_mask_kind(&mut self, kind: MaskKind) {
        match self.local.mask_action {
            MaskAction::Add if self.selected_mask().is_some() => self.add_component(kind, false),
            MaskAction::Subtract if self.selected_mask().is_some() => self.add_component(kind, true),
            _ => self.add_mask(kind),
        }
    }

    /// Adds a shape to the selected mask, or takes one away from it.
    pub fn add_component(&mut self, kind: MaskKind, subtract: bool) {
        let Some(index) = self.selected_mask() else {
            return;
        };
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(shape) = kind.shape(crop_center(&edit.recipe)) else {
            return;
        };
        let components = &mut edit.recipe.masks[index].components;
        components.push(MaskComponent { shape, subtract });
        let added = components.len() - 1;
        edit.note(
            if subtract {
                "Subtract from Mask"
            } else {
                "Add to Mask"
            },
            kind.name(),
            Step::New,
        );
        self.local.component = Some(added);
        self.local.menu_open = false;
        self.local.mask_action = MaskAction::New;
        self.local.picking_colour = kind == MaskKind::Colour;
    }

    pub fn delete_mask(&mut self) {
        if let Some(index) = self.selected_mask() {
            self.delete_mask_at(index);
        }
    }

    pub fn delete_mask_at(&mut self, index: usize) {
        let selected = self.selected_mask();
        let Some(edit) = self.edit_mut() else {
            return;
        };
        if index >= edit.recipe.masks.len() {
            return;
        }
        edit.recipe.masks.remove(index);
        let left = edit.recipe.masks.len();
        edit.note("Delete Mask", "", Step::New);
        self.local.component = None;
        self.local.hover_mask = None;
        self.local.mask = match selected {
            Some(current) if current < index => Some(current),
            Some(current) if current > index => Some(current - 1),
            _ => (left > 0).then(|| index.min(left - 1)),
        };
    }

    /// Takes one shape out of a mask, or the whole mask if it was the only one.
    pub fn delete_component(&mut self, mask: usize, component: usize) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(target) = edit.recipe.masks.get_mut(mask) else {
            return;
        };
        if target.components.len() <= 1 {
            self.delete_mask_at(mask);
            return;
        }
        if component >= target.components.len() {
            return;
        }
        target.components.remove(component);
        edit.note("Delete Mask Component", "", Step::New);
        self.local.component = None;
        self.local.picking_colour = false;
    }

    pub fn duplicate_mask(&mut self) {
        if let Some(index) = self.selected_mask() {
            self.duplicate_mask_at(index, false);
        }
    }

    /// A copy right after the original, which becomes the selection. Optionally the copy is
    /// the opposite of it, as for a sky and its foreground.
    pub fn duplicate_mask_at(&mut self, index: usize, inverted: bool) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(original) = edit.recipe.masks.get(index) else {
            return;
        };
        let mut copy = original.clone();
        copy.name = format!("{} Copy", copy.name);
        if inverted {
            invert_mask(&mut copy);
        }
        edit.recipe.masks.insert(index + 1, copy);
        edit.note(
            if inverted {
                "Duplicate and Invert Mask"
            } else {
                "Duplicate Mask"
            },
            "",
            Step::New,
        );
        self.local.mask = Some(index + 1);
        self.local.component = None;
    }

    /// Moves a mask up or down the list. The selection stays on whichever mask it was on.
    pub fn move_mask(&mut self, index: usize, down: bool) {
        let selected = self.selected_mask();
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let other = if down { index + 1 } else { index.wrapping_sub(1) };
        if index >= edit.recipe.masks.len() || other >= edit.recipe.masks.len() {
            return;
        }
        edit.recipe.masks.swap(index, other);
        edit.note("Reorder Mask", "", Step::New);
        self.local.mask = match selected {
            Some(current) if current == index => Some(other),
            Some(current) if current == other => Some(index),
            kept => kept,
        };
    }

    pub fn rename_mask(&mut self, index: usize, name: &str) {
        let name = name.trim();
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(mask) = edit.recipe.masks.get_mut(index) else {
            return;
        };
        if name.is_empty() || mask.name == name {
            return;
        }
        mask.name = name.to_owned();
        edit.note("Rename Mask", name, Step::New);
    }

    pub fn set_mask_enabled(&mut self, index: usize, enabled: bool) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        if let Some(mask) = edit.recipe.masks.get_mut(index)
            && mask.enabled != enabled
        {
            mask.enabled = enabled;
            edit.note("Mask", if enabled { "On" } else { "Off" }, Step::New);
        }
    }

    pub fn set_component_subtract(&mut self, mask: usize, component: usize, subtract: bool) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        if let Some(part) = edit
            .recipe
            .masks
            .get_mut(mask)
            .and_then(|mask| mask.components.get_mut(component))
            && part.subtract != subtract
        {
            part.subtract = subtract;
            edit.note(if subtract { "Subtract Component" } else { "Add Component" }, "", Step::New);
        }
    }

    /// Flips what one shape selects, for those with a way to say so.
    pub fn invert_component(&mut self, mask: usize, component: usize) {
        let Some(edit) = self.edit_mut() else {
            return;
        };
        let Some(part) = edit
            .recipe
            .masks
            .get_mut(mask)
            .and_then(|mask| mask.components.get_mut(component))
        else {
            return;
        };
        if invert_shape(&mut part.shape) {
            edit.note("Invert Mask Component", "", Step::New);
        }
    }

    pub fn invert_current_mask(&mut self) {
        if let Some(index) = self.selected_mask() {
            self.invert_mask_at(index);
        }
    }

    pub fn invert_mask_at(&mut self, index: usize) {
        if let Some(edit) = self.edit_mut()
            && let Some(mask) = edit.recipe.masks.get_mut(index)
        {
            invert_mask(mask);
            edit.note("Invert Mask", "", Step::New);
            self.local.component = None;
        }
    }

    /// Adds a sampled colour to the selected mask's colour range.
    pub fn add_colour_sample(&mut self, colour: [f32; 3]) {
        let Some(index) = self.selected_mask() else {
            return;
        };
        if let Some(edit) = self.edit_mut() {
            let mut components = edit.recipe.masks[index].components.iter_mut().rev();
            let samples = components.find_map(|component| match &mut component.shape {
                MaskShape::ColorRange { samples, .. } => Some(samples),
                _ => None,
            });
            if let Some(samples) = samples {
                samples.push(colour);
                edit.note("Sample Color", "", Step::New);
            }
        }
        self.local.picking_colour = false;
    }

    /// A new spot at `target`, patched from `source`, which becomes the selection.
    pub fn add_heal_spot(&mut self, target: [f32; 2], source: [f32; 2]) {
        let settings = self.local.heal;
        let Some(edit) = self.edit_mut() else {
            return;
        };
        edit.recipe.healing.push(HealSpot {
            mode: settings.mode,
            target,
            source,
            radius: settings.radius,
            feather: settings.feather,
            opacity: settings.opacity,
        });
        let index = edit.recipe.healing.len() - 1;
        edit.note("Heal", "", Step::New);
        self.local.spot = Some(index);
    }

    pub fn add_red_eye(&mut self, center: [f32; 2]) {
        let settings = self.local.eyes;
        let Some(edit) = self.edit_mut() else {
            return;
        };
        edit.recipe.red_eye.push(RedEye {
            center,
            radius: settings.radius,
            pupil_size: settings.pupil_size,
            darken: settings.darken,
        });
        let index = edit.recipe.red_eye.len() - 1;
        edit.note("Red Eye", "", Step::New);
        self.local.eye = Some(index);
    }

    /// `[` and `]`: the brush, or whichever spot the tool has selected.
    pub fn resize_tool(&mut self, steps: i32) {
        let (spot, eye) = (self.local.spot, self.local.eye);
        match self.tool {
            Tool::Masks => {
                self.local.brush.radius = scaled(self.local.brush.radius, steps, (MIN_BRUSH, MAX_BRUSH));
            }
            Tool::Heal => {
                let radius = scaled(self.local.heal.radius, steps, (MIN_SPOT, MAX_SPOT));
                self.local.heal.radius = radius;
                if let Some(edit) = self.edit_mut()
                    && let Some(spot) = spot.and_then(|index| edit.recipe.healing.get_mut(index))
                {
                    spot.radius = scaled(spot.radius, steps, (MIN_SPOT, MAX_SPOT));
                    edit.note("Spot Size", "", Step::Burst);
                }
            }
            Tool::RedEye => {
                let radius = scaled(self.local.eyes.radius, steps, (MIN_SPOT, MAX_SPOT));
                self.local.eyes.radius = radius;
                if let Some(edit) = self.edit_mut()
                    && let Some(eye) = eye.and_then(|index| edit.recipe.red_eye.get_mut(index))
                {
                    eye.radius = scaled(eye.radius, steps, (MIN_SPOT, MAX_SPOT));
                    edit.note("Red Eye Size", "", Step::Burst);
                }
            }
            _ => {}
        }
    }

    /// The Delete key: removes whatever the current tool has selected, or with no tool in
    /// hand, the selected photos.
    pub fn delete_selected(&mut self) {
        let (spot, eye) = (self.local.spot, self.local.eye);
        if self.module == Module::Library {
            self.ask_to_remove_selection();
            return;
        }
        match self.tool {
            Tool::None => self.ask_to_remove_selection(),
            Tool::Masks => match (self.selected_mask(), self.current_component()) {
                (Some(mask), Some(component)) => self.delete_component(mask, component),
                _ => self.delete_mask(),
            },
            Tool::Heal => {
                if let Some(index) = spot {
                    self.delete_spot(index);
                }
            }
            Tool::RedEye => {
                if let Some(index) = eye {
                    self.delete_eye(index);
                }
            }
            _ => {}
        }
    }

    pub fn delete_spot(&mut self, index: usize) {
        if let Some(edit) = self.edit_mut()
            && index < edit.recipe.healing.len()
        {
            edit.recipe.healing.remove(index);
            edit.note("Delete Spot", "", Step::New);
            self.local.spot = None;
        }
    }

    pub fn delete_eye(&mut self, index: usize) {
        if let Some(edit) = self.edit_mut()
            && index < edit.recipe.red_eye.len()
        {
            edit.recipe.red_eye.remove(index);
            edit.note("Delete Red Eye", "", Step::New);
            self.local.eye = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brushed() -> Mask {
        let shape = MaskShape::Brush { dabs: Vec::new() };
        Mask {
            components: vec![MaskComponent {
                shape,
                subtract: false,
            }],
            ..Mask::default()
        }
    }

    #[test]
    fn inverting_a_gradient_swaps_its_ends() {
        let mut mask = Mask::default();
        let shape = MaskShape::Linear {
            start: [0.0; 2],
            end: [1.0; 2],
        };
        mask.components.push(MaskComponent {
            shape,
            subtract: false,
        });
        invert_mask(&mut mask);
        assert_eq!(
            mask.components[0].shape,
            MaskShape::Linear {
                start: [1.0; 2],
                end: [0.0; 2]
            }
        );
    }

    #[test]
    fn inverting_a_radial_flips_its_flag() {
        let mut mask = Mask::default();
        mask.components.push(MaskComponent {
            shape: MaskKind::Radial.shape([0.5; 2]).unwrap(),
            subtract: false,
        });
        invert_mask(&mut mask);
        assert!(matches!(
            mask.components[0].shape,
            MaskShape::Radial { inverted: true, .. }
        ));
    }

    #[test]
    fn inverting_a_brush_selects_everything_but_the_stroke_and_back() {
        let original = brushed();
        let mut mask = original.clone();
        invert_mask(&mut mask);
        assert_eq!(mask.components.len(), 2);
        assert!(mask.components[1].subtract);
        invert_mask(&mut mask);
        assert_eq!(mask, original);
    }

    #[test]
    fn inverting_keeps_a_subtraction_as_an_addition() {
        let mut mask = brushed();
        let shape = MaskKind::Radial.shape([0.5; 2]).unwrap();
        mask.components.push(MaskComponent {
            shape,
            subtract: true,
        });
        invert_mask(&mut mask);
        assert!(mask.components[1].subtract);
        assert!(!mask.components[2].subtract);
    }

    #[test]
    fn inverting_twice_gives_back_a_mask_of_several_shapes() {
        let mut mask = brushed();
        for (kind, subtract) in [(MaskKind::Radial, true), (MaskKind::Linear, false)] {
            let shape = kind.shape([0.5; 2]).unwrap();
            mask.components.push(MaskComponent { shape, subtract });
        }
        let original = mask.clone();
        invert_mask(&mut mask);
        assert_eq!(mask.components[0], whole_frame());
        assert_eq!(mask.components.len(), 4);
        assert!(!mask.components[2].subtract, "what was taken away is selected again");
        invert_mask(&mut mask);
        assert_eq!(mask, original);
    }

    #[test]
    fn inverting_a_lone_subtraction_goes_the_long_way() {
        let shape = MaskKind::Radial.shape([0.5; 2]).unwrap();
        let mut mask = Mask { components: vec![MaskComponent { shape, subtract: true }], ..Mask::default() };
        invert_mask(&mut mask);
        assert_eq!(mask.components.len(), 2);
        assert!(!mask.components[1].subtract);
    }

    #[test]
    fn components_are_named_for_what_they_do() {
        let frame = whole_frame();
        assert_eq!(component_name(&frame), "Everything");
        let radial = MaskComponent { shape: MaskKind::Radial.shape([0.5; 2]).unwrap(), subtract: false };
        assert_eq!(component_name(&radial), "Radial Gradient");
    }

    #[test]
    fn dabs_land_evenly_along_a_stroke() {
        let dabs = dabs_between([0.0, 0.5], [1.0, 0.5], [1.0, 1.0], 0.5);
        assert_eq!(dabs.len(), 10);
        assert!((dabs[0][0] - 0.1).abs() < 1e-5);
        assert!((dabs[9][0] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_short_move_lays_nothing_down_yet() {
        assert!(dabs_between([0.5; 2], [0.5001, 0.5], [1.0, 1.0], 0.1).is_empty());
    }

    #[test]
    fn dab_spacing_measures_the_long_edge_on_a_tall_stretch() {
        let across = dabs_between([0.0, 0.0], [0.0, 1.0], [1.0, 0.5], 0.5);
        assert_eq!(across.len(), 5, "half as far in long-edge units");
    }

    #[test]
    fn sizes_stay_in_range_however_far_they_are_pushed() {
        assert_eq!(scaled(0.1, 100, (MIN_BRUSH, MAX_BRUSH)), MAX_BRUSH);
        assert_eq!(scaled(0.1, -100, (MIN_BRUSH, MAX_BRUSH)), MIN_BRUSH);
    }
}
