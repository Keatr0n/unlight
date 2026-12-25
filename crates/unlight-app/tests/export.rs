//! Exporting through the real app: the dialog's presets and sections, the queue behind it,
//! what persists, and that what's on screen is what gets written.

mod support;

use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use std::{
    fs,
    path::{Path, PathBuf},
};
use support::{Fixture, TestApp, library_app, open_app, row, save, settle};
use unlight_app::{
    action::Action,
    app::App,
    export_prefs::ExportPrefs,
    state::{Dialog, Effect},
};

fn files_in(directory: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(directory)
        .map_or_else(|_| Vec::new(), |entries| entries.flatten().map(|entry| entry.path()).collect());
    files.sort();
    files
}

fn latest_finished(app: &App) -> bool {
    app.state.export.runs.last().is_some_and(|run| run.finished)
}

fn all_finished(app: &App) -> bool {
    !app.state.export.runs.is_empty() && !app.state.export.is_busy()
}

/// Makes `folder` the place "Export with Previous" writes to.
fn export_to(app: &mut TestApp, folder: &Path) {
    app.state_mut().state.export_prefs.last.location.folder = folder.display().to_string();
}

fn select_all(app: &mut TestApp, count: usize) {
    app.key_press_modifiers(Modifiers::COMMAND, Key::A);
    settle(app, move |app| app.state.library.selection_len() == count);
}

#[test]
fn export_with_previous_needs_no_dialog_and_remembers_what_it_used() {
    let mut app = library_app(1);
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    app.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::E);
    app.step();
    assert_eq!(app.state().state.dialog, None);
    settle(&mut app, latest_finished);
    assert_eq!(files_in(&output).len(), 1);

    let saved = app.state().store.export_prefs_file();
    settle(&mut app, |_| saved.exists());
    let loaded = ExportPrefs::load(&saved);
    assert_eq!(loaded.last.location.folder, output.display().to_string());
    assert_eq!(loaded.recent_folders, [output.display().to_string()]);
}

#[test]
fn export_with_previous_asks_for_a_folder_when_there_is_none() {
    let mut app = library_app(1);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    app.step();
    assert_eq!(app.state().state.dialog, Some(Dialog::Export));
    assert!(app.state().state.export.runs.is_empty());
}

#[test]
fn an_edit_still_waiting_out_its_burst_is_in_the_export() {
    let mut app = library_app(1);
    let plain = app.fixture.dir.path().join("plain");
    export_to(&mut app, &plain);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    settle(&mut app, latest_finished);
    let baseline = fs::read(&files_in(&plain)[0]).unwrap();

    app.state_mut().state.edit_mut().expect("an edit").recipe.basic.exposure = 2.0;
    let brighter = app.fixture.dir.path().join("brighter");
    export_to(&mut app, &brighter);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    settle(&mut app, |app| {
        app.state.export.runs.len() == 2 && app.state.export.runs.iter().all(|run| run.finished)
    });
    let edited = fs::read(&files_in(&brighter)[0]).unwrap();
    assert_ne!(baseline, edited, "the export missed an edit that hadn't reached the catalog yet");
}

#[test]
fn a_second_export_queues_behind_the_first_instead_of_replacing_it() {
    let mut app = library_app(4);
    select_all(&mut app, 4);
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    assert_eq!(app.state().state.export.runs.len(), 2);

    let mut overlapped = false;
    let start = std::time::Instant::now();
    while !all_finished(app.state()) {
        assert!(start.elapsed() < support::LOAD_TIMEOUT, "the exports never finished");
        app.step();
        let running = app.state().state.export.runs.iter().filter(|run| run.started && !run.finished).count();
        overlapped |= running > 1;
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!overlapped, "two exports ran at once");
    let runs = &app.state().state.export.runs;
    assert!(runs.iter().all(|run| run.done == 4 && run.failures.is_empty()), "{runs:?}");
    assert!(runs[1].started_at >= runs[0].started_at);
    assert_eq!(files_in(&output).len(), 8, "the second run adds numbered copies");
}

