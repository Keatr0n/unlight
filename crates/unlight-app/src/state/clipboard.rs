//! Copy and paste of develop settings, with Lightroom's per-group selection.

use serde_json::{Map, Value};
use unlight_catalog::PartialRecipe;
use super::{crop::CropRect, view::Orientation};
use unlight_recipe::{Mask, MaskShape, Recipe, Upright};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingGroup {
    Treatment,
    Profile,
    WhiteBalance,
    BasicTone,
    Presence,
    ToneCurve,
    ColorMixer,
    BlackAndWhiteMix,
    ColorGrading,
    Sharpening,
    NoiseReduction,
    LensCorrections,
    Transform,
    Effects,
    Calibration,
    Crop,
    Masks,
    Healing,
    RedEye,
}

impl SettingGroup {
    pub const ALL: [Self; 19] = [
        Self::Treatment,
        Self::Profile,
        Self::WhiteBalance,
        Self::BasicTone,
        Self::Presence,
        Self::ToneCurve,
        Self::ColorMixer,
        Self::BlackAndWhiteMix,
        Self::ColorGrading,
        Self::Sharpening,
        Self::NoiseReduction,
        Self::LensCorrections,
        Self::Transform,
        Self::Effects,
        Self::Calibration,
        Self::Crop,
        Self::Masks,
        Self::Healing,
        Self::RedEye,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Treatment => "Treatment",
            Self::Profile => "Profile",
            Self::WhiteBalance => "White Balance",
            Self::BasicTone => "Basic Tone",
            Self::Presence => "Presence",
            Self::ToneCurve => "Tone Curve",
            Self::ColorMixer => "Color Mixer",
            Self::BlackAndWhiteMix => "B&W Mix",
            Self::ColorGrading => "Color Grading",
            Self::Sharpening => "Sharpening",
            Self::NoiseReduction => "Noise Reduction",
            Self::LensCorrections => "Lens Corrections",
            Self::Transform => "Transform",
            Self::Effects => "Effects",
            Self::Calibration => "Calibration",
            Self::Crop => "Crop",
            Self::Masks => "Masks",
            Self::Healing => "Healing",
            Self::RedEye => "Red Eye",
        }
    }

    /// Where this group's settings live in a recipe's JSON, as (section, keys). No keys means
    /// the whole section.
    fn json_paths(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Treatment => ("black_and_white", &["enabled"]),
            Self::Profile => ("camera_profile", &[]),
            Self::WhiteBalance => ("white_balance", &[]),
            Self::BasicTone => (
                "basic",
                &[
                    "exposure",
                    "contrast",
                    "highlights",
                    "shadows",
                    "whites",
                    "blacks",
                ],
            ),
            Self::Presence => (
                "basic",
                &["texture", "clarity", "dehaze", "vibrance", "saturation"],
            ),
            Self::ToneCurve => ("tone_curve", &[]),
            Self::ColorMixer => ("color_mixer", &[]),
            Self::BlackAndWhiteMix => ("black_and_white", &["mix"]),
            Self::ColorGrading => ("color_grading", &[]),
            Self::Sharpening => ("detail", &["sharpening"]),
            Self::NoiseReduction => ("detail", &["noise_reduction"]),
            Self::LensCorrections => ("lens", &[]),
            Self::Transform => ("transform", &[]),
            Self::Effects => ("effects", &[]),
            Self::Calibration => ("calibration", &[]),
            Self::Crop => ("crop", &[]),
            Self::Masks => ("masks", &[]),
            Self::Healing => ("healing", &[]),
            Self::RedEye => ("red_eye", &[]),
        }
    }

    /// Geometry and retouching belong to one photo, so they start unticked.
    fn selected_by_default(self) -> bool {
        !matches!(
            self,
            Self::Crop | Self::Transform | Self::Masks | Self::Healing | Self::RedEye
        )
    }

    /// Copies this group, turning what is tied to the sensor's axes so it looks the same on
    /// screen. `from_view` and `to_view` are how each photo is shown, camera and user turns
    /// together.
    fn copy(self, from: &Recipe, to: &mut Recipe, [from_view, to_view]: [Orientation; 2]) {
        match self {
            Self::Transform => to.transform = carry_transform(&from.transform, from_view, to_view),
            Self::Crop => to.crop = carry_crop(&from.crop, from_view, to_view),
            _ => self.copy_plain(from, to),
        }
    }

    fn copy_plain(self, from: &Recipe, to: &mut Recipe) {
        match self {
            Self::Treatment => to.black_and_white.enabled = from.black_and_white.enabled,
            Self::Profile => to.camera_profile = from.camera_profile.clone(),
            Self::WhiteBalance => to.white_balance = from.white_balance,
            Self::BasicTone => {
                let (source, target) = (&from.basic, &mut to.basic);
                target.exposure = source.exposure;
                target.contrast = source.contrast;
                target.highlights = source.highlights;
                target.shadows = source.shadows;
                target.whites = source.whites;
                target.blacks = source.blacks;
            }
            Self::Presence => {
                let (source, target) = (&from.basic, &mut to.basic);
                target.texture = source.texture;
                target.clarity = source.clarity;
                target.dehaze = source.dehaze;
                target.vibrance = source.vibrance;
                target.saturation = source.saturation;
            }
            Self::ToneCurve => to.tone_curve = from.tone_curve.clone(),
            Self::ColorMixer => to.color_mixer = from.color_mixer,
            Self::BlackAndWhiteMix => to.black_and_white.mix = from.black_and_white.mix,
            Self::ColorGrading => to.color_grading = from.color_grading,
            Self::Sharpening => to.detail.sharpening = from.detail.sharpening,
            Self::NoiseReduction => to.detail.noise_reduction = from.detail.noise_reduction,
            Self::LensCorrections => to.lens = from.lens,
            Self::Transform | Self::Crop => {}
            Self::Effects => to.effects = from.effects,
            Self::Calibration => to.calibration = from.calibration,
            Self::Masks => {
                let own: Vec<Mask> = to
                    .masks
                    .iter()
                    .filter(|mask| is_photo_specific(mask))
                    .cloned()
                    .collect();
                to.masks = portable_masks(&from.masks);
                to.masks.extend(own);
            }
            Self::Healing => to.healing = from.healing.clone(),
            Self::RedEye => to.red_eye = from.red_eye.clone(),
        }
    }
}

