//! Edits show up in the library: the grid, loupe and filmstrip draw each variant's current
//! edit instead of the camera's preview, including edits still waiting to be written.

mod support;

use eframe::egui::Rect;
use egui_kittest::kittest::Queryable;
use std::time::{Duration, Instant};
use support::{TestApp, WINDOW, let_settle, library_app, open_app, row, save, settle};
use unlight_app::{
    action::Action,
    state::{Module, library::title},
};
use unlight_app::pictures::Standing;
use unlight_catalog::{Fingerprint, LibraryRow, PhotoStatus, PreviewSize};
use unlight_recipe::Orientation;

fn grid(app: &mut TestApp) {
    app.state_mut().state.panels.filmstrip = false;
    app.state_mut().state.apply(Action::ShowGrid);
    app.step();
    app.step();
}

/// Mean brightness of the middle of a photo's card, as drawn.
fn card_luma(app: &mut TestApp, index: usize) -> f32 {
    let name = title(&row(app, index));
    for _ in 0..6 {
        app.step();
    }
    let card = app.get_by_label(&name).rect();
    let picture = Rect::from_center_size(card.center() - eframe::egui::vec2(0.0, 12.0), eframe::egui::vec2(30.0, 20.0));
    let frame = app.render().expect("rendering the frame");
    let (mut sum, mut count) = (0.0, 0.0);
    for y in picture.top() as u32..picture.bottom() as u32 {
        for x in picture.left() as u32..picture.right() as u32 {
            let [r, g, b, _] = frame.get_pixel(x, y).0;
            sum += (f32::from(r) + f32::from(g) + f32::from(b)) / 3.0;
            count += 1.0;
        }
    }
    sum / count
}

fn wait_until(app: &mut TestApp, what: &str, done: impl Fn(&TestApp) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(90), "timed out waiting for {what}");
        app.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn is_current(app: &TestApp, index: usize) -> bool {
    let row = row(app, index);
    let Some(picture) = app.state().darkroom.picture(&row, PreviewSize::Grid) else {
        return false;
    };
    row.recipe_hash.is_some() && !picture.updating
}

fn size_of(app: &TestApp, index: usize) -> [usize; 2] {
    let row = row(app, index);
    app.state().darkroom.picture(&row, PreviewSize::Grid).expect("a picture").texture.size()
}

fn brighten(app: &mut TestApp, amount: f32) {
    let state = &mut app.state_mut().state;
    let edit = state.edit_mut().expect("an open photo");
    edit.recipe.basic.exposure = amount;
    edit.note("Exposure", format!("{amount}"), unlight_app::state::edit::Step::New);
}

#[test]
fn an_edit_made_in_develop_is_in_the_grid_before_the_catalog_has_heard_of_it() {
    let mut app = library_app(3);
    grid(&mut app);
    let (before, neighbour_before) = (card_luma(&mut app, 0), card_luma(&mut app, 1));
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    for _ in 0..3 {
        app.step();
    }
    app.state_mut().state.apply(Action::ShowGrid);
    wait_until(&mut app, "the picture of the edit", |app| is_current(app, 0));
    let after = card_luma(&mut app, 0);
    save(&mut app, "pictures-brightened");
    assert!(after > before + 15.0, "the thumbnail brightened: {before} to {after}");
    let neighbour = card_luma(&mut app, 1);
    assert!((neighbour - neighbour_before).abs() < 2.0, "the others are untouched");
}

#[test]
fn undoing_an_edit_goes_back_to_the_original_picture() {
    let mut app = library_app(2);
    grid(&mut app);
    let before = card_luma(&mut app, 0);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    let_settle(&mut app);
    app.state_mut().state.apply(Action::Undo);
    for _ in 0..4 {
        app.step();
    }
    app.state_mut().state.apply(Action::ShowGrid);
    app.step();
    app.step();
    assert_eq!(row(&app, 0).recipe_hash, None);
    assert!((card_luma(&mut app, 0) - before).abs() < 1.0);
}