#[test]
fn a_queued_export_can_be_cancelled_without_touching_the_running_one() {
    let mut app = library_app(3);
    select_all(&mut app, 3);
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    let second = app.state().state.export.runs[1].id;
    app.state_mut().state.effects.push(Effect::CancelExport(second));
    settle(&mut app, all_finished);
    let runs = &app.state().state.export.runs;
    assert_eq!((runs[0].done, runs[0].cancelled), (3, false));
    assert_eq!((runs[1].done, runs[1].cancelled), (0, true));
    assert_eq!(files_in(&output).len(), 3);
}

#[test]
fn failed_photos_can_be_run_again() {
    let mut app = library_app(3);
    select_all(&mut app, 3);
    let lost = row(&app, 1).path.clone();
    let backup = app.fixture.dir.path().join("backup.dng");
    fs::rename(&lost, &backup).unwrap();
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    settle(&mut app, latest_finished);
    let first = app.state().state.export.runs[0].clone();
    assert_eq!(first.failures.len(), 1);
    assert!(first.failures[0].variant.is_some());
    assert_eq!(files_in(&output).len(), 2);

    fs::rename(&backup, &lost).unwrap();
    app.state_mut().state.effects.push(Effect::RetryExport(first.id));
    settle(&mut app, |app| app.state.export.runs.len() == 2 && app.state.export.runs[1].finished);
    let retry = app.state().state.export.runs[1].clone();
    assert_eq!((retry.total, retry.done, retry.failures.len()), (1, 1, 0));
    assert_eq!(files_in(&output).len(), 3);
    assert!(app.state().state.export.runs[0].retried);
}

#[test]
fn the_original_preset_copies_the_raw_and_writes_a_sidecar() {
    let mut app = library_app(1);
    let source = row(&app, 0).path.clone();
    let output = app.fixture.dir.path().join("originals");
    app.state_mut().state.apply(Action::OpenExport);
    app.step();
    let form = app.state_mut().state.export_form.as_mut().expect("the form");
    let original = form.presets.iter().position(|preset| preset.config.original).expect("an original preset");
    form.choose_preset(original);
    form.config.location.folder = output.display().to_string();
    app.step();
    app.state_mut().state.start_export_from_form();
    settle(&mut app, latest_finished);
    let run = app.state().state.export.runs[0].clone();
    assert!(run.failures.is_empty(), "{:?}", run.failures);
    let name = source.file_name().unwrap();
    assert_eq!(fs::read(output.join(name)).unwrap(), fs::read(&source).unwrap());
    assert!(output.join(Path::new(name).with_extension("xmp")).is_file());
}

#[test]
fn ticking_presets_exports_each_version_beside_the_others() {
    let mut app = library_app(1);
    let output = app.fixture.dir.path().join("versions");
    app.state_mut().state.apply(Action::OpenExport);
    app.step();
    let form = app.state_mut().state.export_form.as_mut().expect("the form");
    form.choose_preset(0);
    form.config.location.folder = output.display().to_string();
    form.config.location.use_subfolder = false;
    form.config.settings.filename_template = "{name}_{text}".into();
    form.config.naming.custom_text = "full".into();
    form.ticked.insert(1);
    app.step();
    app.state_mut().state.start_export_from_form();
    settle(&mut app, all_finished);
    assert_eq!(app.state().state.export.runs.len(), 2);
    let names: Vec<String> = files_in(&output)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|name| name.ends_with("_full.jpg")), "{names:?}");
}

