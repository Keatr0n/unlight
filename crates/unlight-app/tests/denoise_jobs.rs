//! What a denoise job does to the rest of the app once it has been started: where it leaves the
//! user, what it brings along into the catalog, and how it ends when it can't run.
#![cfg(feature = "ai")]

mod support;

use std::{env, fs, os::unix::fs::PermissionsExt, path::Path};
use egui_kittest::kittest::Queryable;
use support::{Fixture, TestApp, WINDOW, let_settle, open_app, row, save, settle};
use tempfile::TempDir;
use unlight_ai::{Manifest, MaskStore, ModelStatus, ModelStore, Task};
use unlight_app::{
    denoise::{Denoiser, Job},
    state::{
        Dialog, Effect,
        denoise::{DenoiseForm, DenoiseRun, DenoiseSource, Quality},
    },
};
use unlight_catalog::{Flag, Label, VariantId};

fn installed_models() -> Option<ModelStore> {
    env::var_os("ORT_DYLIB_PATH")?;
    let model = Manifest::bundled().ok()?.for_task(Task::Denoise)?.clone();
    let models = ModelStore::open_default().ok()?;
    (models.status(&model) == ModelStatus::Ready).then_some(models)
}

/// A mosaic with a smooth gradient and a little noise.
fn write_noisy(path: &Path, width: u32, height: u32) {
    let mut state = 12345u32;
    let mut noise = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 200) as i32 - 100
    };
    let sites: Vec<u16> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| ((400 + (2400 * (x + y)) / (width + height)) as i32 + noise()) as u16)
        .collect();
    let raw = support::raws::SyntheticRaw {
        sensor: Some((width, height, sites)),
        ..support::raws::SyntheticRaw::default()
    };
    raw.write(path);
}

/// Two scanned photos, `noisy.dng` first, in an app using `models`.
fn app_with(models: ModelStore, scratch: &TempDir) -> (TestApp, VariantId, VariantId) {
    let fixture = Fixture::empty();
    write_noisy(&fixture.photos.join("noisy.dng"), 512, 384);
    fixture.add_photo(1, "other.dng");
    let store = fixture.store();
    fixture.scan(&store);
    let masks = MaskStore::new(scratch.path());
    let mut app = open_app(fixture, store, WINDOW, 1.0, move |app| {
        app.state.denoise = Denoiser::with_stores(models, masks).unwrap();
    });
    settle(&mut app, |app| app.state.edit().is_some());
    let find = |app: &TestApp, name: &str| {
        (0..2).map(|index| row(app, index)).find(|row| row.path.ends_with(name)).unwrap().variant
    };
    let (noisy, other) = (find(&app, "noisy.dng"), find(&app, "other.dng"));
    (app, noisy, other)
}

/// Does what the dialog's Denoise button does.
fn start(app: &mut TestApp, variants: &[VariantId]) {
    let sources = variants
        .iter()
        .map(|variant| {
            let row = (0..2).map(|index| row(app, index)).find(|row| row.variant == *variant).unwrap();
            DenoiseSource { variant: row.variant, path: row.path.clone(), size: [row.width, row.height] }
        })
        .collect::<Vec<_>>();
    let state = &mut app.state_mut().state;
    state.denoise_run = Some(DenoiseRun { total: sources.len(), ..DenoiseRun::default() });
    state.denoise_form = Some(DenoiseForm::new(sources));
    state.effects.push(Effect::StartDenoise);
}

fn finished(app: &mut TestApp) {
    settle(app, |app| {
        !app.state.denoise.is_busy() && app.state.denoise_run.as_ref().is_none_or(|run| !run.is_running())
    });
    let_settle(app);
}