#[test]
fn cropping_changes_the_shape_of_the_picture() {
    let mut app = library_app(2);
    grid(&mut app);
    let whole = row(&app, 0);
    let sensor_ratio = whole.width as f32 / whole.height as f32;
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    let state = &mut app.state_mut().state;
    let edit = state.edit_mut().expect("an open photo");
    edit.recipe.crop.left = 0.5;
    edit.note("Crop", "", unlight_app::state::edit::Step::New);
    for _ in 0..3 {
        app.step();
    }
    app.state_mut().state.apply(Action::ShowGrid);
    wait_until(&mut app, "the cropped picture", |app| is_current(app, 0));
    let [width, height] = size_of(&app, 0);
    let ratio = width as f32 / height as f32;
    assert!((ratio - sensor_ratio / 2.0).abs() < 0.05, "{width}x{height} from a {sensor_ratio} sensor cropped to half its width");
    assert!(row(&app, 0).cropped);
}

#[test]
fn a_virtual_copy_has_its_own_picture() {
    let mut app = library_app(1);
    app.state_mut().state.apply(Action::VirtualCopy);
    settle(&mut app, |app| {
        app.state.library.count() == Some(2) && app.state.focused().is_some_and(|row| row.copy_name.is_some())
            && app.state.edit().is_some() && support::live(app)
    });
    brighten(&mut app, 1.5);
    for _ in 0..3 {
        app.step();
    }
    grid(&mut app);
    wait_until(&mut app, "the copy's picture", |app| {
        (0..2).any(|index| row(app, index).copy_name.is_some() && is_current(app, index))
    });
    let copy = (0..2).find(|index| row(&app, *index).copy_name.is_some()).expect("the copy");
    let master = 1 - copy;
    assert!(card_luma(&mut app, copy) > card_luma(&mut app, master) + 15.0);
}

#[test]
fn pasting_onto_a_selection_updates_every_photo_in_the_background() {
    let mut app = library_app(4);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    let_settle(&mut app);
    app.state_mut().state.apply(Action::CopySettings);
    app.step();
    app.state_mut().state.apply(Action::Confirm);
    grid(&mut app);
    let before: Vec<f32> = (1..4).map(|index| card_luma(&mut app, index)).collect();
    let all: Vec<_> = (0..4).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(all);
    app.state_mut().state.apply(Action::PasteSettings);
    wait_until(&mut app, "every pasted photo to have its picture", |app| {
        (1..4).all(|index| is_current(app, index))
    });
    for (offset, before) in before.into_iter().enumerate() {
        let after = card_luma(&mut app, offset + 1);
        assert!(after > before + 15.0, "photo {} went from {before} to {after}", offset + 1);
    }
}

#[test]
fn renders_survive_a_restart() {
    let mut app = library_app(3);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    let_settle(&mut app);
    app.state_mut().state.apply(Action::CopySettings);
    app.step();
    app.state_mut().state.apply(Action::Confirm);
    grid(&mut app);
    let all: Vec<_> = (0..3).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(all);
    app.state_mut().state.apply(Action::PasteSettings);
    wait_until(&mut app, "the background renders", |app| (0..3).all(|index| is_current(app, index)));
    let_settle(&mut app);
    std::thread::sleep(Duration::from_millis(300));
    let hash = row(&app, 2).recipe_hash.expect("an edited row");
    let fingerprint = row(&app, 2).fingerprint;

    let TestApp { harness, fixture } = app;
    drop(harness);
    let store = fixture.store();
    assert!(store.previews.get_render(fingerprint, hash, PreviewSize::Grid).is_some());
    let mut reopened = open_app(fixture, store, WINDOW, 1.0, |app| {
        app.state.panels.filmstrip = false;
        app.state.apply(Action::ShowGrid);
    });
    wait_until(&mut reopened, "the rows", |app| app.state().state.library.row(2).is_some());
    wait_until(&mut reopened, "the pictures from the cache", |app| is_current(app, 2));
    assert_eq!(reopened.state().state.module, Module::Library);
}

#[test]
fn turning_an_unedited_photo_needs_no_render() {
    let mut app = library_app(1);
    app.state_mut().state.apply(Action::Turn(Orientation::RotateCw));
    for _ in 0..4 {
        app.step();
    }
    let row: LibraryRow = row(&app, 0);
    assert_eq!(row.recipe_hash, None);
    assert_eq!(row.turned, Orientation::RotateCw);
}

