//! The AI Denoise dialog's state. The work itself happens on workers; this is what the dialog
//! shows and what its buttons ask for.

use std::path::PathBuf;
use unlight_catalog::VariantId;
use unlight_raw::{MergeKind, merged};
use unlight_recipe::Recipe;

/// Which model to run: the small one is several times quicker, the large one keeps a little
/// more fine detail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    #[default]
    Fast,
    Best,
}

/// What the preview of one region found.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewImages {
    pub width: u32,
    pub height: u32,
    /// RGBA8, plainly toned, of the region as it is and as it will be.
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    /// How long the network took for one tile of the photo on this machine.
    pub seconds_per_tile: f32,
    /// Counts the previews, so the dialog knows when to make its textures again.
    pub serial: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Preview {
    #[default]
    None,
    Working,
    Ready(PreviewImages),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DenoiseSource {
    pub variant: VariantId,
    pub path: PathBuf,
    /// Pixels before orientation, which is what the tiles are cut from.
    pub size: [u32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct DenoiseForm {
    pub sources: Vec<DenoiseSource>,
    /// From 0 to 100, like the slider.
    pub strength: f32,
    pub quality: Quality,
    pub preview: Preview,
}

impl DenoiseForm {
    pub fn new(sources: Vec<DenoiseSource>) -> Self {
        Self {
            sources,
            strength: 100.0,
            quality: Quality::Fast,
            preview: Preview::None,
        }
    }
}

/// What the queue is doing, for the dialog and the top bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DenoiseRun {
    pub total: usize,
    /// Photos finished, however they ended.
    pub done: usize,
    pub current: String,
    /// How far through the current photo, from 0 to 1.
    pub fraction: f32,
    pub failures: Vec<String>,
    pub cancelled: bool,
    /// Every photo has ended and this is what is left to tell the user about it.
    pub finished: bool,
}

impl DenoiseRun {
    pub fn is_running(&self) -> bool {
        self.done < self.total && !self.cancelled
    }

    /// The note in the top bar while photos are being denoised.
    pub fn summary(&self) -> String {
        let finished =
            (self.done as f32 + self.fraction.clamp(0.0, 1.0)) / self.total.max(1) as f32;
        if self.total > 1 {
            format!(
                "Denoising {} of {}: {:.0}%",
                (self.done + 1).min(self.total),
                self.total,
                finished * 100.0
            )
        } else {
            format!("Denoising: {:.0}%", finished * 100.0)
        }
    }
}

/// What a new photo's recipe starts as: the source's, with noise reduction taken out, since
/// the network has done that work and doing it again would only soften the picture.
pub fn inherited_recipe(source: &Recipe) -> Recipe {
    let mut recipe = source.clone();
    let reduction = &mut recipe.detail.noise_reduction;
    reduction.luminance = 0.0;
    reduction.color = 0.0;
    recipe
}

/// Why this photo can't be denoised, if it can't. A file that came from denoising has had it
/// done, and denoising it again would only soften it.
pub fn denoise_problem(path: &std::path::Path) -> Option<&'static str> {
    if !merged::is_merged(path) {
        return None;
    }
    match unlight_raw::read_metadata(path).ok()?.metadata.merge {
        Some(info) if info.kind == MergeKind::Denoised => Some("already denoised"),
        _ => None,
    }
}

/// How many minutes denoising takes at `seconds_per_tile`, which is for the network alone.
/// Reading the photo and writing the result add a little, so it never rounds down to nothing.
pub fn describe_duration(seconds: f32) -> String {
    let seconds = seconds.max(1.0);
    if seconds < 90.0 {
        return format!("about {} seconds", ((seconds / 5.0).round() * 5.0).max(5.0));
    }
    format!("about {} minutes", (seconds / 60.0).round().max(2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_given_in_a_unit_that_suits_them() {
        assert_eq!(describe_duration(0.2), "about 5 seconds");
        assert_eq!(describe_duration(42.0), "about 40 seconds");
        assert_eq!(describe_duration(100.0), "about 2 minutes");
        assert_eq!(describe_duration(330.0), "about 6 minutes");
    }

    #[test]
    fn a_batch_reports_which_photo_it_is_on() {
        let run = DenoiseRun {
            total: 5,
            done: 2,
            fraction: 0.5,
            ..DenoiseRun::default()
        };
        assert_eq!(run.summary(), "Denoising 3 of 5: 50%");
        let single = DenoiseRun {
            total: 1,
            fraction: 0.25,
            ..DenoiseRun::default()
        };
        assert_eq!(single.summary(), "Denoising: 25%");
    }

    #[test]
    fn a_new_photo_starts_from_the_recipe_with_the_noise_reduction_taken_out() {
        let mut source = Recipe::default();
        source.basic.exposure = 0.4;
        source.detail.noise_reduction.luminance = 40.0;
        source.detail.noise_reduction.color = 25.0;
        let inherited = inherited_recipe(&source);
        assert_eq!(inherited.basic.exposure, 0.4);
        assert_eq!(inherited.detail.noise_reduction.luminance, 0.0);
        assert_eq!(inherited.detail.noise_reduction.color, 0.0);
    }

    #[test]
    fn a_run_is_over_once_cancelled_or_complete() {
        let mut run = DenoiseRun {
            total: 2,
            ..DenoiseRun::default()
        };
        assert!(run.is_running());
        run.cancelled = true;
        assert!(!run.is_running());
        assert!(
            !DenoiseRun {
                total: 2,
                done: 2,
                ..DenoiseRun::default()
            }
            .is_running()
        );
    }
}
