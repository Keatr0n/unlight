//! AI Denoise in the app, driven like a user would, with the real model. Skipped where the
//! model or ONNX Runtime isn't installed.
#![cfg(feature = "ai")]

mod support;

use eframe::egui::Role;
use egui_kittest::kittest::Queryable;
use std::{env, path::Path};
use support::{Fixture, WINDOW, let_settle, open_app, settle};
use tempfile::TempDir;
use unlight_ai::{Manifest, MaskStore, ModelStatus, ModelStore, Task};
use unlight_app::{action::Action, denoise::Denoiser, state::Dialog};
use unlight_catalog::PhotoStatus;
use unlight_engine::{ExportOptions, export};
use unlight_raw::{MergeKind, merged};
use unlight_recipe::Recipe;

const WIDTH: u32 = 512;
const HEIGHT: u32 = 384;

fn installed() -> Option<(ModelStore, TempDir)> {
    env::var_os("ORT_DYLIB_PATH")?;
    let model = Manifest::bundled().ok()?.for_task(Task::Denoise)?.clone();
    let models = ModelStore::open_default().ok()?;
    if models.status(&model) != ModelStatus::Ready {
        eprintln!("skipping: {} isn't installed", model.name);
        return None;
    }
    Some((models, TempDir::new().ok()?))
}

/// A raw with a smooth gradient and a little noise, so what the network removes is only noise.
fn write_gradient_dng(path: &Path, orientation: u16) {
    let mut state = 12345u32;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 200) as i32 - 100
    };
    let sites: Vec<u16> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .map(|(x, y)| {
            let level = 400 + (2400 * (x + y)) / (WIDTH + HEIGHT);
            (level as i32 + noise()) as u16
        })
        .collect();
    let raw = support::raws::SyntheticRaw {
        orientation,
        sensor: Some((WIDTH, HEIGHT, sites)),
        ..support::raws::SyntheticRaw::default()
    };
    raw.write(path);
}

fn mean_colour(pixels: &[f32]) -> [f64; 3] {
    let mut sum = [0.0f64; 3];
    for pixel in pixels.as_chunks::<3>().0 {
        for (total, value) in sum.iter_mut().zip(pixel) {
            *total += f64::from(*value);
        }
    }
    sum.map(|total| total / (pixels.len() / 3) as f64)
}

#[test]
fn denoising_makes_a_catalogued_copy_that_renders_like_the_original_without_the_noise() {
    let Some((models, scratch)) = installed() else {
        return;
    };
    let fixture = Fixture::empty();
    let source = fixture.photos.join("noisy.dng");
    write_gradient_dng(&source, 6);
    let store = fixture.store();
    fixture.scan(&store);
    let masks = MaskStore::new(scratch.path());
    let mut app = open_app(fixture, store, WINDOW, 1.0, move |app| {
        app.state.denoise = Denoiser::with_stores(models, masks).unwrap();
    });
    settle(&mut app, |app| app.state.edit().is_some());
    {
        let edit = app.state_mut().state.edit_mut().unwrap();
        edit.recipe.basic.exposure = 0.3;
        edit.recipe.detail.noise_reduction.luminance = 40.0;
        edit.recipe.detail.noise_reduction.color = 25.0;
        edit.note("Edit", "", unlight_app::state::edit::Step::New);
    }
    let_settle(&mut app);

    app.state_mut().state.apply(Action::Denoise);
    app.step();
    assert_eq!(app.state().state.dialog, Some(Dialog::Denoise));
    settle(&mut app, |app| {
        matches!(
            app.state.denoise_form.as_ref().map(|form| &form.preview),
            Some(unlight_app::state::denoise::Preview::Ready(_))
        )
    });
    support::save(&mut app, "denoise-dialog");
    app.get_by_role_and_label(Role::Button, "Denoise").click();
    app.step();
    settle(&mut app, |app| {
        app.state.denoise_run.is_none() && !app.state.denoise.is_busy()
    });

    let denoised = source.with_file_name("noisy-Denoised.ulr");
    assert!(denoised.exists(), "the copy is written beside the original");
    settle(&mut app, |app| {
        app.state
            .focused()
            .is_some_and(|row| row.path.ends_with("noisy-Denoised.ulr"))
    });
    assert_eq!(
        app.state().state.focused().unwrap().status,
        PhotoStatus::Available
    );
    settle(&mut app, |app| {
        app.state
            .edit()
            .is_some_and(|edit| edit.recipe.basic.exposure == 0.3)
    });
    let inherited = app.state().state.edit().unwrap().recipe.clone();
    assert_eq!(
        inherited.detail.noise_reduction.luminance, 0.0,
        "the network did that work"
    );
    assert_eq!(inherited.detail.noise_reduction.color, 0.0);

    let original = unlight_raw::load(&source).unwrap();
    let copy = unlight_raw::load(&denoised).unwrap();
    assert_eq!(
        copy.metadata.merge.as_ref().map(|info| info.kind),
        Some(MergeKind::Denoised)
    );
    assert!(merged::is_merged(&denoised));
    assert_eq!((copy.width, copy.height), (original.width, original.height));
    assert_eq!(copy.metadata.orientation, original.metadata.orientation);
    assert_eq!(copy.metadata.iso, original.metadata.iso);
    assert_eq!(copy.metadata.make, original.metadata.make);
    assert_eq!(copy.color, original.color);

    let mut plain = inherited.clone();
    plain.detail.noise_reduction.luminance = 0.0;
    plain.detail.noise_reduction.color = 0.0;
    let render = |raw: &unlight_raw::RawImage, recipe: &Recipe| {
        export(raw, recipe, &ExportOptions::default()).unwrap()
    };
    let (before, after) = (render(&original, &plain), render(&copy, &inherited));
    assert_eq!((before.width, before.height), (after.width, after.height));
    let (mean_before, mean_after) = (mean_colour(&before.pixels), mean_colour(&after.pixels));
    for channel in 0..3 {
        let difference = (mean_before[channel] - mean_after[channel]).abs();
        assert!(
            difference < 0.01,
            "channel {channel}: {mean_before:?} against {mean_after:?}"
        );
    }

    // A denoised copy can't be denoised again.
    app.state_mut().state.dialog = None;
    app.state_mut().state.apply(Action::Denoise);
    app.step();
    assert_eq!(app.state().state.dialog, None);
    assert!(
        app.state()
            .state
            .status()
            .is_some_and(|status| status.text.contains("already denoised"))
    );
}
