//! Select Subject and Select Sky in the Masks panel, driven like a user would.
#![cfg(feature = "ai")]

mod support;

use egui_kittest::kittest::Queryable;
use std::{env, fs, time::Instant};
use support::{edit, editing_app, let_settle, recipe, save, settle};
use tempfile::TempDir;
use unlight_ai::{Manifest, MaskStore, ModelStatus, ModelStore, Task};
use unlight_app::{action::Action, ai_tools::AiTools, state::Tool};
use unlight_recipe::MaskShape;

type Harness = egui_kittest::Harness<'static, unlight_app::app::App>;

fn open_masks(harness: &mut Harness) {
    harness.state_mut().state.apply(Action::ToggleTool(Tool::Masks));
    harness.step();
    harness.step();
}

fn click(harness: &mut Harness, label: &str) {
    harness.get_by_label(label).click();
    harness.step();
    harness.step();
}

fn subject_prompt() -> String {
    Manifest::bundled().unwrap().for_task(Task::Subject).unwrap().consent_prompt()
}

#[test]
fn a_tool_without_its_model_asks_first_and_fetches_nothing_on_its_own() {
    let directory = TempDir::new().unwrap();
    let models = directory.path().join("models");
    let mut harness = editing_app();
    harness.state_mut().state.ai =
        AiTools::with_stores(ModelStore::new(&models), MaskStore::new(directory.path().join("masks"))).unwrap();
    open_masks(&mut harness);
    let prompt = subject_prompt();

    assert!(harness.query_by_label(&prompt).is_none(), "nothing is asked until the tool is used");
    click(&mut harness, "Select Subject");

    assert!(harness.query_by_label(&prompt).is_some(), "the size and licence are shown first");
    assert!(prompt.contains("MB model"));
    assert!(!harness.state().state.ai.is_busy(), "asking must not start a download");
    save(&mut harness, "ai-first-run");

    click(&mut harness, "Not now");

    assert!(harness.query_by_label(&prompt).is_none());
    assert!(!models.exists(), "declining must leave nothing behind");
}

#[test]
fn selecting_a_subject_adds_a_mask_from_the_real_model() {
    let model = Manifest::bundled().unwrap().for_task(Task::Subject).unwrap().clone();
    let (Ok(models), Some(_)) = (ModelStore::open_default(), env::var_os("ORT_DYLIB_PATH")) else {
        return;
    };
    if models.status(&model) != ModelStatus::Ready {
        eprintln!("skipping: {} isn't installed", model.name);
        return;
    }
    let directory = TempDir::new().unwrap();
    let masks = MaskStore::new(directory.path());
    let mut harness = editing_app();
    harness.state_mut().state.ai = AiTools::with_stores(models, masks.clone()).unwrap();
    open_masks(&mut harness);
    let_settle(&mut harness);

    let started = Instant::now();
    click(&mut harness, "Select Subject");
    settle(&mut harness, |app| !app.state.ai.is_busy());
    eprintln!("selected in {:?}", started.elapsed());

    let found = &recipe(&harness).masks;
    assert_eq!(found.len(), 1, "{:?}", harness.state().state.ai.message);
    assert_eq!(found[0].name, "Subject");
    let MaskShape::Raster { id, inverted } = &found[0].components[0].shape else {
        panic!("expected a raster, got {:?}", found[0].components[0].shape);
    };
    assert!(!inverted);
    assert!(masks.load(id).is_ok(), "the id must name a stored mask");
    assert!(fs::read_dir(directory.path()).unwrap().count() == 1);
}

#[test]
fn a_background_is_the_subject_selection_kept_the_other_way_round() {
    let mut harness = editing_app();
    let variant = harness.state().state.edit().map(|edit| edit.variant).expect("a photo");
    unlight_app::ai_tools::add_selection(&mut harness.state_mut().state, Task::Subject, variant, true, "b".repeat(64));
    harness.step();
    let mask = &recipe(&harness).masks[0];
    assert_eq!(mask.name, "Background");
    assert!(matches!(mask.components[0].shape, MaskShape::Raster { inverted: true, .. }));
    assert_eq!(edit(&harness).history().current_label(), "Add Mask  Background");
    assert_eq!(harness.state().state.current_mask_index(), Some(0));
}