#[test]
fn badges_mark_edits_crops_and_pictures_still_being_made() {
    let mut app = library_app(4);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.0);
    app.state_mut().state.edit_mut().expect("an open photo").recipe.crop.left = 0.3;
    let_settle(&mut app);
    app.state_mut().state.apply(Action::CopySettings);
    app.step();
    app.state_mut().state.apply(Action::Confirm);
    app.state_mut().state.apply(Action::ShowGrid);
    let variants: Vec<_> = (1..3).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(variants);
    app.state_mut().state.apply(Action::PasteSettings);
    for _ in 0..3 {
        app.step();
    }
    save(&mut app, "pictures-badges-rendering");
    wait_until(&mut app, "the renders", |app| (0..3).all(|index| is_current(app, index)));
    for _ in 0..6 {
        app.step();
    }
    save(&mut app, "pictures-badges");
    assert!(row(&app, 0).cropped && !row(&app, 3).cropped);
    assert!(row(&app, 1).recipe_hash.is_some() && row(&app, 3).recipe_hash.is_none());
}

#[test]
fn a_photo_that_cannot_be_rendered_stops_saying_it_is_updating() {
    let mut app = library_app(2);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    let_settle(&mut app);
    app.state_mut().state.apply(Action::CopySettings);
    app.step();
    app.state_mut().state.apply(Action::Confirm);
    grid(&mut app);
    let victim = row(&app, 1);
    std::fs::write(&victim.path, b"not a raw any more").expect("overwriting the file");
    let all: Vec<_> = (0..2).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(all);
    app.state_mut().state.apply(Action::PasteSettings);
    wait_until(&mut app, "the pasted recipe", |app| row(app, 1).recipe_hash.is_some());
    wait_until(&mut app, "the failed render to settle", |app| {
        app.state().darkroom.standing(&row(app, 1)) == Standing::Settled
    });
    let failed = row(&app, 1);
    let picture = app.state().darkroom.picture(&failed, PreviewSize::Grid).expect("the embedded picture");
    assert!(!picture.updating);

    let mut changed = failed.clone();
    changed.fingerprint = Fingerprint([9; 16]);
    assert_eq!(app.state().darkroom.standing(&changed), Standing::Rendering, "a changed file is tried again");
    let mut missing = failed.clone();
    missing.status = PhotoStatus::Missing;
    assert_eq!(app.state().darkroom.standing(&missing), Standing::Settled);
    app.state_mut().darkroom.show_row(&missing);
    assert_eq!(app.state().darkroom.standing(&failed), Standing::Rendering, "back from missing, it is tried again");
}