fn carry_transform(from: &unlight_recipe::Transform, from_view: Orientation, to_view: Orientation) -> unlight_recipe::Transform {
    if from_view == to_view {
        return from.clone();
    }
    let mut carried = from.as_displayed(from_view).from_displayed(to_view);
    let follows_vertical = matches!(carried.upright, Upright::Vertical | Upright::Auto);
    carried.upright_sideways = follows_vertical && to_view.swaps_axes();
    let place = |point: [f32; 2]| to_view.to_sensor(from_view.to_display(point));
    for guide in &mut carried.guides {
        guide.start = place(guide.start);
        guide.end = place(guide.end);
    }
    carried
}

fn carry_crop(from: &unlight_recipe::Crop, from_view: Orientation, to_view: Orientation) -> unlight_recipe::Crop {
    if from_view == to_view {
        return *from;
    }
    let shown = CropRect::from_crop(from, from_view);
    let mut carried = *from;
    shown.apply_to(&mut carried, to_view);
    let seen_angle = if from_view.mirrors() { -from.angle } else { from.angle };
    carried.angle = if to_view.mirrors() { -seen_angle } else { seen_angle };
    carried
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingSelection([bool; SettingGroup::ALL.len()]);

impl Default for SettingSelection {
    fn default() -> Self {
        Self(SettingGroup::ALL.map(SettingGroup::selected_by_default))
    }
}

impl SettingSelection {
    fn index(group: SettingGroup) -> usize {
        group as usize
    }

    pub fn contains(&self, group: SettingGroup) -> bool {
        self.0[Self::index(group)]
    }

    pub fn set(&mut self, group: SettingGroup, selected: bool) {
        self.0[Self::index(group)] = selected;
    }

    pub fn set_all(&mut self, selected: bool) {
        self.0 = [selected; SettingGroup::ALL.len()];
    }

    pub fn count(&self) -> usize {
        self.0.iter().filter(|selected| **selected).count()
    }
}

fn merge(target: &mut Map<String, Value>, section: &str, value: Value) {
    match (target.get_mut(section), value) {
        (Some(Value::Object(existing)), Value::Object(new)) => existing.extend(new),
        (_, value) => {
            target.insert(section.to_owned(), value);
        }
    }
}

/// An AI selection is a picture of one photo's subject or sky. On another photo it would
/// select the wrong thing, so a mask that uses one stays with its photo.
fn is_photo_specific(mask: &Mask) -> bool {
    mask.components
        .iter()
        .any(|component| matches!(component.shape, MaskShape::Raster { .. }))
}

/// The masks that mean the same thing on any photo.
pub fn portable_masks(masks: &[Mask]) -> Vec<Mask> {
    masks
        .iter()
        .filter(|mask| !is_photo_specific(mask))
        .cloned()
        .collect()
}

/// How many masks stay behind when these are copied to another photo.
pub fn photo_specific_count(masks: &[Mask]) -> usize {
    masks.iter().filter(|mask| is_photo_specific(mask)).count()
}

/// The same, for a recipe-shaped JSON object: masks that use a raster are dropped.
fn drop_photo_specific(settings: &mut Map<String, Value>) {
    let Some(Value::Array(masks)) = settings.get_mut("masks") else {
        return;
    };
    masks.retain(|mask| {
        let components = mask.get("components").and_then(Value::as_array);
        !components.is_some_and(|components| {
            components.iter().any(|component| {
                component.pointer("/shape/kind").and_then(Value::as_str) == Some("raster")
            })
        })
    });
}

/// A preset without the masks that belong to the photo it was made on.
pub fn portable_preset(preset: &PartialRecipe) -> PartialRecipe {
    let mut settings = as_object(serde_json::to_value(preset));
    drop_photo_specific(&mut settings);
    PartialRecipe::from_settings(settings)
}

/// Keeps only the selected groups of a recipe-shaped JSON object.
fn select_settings(settings: &Map<String, Value>, selection: &SettingSelection) -> Map<String, Value> {
    let mut kept = Map::new();
    for group in SettingGroup::ALL
        .into_iter()
        .filter(|group| selection.contains(*group))
    {
        let (section, keys) = group.json_paths();
        let Some(value) = settings.get(section) else {
            continue;
        };
        let picked = match (keys, value) {
            ([], _) => Some(value.clone()),
            (keys, Value::Object(object)) => {
                let fields = keys
                    .iter()
                    .filter_map(|key| object.get(*key).map(|field| ((*key).to_owned(), field.clone())));
                let fields: Map<String, Value> = fields.collect();
                (!fields.is_empty()).then_some(Value::Object(fields))
            }
            _ => None,
        };
        if let Some(picked) = picked {
            merge(&mut kept, section, picked);
        }
    }
    kept
}

fn as_object(value: Result<Value, serde_json::Error>) -> Map<String, Value> {
    match value {
        Ok(Value::Object(object)) => object,
        _ => Map::new(),
    }
}

/// The selected groups of a recipe, for saving as a preset.
pub fn partial_recipe(recipe: &Recipe, selection: &SettingSelection) -> PartialRecipe {
    let settings = as_object(serde_json::to_value(recipe));
    let mut kept = select_settings(&settings, selection);
    drop_photo_specific(&mut kept);
    PartialRecipe::from_settings(kept)
}

/// A preset cut down to the selected groups, for applying part of one.
pub fn narrow_preset(preset: &PartialRecipe, selection: &SettingSelection) -> PartialRecipe {
    let settings = as_object(serde_json::to_value(preset));
    let mut kept = select_settings(&settings, selection);
    drop_photo_specific(&mut kept);
    PartialRecipe::from_settings(kept)
}

#[derive(Clone, Debug, PartialEq)]
pub struct CopiedSettings {
    recipe: Recipe,
    selection: SettingSelection,
    /// How the photo it came from was shown.
    shown: Orientation,
}

impl CopiedSettings {
    pub fn new(recipe: Recipe, selection: SettingSelection) -> Self {
        Self { shown: recipe.orientation, recipe, selection }
    }

    /// How many of the copied masks can't go to another photo.
    pub fn masks_left_behind(&self) -> usize {
        if self.selection.contains(SettingGroup::Masks) {
            photo_specific_count(&self.recipe.masks)
        } else {
            0
        }
    }

    /// Records how the source photo is shown, camera orientation included.
    pub fn shown_as(mut self, shown: Orientation) -> Self {
        self.shown = shown;
        self
    }

    /// Pastes onto a photo shown the same way as the source.
    pub fn paste_onto(&self, target: &mut Recipe) {
        self.paste_onto_shown_as(target, self.shown);
    }

    /// Pastes onto a photo shown as `target_shown`, so geometry lands the same on screen.
    pub fn paste_onto_shown_as(&self, target: &mut Recipe, target_shown: Orientation) {
        for group in SettingGroup::ALL {
            if self.selection.contains(group) {
                group.copy(&self.recipe, target, [self.shown, target_shown]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unlight_recipe::{Crop, WhiteBalance};

    fn edited() -> Recipe {
        let mut recipe = Recipe::default();
        recipe.basic.exposure = 1.0;
        recipe.basic.vibrance = 30.0;
        recipe.white_balance = WhiteBalance::Custom {
            temperature: 5000.0,
            tint: 4.0,
        };
        recipe.crop = Crop {
            left: 0.1,
            ..Crop::default()
        };
        recipe.detail.sharpening.amount = 80.0;
        recipe
    }

    fn ai_mask() -> Mask {
        Mask {
            name: "Subject".into(),
            components: vec![unlight_recipe::MaskComponent {
                shape: MaskShape::Raster {
                    id: "a".repeat(64),
                    inverted: false,
                },
                subtract: false,
            }],
            ..Mask::default()
        }
    }

    fn brush_mask() -> Mask {
        Mask {
            name: "Brush".into(),
            ..Mask::default()
        }
    }

    #[test]
    fn an_ai_mask_is_not_pasted_onto_another_photo_but_the_others_are() {
        let source = Recipe {
            masks: vec![brush_mask(), ai_mask()],
            ..Recipe::default()
        };
        let mut selection = SettingSelection::default();
        selection.set(SettingGroup::Masks, true);
        let copied = CopiedSettings::new(source, selection);
        let mut target = Recipe::default();
        copied.paste_onto(&mut target);
        assert_eq!(target.masks, vec![brush_mask()]);
        assert_eq!(copied.masks_left_behind(), 1);
    }

    #[test]
    fn pasting_masks_keeps_the_targets_own_ai_mask() {
        let source = Recipe {
            masks: vec![brush_mask()],
            ..Recipe::default()
        };
        let mut selection = SettingSelection::default();
        selection.set(SettingGroup::Masks, true);
        let mut target = Recipe {
            masks: vec![ai_mask()],
            ..Recipe::default()
        };
        CopiedSettings::new(source, selection).paste_onto(&mut target);
        assert_eq!(target.masks, vec![brush_mask(), ai_mask()]);
    }

    #[test]
    fn presets_never_carry_an_ai_mask() {
        let recipe = Recipe {
            masks: vec![brush_mask(), ai_mask()],
            ..Recipe::default()
        };
        let mut selection = SettingSelection::default();
        selection.set(SettingGroup::Masks, true);
        let preset = partial_recipe(&recipe, &selection);
        let applied = portable_preset(&preset)
            .apply_to(&Recipe::default())
            .unwrap();
        assert_eq!(applied.masks, vec![brush_mask()]);
        assert_eq!(
            narrow_preset(&preset, &selection)
                .apply_to(&Recipe::default())
                .unwrap()
                .masks,
            vec![brush_mask()]
        );
    }

    #[test]
    fn transform_and_crop_land_the_same_on_screen_when_the_target_is_turned_differently() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::Transform, true);
        selection.set(SettingGroup::Crop, true);
        let mut portrait = Recipe::default();
        portrait.transform.horizontal = 40.0;
        portrait.transform.upright = Upright::Vertical;
        portrait.transform.upright_sideways = true;
        portrait.crop = Crop { left: 0.0, top: 0.2, right: 0.5, bottom: 0.6, angle: 2.0 };
        let copied = CopiedSettings::new(portrait.clone(), selection).shown_as(Orientation::RotateCw);

        let mut upright_target = Recipe::default();
        copied.paste_onto_shown_as(&mut upright_target, Orientation::Normal);
        assert_eq!(upright_target.transform.vertical, 40.0);
        assert_eq!(upright_target.transform.horizontal, 0.0);
        assert!(!upright_target.transform.upright_sideways);
        let (a, b) = (
            CropRect::from_crop(&portrait.crop, Orientation::RotateCw),
            CropRect::from_crop(&upright_target.crop, Orientation::Normal),
        );
        assert_eq!((a.left, a.top, a.right, a.bottom), (b.left, b.top, b.right, b.bottom));
        assert_eq!(upright_target.crop.angle, 2.0);

        let mut same = Recipe::default();
        copied.paste_onto_shown_as(&mut same, Orientation::RotateCw);
        assert_eq!(same.transform, portrait.transform);
        assert_eq!(same.crop, portrait.crop);
    }

    #[test]
    fn default_selection_leaves_crop_behind() {
        let mut target = Recipe::default();
        CopiedSettings::new(edited(), SettingSelection::default()).paste_onto(&mut target);
        assert_eq!(target.basic.exposure, 1.0);
        assert_eq!(target.crop, Crop::default());
    }

    #[test]
    fn only_selected_groups_are_pasted() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::Presence, true);
        let mut target = Recipe::default();
        CopiedSettings::new(edited(), selection).paste_onto(&mut target);
        assert_eq!(target.basic.vibrance, 30.0);
        assert_eq!(target.basic.exposure, 0.0);
        assert_eq!(target.white_balance, WhiteBalance::AsShot);
        assert_eq!(target.detail, Default::default());
    }

    #[test]
    fn selecting_everything_copies_the_whole_recipe() {
        let mut selection = SettingSelection::default();
        selection.set_all(true);
        let mut target = Recipe::default();
        CopiedSettings::new(edited(), selection).paste_onto(&mut target);
        assert_eq!(target, edited());
    }

    #[test]
    fn the_profile_is_its_own_group() {
        let source = Recipe { camera_profile: Some("Vivid".to_owned()), ..Recipe::default() };
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        let mut target = Recipe::default();
        CopiedSettings::new(source.clone(), selection).paste_onto(&mut target);
        assert_eq!(target.camera_profile, None);
        selection.set(SettingGroup::Profile, true);
        CopiedSettings::new(source.clone(), selection).paste_onto(&mut target);
        assert_eq!(target.camera_profile.as_deref(), Some("Vivid"));
        let applied = partial_recipe(&source, &selection).apply_to(&Recipe::default()).unwrap();
        assert_eq!(applied.camera_profile.as_deref(), Some("Vivid"));
    }

    #[test]
    fn a_partial_recipe_names_only_its_groups() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::BasicTone, true);
        let partial = partial_recipe(&edited(), &selection);
        let mut target = Recipe::default();
        target.basic.vibrance = 11.0;
        target.detail.sharpening.amount = 5.0;
        let applied = partial.apply_to(&target).unwrap();
        assert_eq!(applied.basic.exposure, 1.0);
        assert_eq!(applied.basic.vibrance, 11.0);
        assert_eq!(applied.detail.sharpening.amount, 5.0);
    }

    #[test]
    fn a_selected_group_at_its_default_still_overrides() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::BasicTone, true);
        let partial = partial_recipe(&Recipe::default(), &selection);
        let mut target = Recipe::default();
        target.basic.exposure = 2.0;
        assert_eq!(partial.apply_to(&target).unwrap().basic.exposure, 0.0);
    }

    #[test]
    fn groups_sharing_a_section_combine() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::BasicTone, true);
        selection.set(SettingGroup::Presence, true);
        let partial = partial_recipe(&edited(), &selection);
        let applied = partial.apply_to(&Recipe::default()).unwrap();
        assert_eq!((applied.basic.exposure, applied.basic.vibrance), (1.0, 30.0));
    }

    #[test]
    fn a_preset_can_be_applied_in_part() {
        let mut everything = SettingSelection::default();
        everything.set_all(true);
        let preset = partial_recipe(&edited(), &everything);
        let mut only_presence = SettingSelection::default();
        only_presence.set_all(false);
        only_presence.set(SettingGroup::Presence, true);
        let applied = narrow_preset(&preset, &only_presence)
            .apply_to(&Recipe::default())
            .unwrap();
        assert_eq!(applied.basic.vibrance, 30.0);
        assert_eq!(applied.basic.exposure, 0.0);
    }

    #[test]
    fn pasting_keeps_unselected_values_of_the_target() {
        let mut selection = SettingSelection::default();
        selection.set_all(false);
        selection.set(SettingGroup::WhiteBalance, true);
        let mut target = Recipe::default();
        target.basic.contrast = 12.0;
        CopiedSettings::new(edited(), selection).paste_onto(&mut target);
        assert_eq!(target.basic.contrast, 12.0);
    }
}