/// Where the engine draws mask 0, from the red overlay the Masks panel uses.
struct Footprint {
    width: u32,
    height: u32,
    covered: Vec<bool>,
}

impl Footprint {
    /// The share covered and the middle of what is covered, inside columns `from..to` of the
    /// frame, with the middle as a fraction of that stretch.
    fn within(&self, from: f32, to: f32) -> (f32, [f32; 2]) {
        let (first, last) = (
            (from * self.width as f32) as u32,
            (to * self.width as f32) as u32,
        );
        let (mut count, mut sum) = (0usize, [0.0f64; 2]);
        for y in 0..self.height {
            for x in first..last {
                if self.covered[(y * self.width + x) as usize] {
                    count += 1;
                    sum[0] += f64::from(x - first) / f64::from(last - first);
                    sum[1] += f64::from(y) / f64::from(self.height);
                }
            }
        }
        let share = count as f32 / ((last - first) * self.height) as f32;
        (
            share,
            [
                (sum[0] / count.max(1) as f64) as f32,
                (sum[1] / count.max(1) as f64) as f32,
            ],
        )
    }
}

fn overlay_footprint(
    harness: &mut Harness,
    path: &std::path::Path,
    recipe: &unlight_recipe::Recipe,
) -> Footprint {
    use unlight_engine::ViewRequest;
    let live = harness
        .state_mut()
        .darkroom
        .live_mut(path)
        .expect("the photo is open");
    let [width, height] = live.session.output_size(recipe);
    let scale = 360.0 / width.max(height) as f32;
    let (width, height) = (
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    );
    let target = live.session.view_target(width, height);
    let mut read = |overlay| {
        let request = ViewRequest {
            mask_overlay: overlay,
            ..ViewRequest::default()
        };
        live.session
            .render(recipe, &request, &target, None)
            .expect("render");
        live.session.read_view(&target).expect("read")
    };
    let (plain, shaded) = (read(None), read(Some(0)));
    let covered = plain
        .as_chunks::<4>()
        .0
        .iter()
        .zip(shaded.as_chunks::<4>().0)
        .map(|(a, b)| {
            (0..3)
                .map(|channel| (i32::from(a[channel]) - i32::from(b[channel])).abs())
                .sum::<i32>()
                > 60
        })
        .collect();
    Footprint {
        width,
        height,
        covered,
    }
}

fn orientation_of(path: &std::path::Path) -> i32 {
    unlight_raw::read_metadata(path).map_or(0, |info| info.metadata.orientation)
}

/// The first sample photo, landscape or portrait as asked, that the camera held as it says.
fn sample_photo(portrait: bool) -> Option<std::path::PathBuf> {
    let directory = support::samples()?;
    let mut names: Vec<_> = fs::read_dir(directory)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    names.sort();
    names.into_iter().find(|path| {
        let turned = matches!(orientation_of(path), 5..=8);
        unlight_raw::load_preview(path).is_ok() && turned == portrait
    })
}

/// Copies a TIFF-based raw with the camera's orientation tag rewritten, as if it had been
/// shot upright or on its side. `None` if the file has no such tag to rewrite.
fn with_camera_orientation(
    source: &std::path::Path,
    into: &std::path::Path,
    orientation: u16,
) -> Option<std::path::PathBuf> {
    let mut bytes = fs::read(source).ok()?;
    let little = bytes.get(..2)? == b"II";
    let read16 = |bytes: &[u8], at: usize| {
        let pair = [*bytes.get(at)?, *bytes.get(at + 1)?];
        Some(if little { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) })
    };
    let ifd = {
        let quad = [*bytes.get(4)?, *bytes.get(5)?, *bytes.get(6)?, *bytes.get(7)?];
        (if little { u32::from_le_bytes(quad) } else { u32::from_be_bytes(quad) }) as usize
    };
    let entries = read16(&bytes, ifd)? as usize;
    let entry = (0..entries)
        .map(|index| ifd + 2 + index * 12)
        .find(|at| read16(&bytes, *at) == Some(0x0112))?;
    let value = if little { orientation.to_le_bytes() } else { orientation.to_be_bytes() };
    bytes[entry + 8..entry + 10].copy_from_slice(&value);
    let target = into.join(source.file_name()?);
    fs::write(&target, bytes).ok()?;
    Some(target)
}