#[test]
fn losing_the_gpu_mid_edit_leaves_the_pictures_to_come_back() {
    let mut app = library_app(2);
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    brighten(&mut app, 1.5);
    let_settle(&mut app);
    app.state_mut().context().simulate_device_loss();
    // A background render still on its way out holds up wgpu's word that the device is gone.
    let deadline = Instant::now() + std::time::Duration::from_secs(20);
    let handed_over = loop {
        app.step();
        if let Some(state) = app.state().handoff().take_state() {
            break state;
        }
        assert!(Instant::now() < deadline, "state kept");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(!handed_over.device_lost);
    let TestApp { harness, fixture } = app;
    drop(harness);
    let store = fixture.store();
    let mut reopened = open_app(fixture, store, WINDOW, 1.0, |app| {
        app.state.panels.filmstrip = false;
        app.state.apply(Action::ShowGrid);
    });
    wait_until(&mut reopened, "the rows", |app| app.state().state.library.row(0).is_some());
    wait_until(&mut reopened, "the picture again", |app| is_current(app, 0));
}

fn drag_frame_times(follow: bool) -> Vec<f64> {
    let mut app = support::editing_raw(&support::synthetic_raw(1600, 1200, 0, [1.0; 3]), 2);
    app.state_mut().darkroom.follow_edits = follow;
    let track = support::slider_rect(&app, "Exposure");
    let from = track.center();
    app.hover_at(from);
    app.step();
    app.drag_at(from);
    app.step();
    let mut times = Vec::new();
    for frame in 1..=60 {
        app.hover_at(from + eframe::egui::vec2(frame as f32 * 1.2, 0.0));
        let start = Instant::now();
        app.step();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    app.drop_at(from);
    times
}

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
#[ignore = "timing, for a quiet machine: run with --nocapture"]
fn following_the_edit_costs_a_slider_frame_little() {
    for round in 0..3 {
        let (off, on) = (drag_frame_times(false), drag_frame_times(true));
        let worst = |times: &[f64]| times.iter().copied().fold(0.0, f64::max);
        println!(
            "round {round}: off median {:.1} ms max {:.1} ms, on median {:.1} ms max {:.1} ms",
            median(off.clone()),
            worst(&off),
            median(on.clone()),
            worst(&on)
        );
    }
}

/// Frames of every library view on real raws, for looking at: `UNLIGHT_SNAPSHOTS=dir`.
#[test]
fn real_raws_in_every_library_view() {
    let Some(samples) = support::samples() else {
        eprintln!("no UNLIGHT_SAMPLES, skipping");
        return;
    };
    let fixture = support::Fixture::empty();
    for name in ["pixel4xl.dng", "gh5.RW2", "canon-5d4.CR2", "nikon-z6.NEF"] {
        std::fs::copy(samples.join(name), fixture.photos.join(name)).expect("copying a sample");
    }
    let store = fixture.store();
    fixture.scan(&store);
    let mut app = open_app(fixture, store, WINDOW, 1.0, |_| {});
    settle(&mut app, |app| app.state.edit().is_some());
    app.state_mut().state.apply(Action::ShowDevelop);
    settle(&mut app, support::live);
    {
        let edit = app.state_mut().state.edit_mut().expect("an open photo");
        edit.recipe.basic.exposure = 0.8;
        edit.recipe.basic.contrast = 25.0;
        edit.recipe.crop.left = 0.15;
        edit.recipe.crop.right = 0.85;
        edit.note("Edit", "", unlight_app::state::edit::Step::New);
    }
    let_settle(&mut app);
    app.state_mut().state.apply(Action::VirtualCopy);
    settle(&mut app, |app| {
        app.state.library.count() == Some(5)
            && app.state.focused().is_some_and(|row| row.copy_name.is_some())
            && app.state.edit().is_some()
            && support::live(app)
    });
    {
        let edit = app.state_mut().state.edit_mut().expect("the copy");
        edit.recipe.basic.exposure = -0.8;
        edit.recipe.crop = Default::default();
        edit.note("Edit", "", unlight_app::state::edit::Step::New);
    }
    let_settle(&mut app);
    save(&mut app, "real-develop-filmstrip");
    app.state_mut().state.apply(Action::ShowGrid);
    wait_until(&mut app, "the edited pictures", |app| (0..2).all(|index| is_current(app, index)));
    for _ in 0..8 {
        app.step();
    }
    save(&mut app, "real-grid");
    // An edit whose picture is still being made, held there so it can be seen.
    app.state_mut().darkroom.hold_renders = true;
    let unrendered = row(&app, 3);
    app.state_mut().state.library.set_look(
        unrendered.variant,
        unlight_app::pictures::RowLook { turned: Orientation::Normal, recipe_hash: Some(77), cropped: true },
    );
    for _ in 0..8 {
        app.step();
    }
    save(&mut app, "real-grid-updating");
    app.state_mut().darkroom.hold_renders = false;
    let all: Vec<_> = (0..5).map(|index| row(&app, index).variant).collect();
    app.state_mut().state.library.set_selection(all[..3].to_vec());
    for view in [
        ("real-loupe", Action::ShowLoupe),
        ("real-compare", Action::ShowCompare),
        ("real-survey", Action::ShowSurvey),
    ] {
        app.state_mut().state.apply(view.1);
        wait_until(&mut app, view.0, |app| (0..2).all(|index| is_current(app, index)));
        for _ in 0..10 {
            app.step();
        }
        save(&mut app, view.0);
    }
}