#[test]
fn a_finished_job_adds_only_its_file_and_leaves_the_user_where_they_were() {
    let Some(models) = installed_models() else { return };
    let scratch = TempDir::new().unwrap();
    let (mut app, noisy, other) = app_with(models, &scratch);
    let late = app.fixture.add_photo(9, "late.dng");
    start(&mut app, &[noisy]);
    let index = (0..2).find(|index| row(&app, *index).variant == other).unwrap();
    app.state_mut().state.library.select(index);
    let_settle(&mut app);
    app.state_mut().state.dialog = Some(Dialog::Denoise);
    for _ in 0..4 {
        app.step();
    }
    save(&mut app, "denoise-running");
    app.state_mut().state.dialog = None;

    finished(&mut app);

    let result = app.fixture.photos.join("noisy-Denoised.ulr");
    assert!(result.exists());
    let store = app.state().store.clone();
    let catalog = &store.catalog;
    assert!(catalog.master_at(&result).unwrap().is_some(), "the new file is in the catalog");
    assert_eq!(catalog.master_at(&late).unwrap(), None, "a rescan would have imported this");
    let state = &app.state().state;
    assert_eq!(state.library.selection(), vec![other], "the selection is the user's");
    assert_eq!(state.focused().map(|row| row.variant), Some(other), "so is the photo being edited");

    // The message offers to go there.
    let made = catalog.master_at(&result).unwrap().unwrap();
    let status = app.state().state.status().cloned().expect("the user is told");
    assert_eq!(status.action, Some(unlight_app::state::StatusAction::Show(made)));
    app.state_mut().state.run_status_action();
    settle(&mut app, |app| app.state.focused().is_some_and(|row| row.variant == made));
}

#[test]
fn someone_waiting_in_the_dialog_for_a_single_photo_is_taken_to_its_result() {
    let Some(models) = installed_models() else { return };
    let scratch = TempDir::new().unwrap();
    let (mut app, noisy, _) = app_with(models, &scratch);
    let index = (0..2).find(|index| row(&app, *index).variant == noisy).unwrap();
    app.state_mut().state.library.select(index);
    settle(&mut app, |app| app.state.focused().is_some_and(|row| row.variant == noisy));
    start(&mut app, &[noisy]);
    app.state_mut().state.dialog = Some(Dialog::Denoise);

    finished(&mut app);

    let result = app.fixture.photos.join("noisy-Denoised.ulr");
    let made = app.state().store.catalog.master_at(&result).unwrap().unwrap();
    settle(&mut app, |app| app.state.focused().is_some_and(|row| row.variant == made));
    assert_eq!(app.state().state.dialog, None);
}

#[test]
fn the_new_photo_takes_its_rating_keywords_and_collections_and_the_recipe_current_at_the_end() {
    let Some(models) = installed_models() else { return };
    let scratch = TempDir::new().unwrap();
    let (mut app, noisy, _) = app_with(models, &scratch);
    let store = app.state().store.clone();
    let catalog = &store.catalog;
    let keyword = catalog.create_keyword(None, "night").unwrap();
    let collection = catalog.create_collection("Keepers").unwrap();
    catalog.set_rating(&[noisy], 4).unwrap();
    catalog.set_flag(&[noisy], Flag::Pick).unwrap();
    catalog.set_label(&[noisy], Label::Green).unwrap();
    catalog.add_keyword(&[noisy], keyword).unwrap();
    catalog.add_to_collection(collection, &[noisy]).unwrap();
    start(&mut app, &[noisy]);
    let index = (0..2).find(|index| row(&app, *index).variant == noisy).unwrap();
    app.state_mut().state.library.select(index);
    settle(&mut app, |app| app.state.edit().is_some() && app.state.focused().is_some_and(|row| row.variant == noisy));
    {
        let edit = app.state_mut().state.edit_mut().unwrap();
        edit.recipe.basic.exposure = 0.7;
        edit.recipe.detail.noise_reduction.luminance = 30.0;
        edit.note("Edit", "", unlight_app::state::edit::Step::New);
    }
    let_settle(&mut app);

    finished(&mut app);

    let result = app.fixture.photos.join("noisy-Denoised.ulr");
    let made = catalog.master_at(&result).unwrap().expect("in the catalog");
    let variant = catalog.variant(made).unwrap();
    assert_eq!((variant.rating, variant.flag, variant.label), (4, Flag::Pick, Label::Green));
    assert_eq!(variant.recipe.basic.exposure, 0.7, "the recipe as it is when the job ends");
    assert_eq!(variant.recipe.detail.noise_reduction.luminance, 0.0);
    assert_eq!(catalog.keywords_of(made).unwrap().len(), 1);
}