/// A sample on its side: a real portrait one if there is one, else a landscape one with the
/// camera's orientation tag rewritten on a copy.
fn portrait_sample(into: &std::path::Path) -> Option<std::path::PathBuf> {
    if let Some(real) = sample_photo(true) {
        return Some(real);
    }
    let landscape = sample_photo(false)?;
    let turned = with_camera_orientation(&landscape, into, 6)?;
    (orientation_of(&turned) == 6).then_some(turned)
}

fn select_on_real_raw(portrait: bool) {
    let model = Manifest::bundled()
        .unwrap()
        .for_task(Task::Subject)
        .unwrap()
        .clone();
    let scratch = TempDir::new().unwrap();
    let path = if portrait { portrait_sample(scratch.path()) } else { sample_photo(false) };
    let (Ok(models), Some(_), Some(path)) = (
        ModelStore::open_default(),
        env::var_os("ORT_DYLIB_PATH"),
        path,
    ) else {
        eprintln!(
            "skipping: no model, runtime or {} sample",
            if portrait { "portrait" } else { "landscape" }
        );
        return;
    };
    if models.status(&model) != ModelStatus::Ready {
        return;
    }
    let masks = MaskStore::open_default().unwrap();
    let mut harness = support::app(std::slice::from_ref(&path), support::WINDOW, 1.0);
    settle(&mut harness, support::live);
    harness.state_mut().state.ai = AiTools::with_stores(models, masks).unwrap();
    open_masks(&mut harness);
    let_settle(&mut harness);

    let tag = if portrait { "portrait" } else { "landscape" };
    save(&mut harness, &format!("ai-subject-{tag}-before"));
    click(&mut harness, "Select Subject");
    settle(&mut harness, |app| !app.state.ai.is_busy());
    let_settle(&mut harness);
    click(&mut harness, "Show Overlay");
    save(&mut harness, &format!("ai-subject-{tag}-after"));
    click(&mut harness, "Show Overlay");
    let found = recipe(&harness).masks.clone();
    assert_eq!(found.len(), 1, "{:?}", harness.state().state.ai.message);

    let plain = recipe(&harness).clone();
    let whole = overlay_footprint(&mut harness, &path, &plain);
    let (coverage, middle) = whole.within(0.0, 1.0);
    eprintln!(
        "{}: coverage {coverage:.2}, middle {middle:?}, camera orientation {}",
        path.display(),
        orientation_of(&path)
    );
    assert!(
        (0.02..0.98).contains(&coverage),
        "the mask should cover some of the photo, not all or none: {coverage}"
    );

    // Through a crop to the right half, the mask must be what was in that half of the whole.
    let mut cropped = plain.clone();
    cropped.crop.left = 0.5;
    let right = overlay_footprint(&mut harness, &path, &cropped);
    let (expected_share, expected_middle) = whole.within(0.5, 1.0);
    let (share, found_middle) = right.within(0.0, 1.0);
    assert!(
        (share - expected_share).abs() < 0.08,
        "share {share}, expected {expected_share}"
    );
    if expected_share > 0.03 {
        assert!(
            (found_middle[0] - expected_middle[0]).abs() < 0.12,
            "{found_middle:?} against {expected_middle:?}"
        );
        assert!(
            (found_middle[1] - expected_middle[1]).abs() < 0.12,
            "{found_middle:?} against {expected_middle:?}"
        );
    }
}

#[test]
fn a_selection_on_a_real_landscape_raw_covers_part_of_the_picture_and_follows_a_crop() {
    select_on_real_raw(false);
}

#[test]
fn a_selection_on_a_real_portrait_raw_covers_part_of_the_picture_and_follows_a_crop() {
    select_on_real_raw(true);
}