#[test]
fn the_dialog_fits_a_960_by_600_window_with_every_section_reachable() {
    let fixture = Fixture::with_photos(2);
    let store = fixture.store();
    fixture.scan(&store);
    let mut app = open_app(fixture, store, vec2(960.0, 600.0), 1.0, |_| {});
    settle(&mut app, |app| app.state.edit().is_some());
    app.state_mut().state.export_prefs.last.location.folder = "/tmp".into();
    app.state_mut().state.apply(Action::OpenExport);
    for _ in 0..4 {
        app.step();
    }
    save(&mut app, "export_dialog_960");
    for title in ["Export Location", "File Naming", "File Settings", "Image Sizing", "Output Sharpening", "Metadata", "Watermark"] {
        assert!(app.query_by_label(title).is_some(), "{title} is missing");
    }
    assert!(app.query_by_label("Export").is_some());
    assert!(app.query_by_label("Cancel").is_some());

    let form = app.state_mut().state.export_form.as_mut().expect("the form");
    form.config.settings.max_file_kb = Some(500);
    form.config.settings.resize = Some(unlight_output::ResizeSettings {
        mode: unlight_output::ResizeMode::LongEdge(2048),
        allow_upscale: false,
    });
    form.config.settings.sharpening = Some(unlight_output::OutputSharpening {
        media: unlight_output::SharpenMedia::Screen,
        amount: unlight_output::SharpenAmount::Standard,
    });
    form.config.settings.watermark = Some(unlight_output::WatermarkSettings {
        source: unlight_output::WatermarkSource::Text {
            text: "© Jane".into(),
            font: PathBuf::new(),
            color: [255, 255, 255],
        },
        anchor: unlight_output::Anchor::BottomRight,
        opacity: 0.6,
        scale: 0.2,
        inset: 0.02,
    });
    for (name, open) in [
        ("export_dialog_960_format", [false, false, true, true, false, false, false]),
        ("export_dialog_960_finishing", [false, false, false, false, true, true, false]),
        ("export_dialog_960_sizing", [false, false, false, true, false, false, false]),
        ("export_dialog_960_watermark", [false, false, false, false, false, false, true]),
    ] {
        app.state_mut().state.export_form.as_mut().expect("the form").open = open;
        for _ in 0..4 {
            app.step();
        }
        save(&mut app, name);
    }
    app.hover_at(eframe::egui::pos2(600.0, 350.0));
    app.event(eframe::egui::Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -2000.0),
        phase: eframe::egui::TouchPhase::Move,
        source: eframe::egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    for _ in 0..6 {
        app.step();
    }
    save(&mut app, "export_dialog_960_watermark_scrolled");
}

#[test]
fn the_progress_chip_and_finished_toast_appear_in_the_ui() {
    let mut app = library_app(3);
    select_all(&mut app, 3);
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    app.state_mut().state.apply(Action::ExportWithPrevious);
    settle(&mut app, |app| app.state.export.current().is_some_and(|run| run.done >= 1));
    save(&mut app, "export_progress");
    assert!(app.query_by_label("Cancel the exports").is_some());
    settle(&mut app, all_finished);
    assert!(app.state().state.export.toast.is_some());
    save(&mut app, "export_toast");
    assert!(app.query_by_label("Dismiss").is_some());
    app.state_mut().state.export.panel_open = true;
    app.step();
    app.step();
    save(&mut app, "export_panel");
    assert!(app.query_by_label("Clear finished").is_some());
}

#[test]
fn the_top_bar_shows_export_progress_beside_its_other_items_at_960_and_1600() {
    for (width, height) in [(960.0, 600.0), (1600.0, 900.0)] {
        let fixture = Fixture::with_photos(4);
        let store = fixture.store();
        fixture.scan(&store);
        let mut app = open_app(fixture, store, vec2(width, height), 1.0, |_| {});
        settle(&mut app, |app| app.state.edit().is_some());
        select_all(&mut app, 4);
        let output = app.fixture.dir.path().join("out");
        export_to(&mut app, &output);
        app.state_mut().state.apply(Action::ExportWithPrevious);
        settle(&mut app, |app| app.state.export.current().is_some_and(|run| run.done >= 1));
        save(&mut app, &format!("export_top_bar_{}", width as u32));
        assert!(app.query_by_label("Cancel the exports").is_some(), "{width}: no progress chip");
        settle(&mut app, all_finished);
        assert_eq!(files_in(&output).len(), 4);
    }
}

#[test]
fn files_are_numbered_in_the_order_the_photos_are_on_screen_not_by_id() {
    let mut app = library_app(3);
    app.state_mut().state.library.set_sort(unlight_catalog::Sort { key: unlight_catalog::SortKey::FileName, descending: true });
    settle(&mut app, |app| app.state.library.row(0).is_some_and(|row| row.path.ends_with("photo-002.dng")));
    select_all(&mut app, 3);
    let output = app.fixture.dir.path().join("out");
    export_to(&mut app, &output);
    {
        let last = &mut app.state_mut().state.export_prefs.last;
        last.settings.filename_template = "{seq}_{name}".into();
        last.naming.start_number = 1;
        last.location.use_subfolder = false;
    }
    app.state_mut().state.apply(Action::ExportWithPrevious);
    settle(&mut app, all_finished);
    let names: Vec<String> = files_in(&output)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["0001_photo-002.jpg", "0002_photo-001.jpg", "0003_photo-000.jpg"]);
}