#[test]
fn a_batch_that_fails_keeps_its_reasons_after_the_run_ends() {
    let scratch = TempDir::new().unwrap();
    let empty = TempDir::new().unwrap();
    let (mut app, noisy, other) = app_with(ModelStore::new(empty.path()), &scratch);

    start(&mut app, &[noisy, other]);
    finished(&mut app);
    for _ in 0..3 {
        app.step();
    }
    save(&mut app, "denoise-summary");

    let run = app.state().state.denoise_run.clone().expect("the summary is kept for the user");
    assert_eq!(run.failures.len(), 2, "{:?}", run.failures);
    assert!(run.failures.iter().all(|failure| failure.contains("isn't downloaded") || failure.contains("download")));
    assert_eq!(app.state().state.dialog, Some(Dialog::Denoise), "and shown");
}

#[test]
fn a_read_only_folder_is_reported_up_front_and_nothing_is_left_behind() {
    let scratch = TempDir::new().unwrap();
    let empty = TempDir::new().unwrap();
    let (mut app, noisy, _) = app_with(ModelStore::new(empty.path()), &scratch);
    let folder = app.fixture.photos.clone();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

    start(&mut app, &[noisy]);
    finished(&mut app);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();

    let run = app.state().state.denoise_run.clone().expect("the summary is kept for the user");
    let reason = run.failures.join(" ");
    assert!(reason.contains("can't write") && reason.contains("photos"), "{reason}");
    let names: Vec<_> = fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names.len(), 2, "only the two photos: {names:?}");
}

#[test]
fn closing_the_app_mid_run_stops_promptly_and_leaves_no_partial_file() {
    let Some(models) = installed_models() else { return };
    let folder = tempfile::tempdir().unwrap();
    let photo = folder.path().join("big.dng");
    write_noisy(&photo, 1024, 768);
    let scratch = TempDir::new().unwrap();
    let mut denoiser = Denoiser::with_stores(models, MaskStore::new(scratch.path())).unwrap();
    denoiser.enqueue(vec![Job { variant: VariantId(1), path: photo, quality: Quality::Fast, strength: 1.0 }]);
    let started = std::time::Instant::now();
    while denoiser.progress().is_none_or(|(_, done)| done == 0.0) {
        denoiser.poll();
        assert!(started.elapsed() < support::LOAD_TIMEOUT, "the job never got going");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let closing = std::time::Instant::now();
    drop(denoiser);

    assert!(closing.elapsed() < std::time::Duration::from_secs(5), "closing took {:?}", closing.elapsed());
    let names: Vec<_> = fs::read_dir(folder.path()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names.len(), 1, "nothing but the photo: {names:?}");
}

#[test]
fn the_dialog_without_its_model_asks_first_and_declining_fetches_nothing() {
    let scratch = TempDir::new().unwrap();
    let models = TempDir::new().unwrap();
    let models_dir = models.path().join("models");
    let (mut app, _, _) = app_with(ModelStore::new(&models_dir), &scratch);
    let prompt = Manifest::bundled().unwrap().for_task(Task::Denoise).unwrap().consent_prompt();

    app.state_mut().state.apply(unlight_app::action::Action::Denoise);
    for _ in 0..4 {
        app.step();
    }

    assert_eq!(app.state().state.dialog, Some(Dialog::Denoise));
    assert!(app.query_by_label(&prompt).is_some(), "the size and licence are shown first");
    assert!(!app.state().state.denoise.is_busy(), "asking starts no download");
    save(&mut app, "denoise-dialog-missing-model");

    app.get_by_label("Cancel").click();
    app.step();
    app.step();

    assert_eq!(app.state().state.dialog, None);
    assert!(!models_dir.exists(), "declining leaves nothing behind");
}