/// Everything below uses one sample on its side.
struct Turned {
    harness: support::TestApp,
    path: std::path::PathBuf,
    _scratch: TempDir,
}

fn turned_app() -> Option<Turned> {
    let model = Manifest::bundled().ok()?.for_task(Task::Subject)?.clone();
    env::var_os("ORT_DYLIB_PATH")?;
    let models = ModelStore::open_default().ok()?;
    if models.status(&model) != ModelStatus::Ready {
        return None;
    }
    let scratch = TempDir::new().ok()?;
    let path = portrait_sample(scratch.path())?;
    let mut harness = support::app(std::slice::from_ref(&path), support::WINDOW, 1.0);
    settle(&mut harness, support::live);
    let masks = MaskStore::open_default().ok()?;
    harness.state_mut().state.ai = AiTools::with_stores(models, masks).ok()?;
    Some(Turned { harness, path, _scratch: scratch })
}

fn middle_of(app: &mut Turned) -> ([f32; 2], f32) {
    let current = recipe(&app.harness).clone();
    let footprint = overlay_footprint(&mut app.harness, &app.path, &current);
    let (share, middle) = footprint.within(0.0, 1.0);
    (middle, share)
}

fn assert_near(found: [f32; 2], wanted: [f32; 2], what: &str) {
    assert!(
        (found[0] - wanted[0]).abs() < 0.1 && (found[1] - wanted[1]).abs() < 0.1,
        "{what}: the mask is centred at {found:?}, expected {wanted:?}"
    );
}

#[test]
fn a_subject_on_a_photo_the_camera_turned_stays_on_the_subject_through_reload_copy_and_undo() {
    let Some(mut app) = turned_app() else {
        eprintln!("skipping: no model, runtime or sample");
        return;
    };
    open_masks(&mut app.harness);
    let_settle(&mut app.harness);
    click(&mut app.harness, "Select Subject");
    settle(&mut app.harness, |app| !app.state.ai.is_busy());
    assert_eq!(recipe(&app.harness).masks.len(), 1, "{:?}", app.harness.state().state.ai.message);
    let (middle, share) = middle_of(&mut app);
    eprintln!("turned photo: the mask covers {share:.2}, centred at {middle:?}");
    assert!((0.02..0.98).contains(&share), "coverage {share}");
    click(&mut app.harness, "Show Overlay");
    save(&mut app.harness, "ai-subject-turned-photo");
    click(&mut app.harness, "Show Overlay");

    // Undo takes the mask away and redo puts the same one back.
    app.harness.state_mut().state.apply(Action::Undo);
    let_settle(&mut app.harness);
    assert!(recipe(&app.harness).masks.is_empty(), "undo removes the selection");
    app.harness.state_mut().state.apply(Action::Redo);
    let_settle(&mut app.harness);
    assert_eq!(recipe(&app.harness).masks.len(), 1, "redo brings it back");
    assert_near(middle_of(&mut app).0, middle, "after redo");

    // A restart reads the mask back from the catalog.
    let support::TestApp { harness, fixture } = app.harness;
    drop(harness);
    let store = fixture.store();
    let mut reopened = support::open_app(fixture, store, support::WINDOW, 1.0, |_| {});
    settle(&mut reopened, support::live);
    let_settle(&mut reopened);
    app.harness = reopened;
    assert_eq!(recipe(&app.harness).masks.len(), 1, "the mask is in the catalog");
    assert_near(middle_of(&mut app).0, middle, "after reopening");

    // A virtual copy has the mask too, and shows it in the same place.
    app.harness.state_mut().state.apply(Action::VirtualCopy);
    settle(&mut app.harness, |app| app.state.focused().is_some_and(|row| row.copy_name.is_some()));
    settle(&mut app.harness, support::live);
    let_settle(&mut app.harness);
    assert_eq!(recipe(&app.harness).masks.len(), 1, "the copy has the mask");
    assert_near(middle_of(&mut app).0, middle, "in the virtual copy");
}

