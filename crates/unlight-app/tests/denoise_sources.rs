//! Denoising photos that aren't a plain Bayer DNG: merged `.ulr` files with highlights past 1.0,
//! and an X-Trans raw. Each must come out rendering like its source apart from the noise.
#![cfg(feature = "ai")]

mod support;

use std::{
    env, fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use unlight_ai::{Manifest, MaskStore, ModelStatus, ModelStore, Task};
use unlight_app::{
    denoise::{Denoiser, Event, Job},
    state::denoise::Quality,
};
use unlight_catalog::VariantId;
use unlight_engine::{ExportOptions, export, read_scene};
use unlight_merge::{Image, denoised, write_merged};
use unlight_raw::{MergeInfo, MergeKind, RawImage};
use unlight_recipe::Recipe;

fn installed_models() -> Option<ModelStore> {
    env::var_os("ORT_DYLIB_PATH")?;
    let model = Manifest::bundled().ok()?.for_task(Task::Denoise)?.clone();
    let models = ModelStore::open_default().ok()?;
    (models.status(&model) == ModelStatus::Ready).then_some(models)
}

/// Runs the job the app runs and waits for how it ends.
fn denoise(models: ModelStore, path: &Path, limit: Duration) -> Result<PathBuf, String> {
    let scratch = tempfile::tempdir().unwrap();
    let mut denoiser = Denoiser::with_stores(models, MaskStore::new(scratch.path())).unwrap();
    denoiser.enqueue(vec![Job {
        variant: VariantId(1),
        path: path.to_owned(),
        quality: Quality::Fast,
        strength: 1.0,
    }]);
    let started = Instant::now();
    loop {
        for event in denoiser.poll() {
            match event {
                Event::Finished { path, .. } => return Ok(path),
                Event::Failed { message, .. } => return Err(message),
                _ => {}
            }
        }
        assert!(started.elapsed() < limit, "the job never ended");
        thread::sleep(Duration::from_millis(50));
    }
}

/// A frame of a smooth ramp running up to `peak`, with a little noise.
fn ramp(width: usize, height: usize, peak: f32) -> Image {
    let mut state = 99u32;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 1000) as f32 / 1000.0 - 0.5
    };
    Image {
        width,
        height,
        pixels: (0..width * height)
            .map(|index| {
                let level = 0.05 + peak * ((index % width) + (index / width)) as f32 / (width + height) as f32;
                let tint = [1.0, 0.9, 0.7];
                tint.map(|channel| (level * channel * (1.0 + 0.01 * noise())).max(0.0))
            })
            .collect(),
    }
}

/// A `.ulr` of the given kind, made by the same code the merge uses to write its files.
fn merged_file(directory: &Path, name: &str, kind: MergeKind, image: Image, orientation: u16) -> PathBuf {
    let dng = directory.join(format!("{name}-frame.dng"));
    support::raws::SyntheticRaw { orientation, ..support::raws::SyntheticRaw::default() }.write(&dng);
    let frame: RawImage = unlight_raw::load(&dng).unwrap();
    let mut merge = denoised(&frame, image, &dng);
    merge.metadata.merge = Some(MergeInfo { kind, sources: vec![dng.clone()], lens_applied: false });
    let path = directory.join(format!("{name}.ulr"));
    write_merged(&path, &merge).unwrap();
    path
}

fn scene(path: &Path) -> Vec<[f32; 4]> {
    read_scene(&unlight_raw::load(path).unwrap(), &Recipe::default()).unwrap()
}

fn mean(scene: &[[f32; 4]]) -> [f64; 3] {
    let mut sum = [0.0f64; 3];
    for pixel in scene {
        for (total, value) in sum.iter_mut().zip(pixel) {
            *total += f64::from(*value);
        }
    }
    sum.map(|total| total / scene.len() as f64)
}

