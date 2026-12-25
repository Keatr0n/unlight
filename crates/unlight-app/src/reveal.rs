//! What the photo shows while Alt is held on a control: where the control acts, rather than
//! the photo itself. A control publishes a `Reveal` each frame it is held, and the viewport
//! takes it, so nothing is stored and releasing Alt or the mouse ends it the same frame.

use crate::ui::widgets::slider::{Reveals, Spec};
use eframe::egui::{Context, Id};
use unlight_recipe::Recipe;

/// How a view of the photo is made from the renders a reveal asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealKind {
    /// The difference between the photo with the control neutral and pushed.
    Area,
    /// Like `Area`, scaled for controls whose changes are small.
    Fine,
    /// A black frame with the channels clipped to white lit.
    Highlights,
    /// A white frame with the channels clipped to black marked.
    Shadows,
    Luminance,
    /// Sharpening's effect around edges, mid grey where it does nothing.
    Halo,
    /// The engine's own sharpening mask.
    SharpenMask,
}

impl RevealKind {
    fn describe(self) -> &'static str {
        match self {
            Self::Area | Self::Fine => "effect area",
            Self::Highlights | Self::Shadows => "clipping",
            Self::Luminance => "luminance",
            Self::Halo => "edge halos",
            Self::SharpenMask => "sharpening mask",
        }
    }

    pub fn from_spec(reveals: Reveals) -> Option<Self> {
        match reveals {
            Reveals::Nothing => None,
            Reveals::Area => Some(Self::Area),
            Reveals::Fine => Some(Self::Fine),
            Reveals::Highlights => Some(Self::Highlights),
            Reveals::Shadows => Some(Self::Shadows),
            Reveals::Luminance => Some(Self::Luminance),
            Reveals::Halo => Some(Self::Halo),
            Reveals::SharpenMask => Some(Self::SharpenMask),
        }
    }

    /// Whether the view needs the photo with the control neutral and pushed.
    pub fn compares(self) -> bool {
        matches!(self, Self::Area | Self::Fine | Self::Halo)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reveal {
    pub kind: RevealKind,
    /// The control's name, for the tag on the photo.
    pub name: &'static str,
    /// The photo as it is now, with the control's own edit included.
    pub current: Recipe,
    /// With the control neutral, or for `Halo` with sharpening off. Only compared views need it.
    pub neutral: Recipe,
    /// With the control pushed to the end it leans towards.
    pub pushed: Recipe,
}

impl Reveal {
    /// What to call the view. `scale` is device pixels per photo pixel: the engine leaves
    /// sharpening out when the photo is shown much smaller than it is, so its views would show
    /// nothing, and the tag says to zoom in.
    pub fn tag(&self, scale: f32) -> String {
        let base = format!("{}: {}", self.name, self.kind.describe());
        let sharpening =
            matches!(self.kind, RevealKind::Luminance | RevealKind::Halo | RevealKind::SharpenMask);
        if sharpening && self.current.detail.sharpening.radius * scale < MIN_SHARPEN_SCALE {
            format!("{base}  (zoom in to 1:1 to see sharpening)")
        } else {
            base
        }
    }

    /// The recipes a slider needs: `base` is what the photo shows, and `field` finds the slider's
    /// value in a recipe. The sliders for sharpening choose what to show by their `Spec`.
    pub fn for_slider(
        spec: &Spec,
        base: &Recipe,
        default: f32,
        field: impl Fn(&mut Recipe) -> &mut f32,
    ) -> Option<Self> {
        let kind = RevealKind::from_spec(spec.reveals)?;
        let mut current = base.clone();
        let value = *field(&mut current);
        let with = |target: f32| {
            let mut recipe = base.clone();
            *field(&mut recipe) = target;
            recipe
        };
        let mut reveal = Self {
            kind,
            name: spec.name,
            neutral: with(default),
            pushed: with(spec.pushed(value, default)),
            current,
        };
        match kind {
            RevealKind::Halo => {
                reveal.neutral = reveal.current.clone();
                reveal.neutral.detail.sharpening.amount = 0.0;
            }
            RevealKind::SharpenMask => {
                let sharpening = &mut reveal.current.detail.sharpening;
                sharpening.amount = sharpening.amount.max(1.0);
            }
            _ => {}
        }
        Some(reveal)
    }
}

/// Where the engine starts to leave sharpening out: radius times scale below this.
const MIN_SHARPEN_SCALE: f32 = 0.2;

fn slot() -> Id {
    Id::unique("reveal request")
}

/// Asks the viewport to show this instead of the photo for the frame.
pub fn publish(ctx: &Context, reveal: Reveal) {
    ctx.data_mut(|data| data.insert_temp(slot(), Some(reveal)));
}

/// What a control asked for this frame, if anything. Taking it is what makes a reveal last
/// exactly as long as the control keeps asking.
pub fn take(ctx: &Context) -> Option<Reveal> {
    ctx.data_mut(|data| data.get_temp_mut_or_default::<Option<Reveal>>(slot()).take())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRAST: Spec = Spec::bipolar("Contrast", 100.0);

    #[test]
    fn sharpening_views_say_to_zoom_in_when_the_photo_is_small() {
        let mut reveal = Reveal::for_slider(&CONTRAST, &Recipe::default(), 0.0, |recipe| &mut recipe.basic.contrast)
            .expect("contrast reveals");
        reveal.kind = RevealKind::SharpenMask;
        assert!(reveal.tag(0.15).contains("zoom in"));
        assert!(!reveal.tag(1.0).contains("zoom in"));
        reveal.kind = RevealKind::Area;
        assert!(!reveal.tag(0.15).contains("zoom in"));
    }

    #[test]
    fn a_slider_is_shown_neutral_against_pushed_to_the_end_it_leans_towards() {
        let mut base = Recipe::default();
        base.basic.contrast = -20.0;
        let reveal = Reveal::for_slider(&CONTRAST, &base, 0.0, |recipe| &mut recipe.basic.contrast)
            .expect("contrast reveals");
        assert_eq!(reveal.neutral.basic.contrast, 0.0);
        assert_eq!(reveal.pushed.basic.contrast, -100.0);
        assert_eq!(reveal.current.basic.contrast, -20.0);
    }

    #[test]
    fn a_slider_at_rest_is_pushed_to_its_maximum() {
        let base = Recipe::default();
        let reveal = Reveal::for_slider(&CONTRAST, &base, 0.0, |recipe| &mut recipe.basic.contrast)
            .expect("contrast reveals");
        assert_eq!(reveal.pushed.basic.contrast, 100.0);
    }

    #[test]
    fn a_control_without_a_view_publishes_nothing() {
        let hidden = CONTRAST.reveals(Reveals::Nothing);
        let base = Recipe::default();
        assert!(Reveal::for_slider(&hidden, &base, 0.0, |recipe| &mut recipe.basic.contrast).is_none());
    }

    #[test]
    fn halo_compares_against_the_photo_without_sharpening() {
        let mut base = Recipe::default();
        base.detail.sharpening.amount = 60.0;
        let halo = Spec::range("Radius", 0.5, 3.0).reveals(Reveals::Halo);
        let reveal = Reveal::for_slider(&halo, &base, 1.0, |recipe| &mut recipe.detail.sharpening.radius)
            .expect("radius reveals");
        assert_eq!(reveal.neutral.detail.sharpening.amount, 0.0);
        assert_eq!(reveal.current.detail.sharpening.amount, 60.0);
    }

    #[test]
    fn the_sharpening_mask_is_shown_even_with_the_amount_at_zero() {
        let mask = Spec::amount("Masking", 100.0).reveals(Reveals::SharpenMask);
        let reveal = Reveal::for_slider(&mask, &Recipe::default(), 0.0, |recipe| {
            &mut recipe.detail.sharpening.masking
        })
        .expect("masking reveals");
        assert!(reveal.current.detail.sharpening.amount > 0.0);
    }

    #[test]
    fn pushing_never_lands_on_the_default() {
        let at_maximum = Spec::amount("High", 100.0);
        assert_eq!(at_maximum.pushed(100.0, 100.0), 0.0);
        assert_eq!(at_maximum.pushed(0.0, 0.0), 100.0);
    }
}