#[test]
fn an_exported_photo_has_the_selection_applied_where_it_is_on_screen() {
    let Some(mut app) = turned_app() else {
        eprintln!("skipping: no model, runtime or sample");
        return;
    };
    open_masks(&mut app.harness);
    let_settle(&mut app.harness);
    click(&mut app.harness, "Select Subject");
    settle(&mut app.harness, |app| !app.state.ai.is_busy());
    let mut brightened = recipe(&app.harness).clone();
    brightened.masks[0].adjustments.exposure = 2.0;
    let (sensor_middle, share) = middle_of(&mut app);
    // The footprint above is on the sensor, which this camera held on its side: the export is
    // turned a quarter clockwise, so what was at (x, y) is at (1 - y, x).
    assert_eq!(orientation_of(&app.path), 6);
    let middle = [1.0 - sensor_middle[1], sensor_middle[0]];

    let raw = unlight_raw::load(&app.path).unwrap();
    let options = unlight_engine::ExportOptions {
        mask_rasters: unlight_app::mask_rasters(),
        ..unlight_engine::ExportOptions::default()
    };
    let render = |recipe: &unlight_recipe::Recipe| unlight_engine::export(&raw, recipe, &options).unwrap();
    let mut plain = brightened.clone();
    plain.masks[0].enabled = false;
    // The app's export turns the rendered pixels by the camera's turn and the user's together.
    let turned = |recipe: &unlight_recipe::Recipe| {
        let rendered = render(recipe);
        let turn = unlight_recipe::Orientation::from_libraw(raw.metadata.orientation).then(recipe.orientation);
        let (pixels, width, height) = turn.apply(rendered.pixels, rendered.width, rendered.height);
        (pixels, width as usize, height as usize)
    };
    let ((with, width, height), (without, ..)) = (turned(&brightened), turned(&plain));

    let (mut count, mut sum) = (0usize, [0.0f64; 2]);
    for y in 0..height {
        for x in 0..width {
            let at = (y * width + x) * 3;
            let lifted = with[at + 1] > without[at + 1] * 1.5 + 0.02;
            if lifted {
                count += 1;
                sum[0] += x as f64 / width as f64;
                sum[1] += y as f64 / height as f64;
            }
        }
    }
    let lifted_share = count as f32 / (width * height) as f32;
    let centre = [(sum[0] / count.max(1) as f64) as f32, (sum[1] / count.max(1) as f64) as f32];
    eprintln!(
        "mask covers {share:.2} on the sensor; the export lifts {lifted_share:.2} of the picture, centred at {centre:?}, expected {middle:?}"
    );
    assert!((lifted_share - share).abs() < 0.08, "lifted {lifted_share}, the mask covers {share}");
    assert!(
        (centre[0] - middle[0]).abs() < 0.1 && (centre[1] - middle[1]).abs() < 0.1,
        "the export lifts around {centre:?} but the subject is at {middle:?}"
    );
}

#[test]
fn selecting_the_sky_on_a_real_photo_either_masks_it_or_says_why_not() {
    let model = Manifest::bundled().unwrap().for_task(Task::Sky).unwrap().clone();
    let (Ok(models), Some(_), Some(path)) =
        (ModelStore::open_default(), env::var_os("ORT_DYLIB_PATH"), sample_photo(false))
    else {
        return;
    };
    if models.status(&model) != ModelStatus::Ready {
        return;
    }
    let masks = MaskStore::open_default().unwrap();
    let mut harness = support::app(std::slice::from_ref(&path), support::WINDOW, 1.0);
    settle(&mut harness, support::live);
    harness.state_mut().state.ai = AiTools::with_stores(models, masks).unwrap();
    open_masks(&mut harness);
    let_settle(&mut harness);
    save(&mut harness, "ai-sky-before");

    click(&mut harness, "Select Sky");
    settle(&mut harness, |app| !app.state.ai.is_busy());
    let_settle(&mut harness);
    click(&mut harness, "Show Overlay");
    save(&mut harness, "ai-sky-after");

    let state = &harness.state().state;
    let added = recipe(&harness).masks.len();
    eprintln!("sky: {added} mask(s), message {:?}", state.ai.message);
    assert!(added == 1 || state.ai.message.is_some(), "neither a mask nor a reason");
}