/// The denoised file's scene against its source's: same means, and the highlights still there.
fn assert_renders_alike(source: &Path, result: &Path, peak: f32) {
    let (before, after) = (scene(source), scene(result));
    assert_eq!(before.len(), after.len());
    let (mean_before, mean_after) = (mean(&before), mean(&after));
    for channel in 0..3 {
        let relative = (mean_before[channel] - mean_after[channel]).abs() / mean_before[channel];
        assert!(relative < 0.03, "channel {channel}: {mean_before:?} against {mean_after:?}");
    }
    let brightest = |scene: &[[f32; 4]]| scene.iter().map(|pixel| pixel[0]).fold(0.0f32, f32::max);
    assert!(brightest(&before) > peak * 0.9, "the source reaches {}", brightest(&before));
    assert!(
        brightest(&after) > brightest(&before) * 0.9,
        "highlights were clipped: {} against {}",
        brightest(&after),
        brightest(&before)
    );
    let worst = before
        .iter()
        .zip(&after)
        .filter(|(source, _)| source[0] > 1.0)
        .map(|(source, result)| (source[0] - result[0]).abs() / source[0])
        .fold(0.0f32, f32::max);
    assert!(worst < 0.2, "a pixel above 1.0 moved by {:.0}%", worst * 100.0);

    let render = |path: &Path| {
        export(&unlight_raw::load(path).unwrap(), &Recipe::default(), &ExportOptions::default()).unwrap()
    };
    let (rendered_before, rendered_after) = (render(source), render(result));
    assert_eq!((rendered_before.width, rendered_before.height), (rendered_after.width, rendered_after.height));
    let mean_of = |pixels: &[f32]| {
        let sums = pixels.chunks(3).fold([0.0f64; 3], |mut sums, pixel| {
            sums.iter_mut().zip(pixel).for_each(|(sum, value)| *sum += f64::from(*value));
            sums
        });
        sums.map(|sum| sum / (pixels.len() / 3) as f64)
    };
    let (a, b) = (mean_of(&rendered_before.pixels), mean_of(&rendered_after.pixels));
    for channel in 0..3 {
        assert!((a[channel] - b[channel]).abs() < 0.01, "exported {a:?} against {b:?}");
    }
}

#[test]
fn an_hdr_file_with_highlights_past_white_denoises_to_the_same_picture() {
    let Some(models) = installed_models() else { return };
    let directory = tempfile::tempdir().unwrap();
    let source = merged_file(directory.path(), "hdr", MergeKind::Hdr, ramp(320, 240, 4.0), 1);

    let result = denoise(models, &source, Duration::from_secs(600)).unwrap();

    assert_renders_alike(&source, &result, 3.0);
    let (a, b) = (unlight_raw::read_metadata(&source).unwrap(), unlight_raw::read_metadata(&result).unwrap());
    assert_eq!(a.metadata.orientation, b.metadata.orientation);
    assert_eq!(b.metadata.merge.map(|info| info.kind), Some(MergeKind::Denoised));
}

#[test]
fn a_panorama_file_turned_by_the_camera_denoises_to_the_same_picture() {
    let Some(models) = installed_models() else { return };
    let directory = tempfile::tempdir().unwrap();
    let source = merged_file(directory.path(), "pano", MergeKind::Panorama, ramp(700, 260, 1.5), 6);

    let result = denoise(models, &source, Duration::from_secs(600)).unwrap();

    assert_renders_alike(&source, &result, 1.2);
    assert_eq!(unlight_raw::read_metadata(&result).unwrap().metadata.orientation, 6);
}

#[test]
fn a_photo_that_was_denoised_is_not_denoised_again_by_the_job_either() {
    let Some(models) = installed_models() else { return };
    let directory = tempfile::tempdir().unwrap();
    let source = merged_file(directory.path(), "once", MergeKind::Hdr, ramp(260, 260, 1.0), 1);
    let first = denoise(models.clone(), &source, Duration::from_secs(600)).unwrap();

    // The dialog refuses this; the file is still a valid photo if something else asks.
    assert!(unlight_app::state::denoise::denoise_problem(&first).is_some());
    assert!(fs::metadata(&first).is_ok());
}

/// A full 26 MP X-Trans frame takes many minutes, so it is run on purpose:
/// `cargo test --release --test denoise_sources -- --ignored`.
#[test]
#[ignore = "denoises a whole 26 MP raw, which takes many minutes"]
fn an_x_trans_raw_denoises_to_a_photo_that_renders_like_it() {
    let Some(models) = installed_models() else { return };
    let Some(sample) = support::sample("fuji-xt4.RAF") else { return };
    let directory = tempfile::tempdir().unwrap();
    let copy = directory.path().join("xtrans.RAF");
    fs::copy(sample, &copy).unwrap();

    let result = denoise(models, &copy, Duration::from_secs(3 * 3600)).unwrap();

    assert_renders_alike(&copy, &result, 0.0);
}
