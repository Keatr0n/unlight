//! The pipeline against the serial path it replaces, on real camera files. They skip when
//! `UNLIGHT_SAMPLES` isn't set.

use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tempfile::tempdir;
use unlight_deliver::{Batch, Event, Job, Summary, run, run_serial};
use unlight_engine::{ExportOptions, FaultInjection, SchedulerConfig};
use unlight_output::{CollisionPolicy, ExportPreset, ExportSettings};
use unlight_recipe::{Orientation, Recipe};

const SMALL: [&str; 3] = ["pixel4xl.dng", "gh5.RW2", "sony-a7c-iso12800.ARW"];

fn sample(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("UNLIGHT_SAMPLES")?).join(name);
    path.is_file().then_some(path)
}

fn samples() -> Option<Vec<PathBuf>> {
    SMALL.iter().map(|name| sample(name)).collect()
}

fn preset(name: &str) -> ExportSettings {
    ExportPreset::builtin().into_iter().find(|preset| preset.name == name).unwrap().settings
}

fn job(path: &Path, exposure: f32) -> Job {
    let mut recipe = Recipe::default();
    recipe.basic.exposure = exposure;
    Job {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path: path.to_owned(),
        recipe,
        orientation: Orientation::Normal,
        rating: 3,
        problem: None,
        sequence: 0,
        extras: Default::default(),
        original: None,
    }
}

fn numbered(mut jobs: Vec<Job>) -> Vec<Job> {
    for (index, job) in jobs.iter_mut().enumerate() {
        job.sequence = index as u32 + 1;
    }
    jobs
}

fn listing(directory: &Path) -> Files {
    fs::read_dir(directory)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (entry.file_name().to_string_lossy().into_owned(), fs::read(entry.path()).unwrap())
        })
        .collect()
}

fn quiet(event: Event) {
    if let Event::Failed { name, message, .. } = event {
        eprintln!("{name} failed: {message}");
    }
}

type Files = BTreeMap<String, Vec<u8>>;

fn run_both(jobs: Vec<Job>, settings: &ExportSettings) -> (Summary, Files, Files) {
    let (fast, slow) = (tempdir().unwrap(), tempdir().unwrap());
    let cancel = AtomicBool::new(false);
    let summary = run(&Batch::new(numbered(jobs.clone()), settings, fast.path()), &cancel, &quiet);
    run_serial(&Batch::new(numbered(jobs), settings, slow.path()), &cancel, &quiet);
    (summary, listing(fast.path()), listing(slow.path()))
}

#[test]
fn files_are_byte_identical_to_the_serial_path() {
    let Some(paths) = samples() else { return };
    for name in ["Full-size JPEG", "Web JPEG"] {
        let jobs = paths.iter().enumerate().map(|(index, path)| job(path, index as f32 * 0.5)).collect();
        let (summary, pipelined, serial) = run_both(jobs, &preset(name));
        assert_eq!((summary.written, summary.failed), (3, 0), "{name}");
        assert_eq!(pipelined.len(), 3, "{name}");
        assert!(pipelined == serial, "{name}: files differ");
    }
}

#[test]
fn colliding_names_are_numbered_in_photo_order() {
    let Some(path) = sample(SMALL[0]) else { return };
    let jobs: Vec<Job> = (0..4).map(|index| job(&path, index as f32 * 0.4 - 0.6)).collect();
    let (summary, pipelined, serial) = run_both(jobs, &preset("Web JPEG"));
    assert_eq!(summary.written, 4);
    let names: Vec<_> = pipelined.keys().cloned().collect();
    assert_eq!(names, ["pixel4xl-1.jpg", "pixel4xl-2.jpg", "pixel4xl-3.jpg", "pixel4xl.jpg"]);
    assert!(pipelined == serial, "each name must hold the same photo as in a serial run");
}

#[test]
fn overwrite_and_skip_keep_the_first_or_last_photo_as_before() {
    let Some(path) = sample(SMALL[0]) else { return };
    for collision in [CollisionPolicy::Overwrite, CollisionPolicy::Skip] {
        let settings = ExportSettings { collision, ..preset("Web JPEG") };
        let jobs = (0..3).map(|index| job(&path, index as f32 * 0.4 - 0.4)).collect();
        let (summary, pipelined, serial) = run_both(jobs, &settings);
        assert_eq!(pipelined.len(), 1, "{collision:?}");
        assert_eq!(summary.skipped, if collision == CollisionPolicy::Skip { 2 } else { 0 });
        assert!(pipelined == serial, "{collision:?}");
    }
}

#[test]
fn sequence_numbers_follow_the_list_even_when_a_photo_fails() {
    let Some(paths) = samples() else { return };
    let settings = ExportSettings { filename_template: "{seq}_{name}".into(), ..preset("Web JPEG") };
    let mut jobs: Vec<Job> = paths.iter().map(|path| job(path, 0.0)).collect();
    jobs.insert(1, job(Path::new("/nonexistent/IMG_0001.ARW"), 0.0));
    let failures = Mutex::new(Vec::new());
    let directory = tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let summary = run(&Batch::new(numbered(jobs), &settings, directory.path()), &cancel, &|event| {
        if let Event::Failed { index, message, .. } = event {
            failures.lock().unwrap().push((index, message));
        }
    });
    assert_eq!((summary.written, summary.failed), (3, 1));
    let failures = failures.into_inner().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, 1);
    assert!(failures[0].1.contains("the file is missing"), "{}", failures[0].1);
    let names: Vec<_> = listing(directory.path()).into_keys().collect();
    assert_eq!(names, ["0001_pixel4xl.jpg", "0003_gh5.jpg", "0004_sony-a7c-iso12800.jpg"]);
}

#[test]
fn cancelling_stops_promptly_and_leaves_no_partial_files() {
    let Some(paths) = samples() else { return };
    let jobs: Vec<Job> = paths.iter().cycle().take(9).map(|path| job(path, 0.0)).collect();
    let directory = tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let settings = preset("Full-size JPEG");
    let summary = run(&Batch::new(numbered(jobs), &settings, directory.path()), &cancel, &|event| {
        if matches!(event, Event::Finished { .. }) {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(summary.cancelled);
    assert!(summary.written >= 1 && summary.written < 9, "{}", summary.written);
    let names: Vec<_> = listing(directory.path()).into_keys().collect();
    assert_eq!(names.len(), summary.written, "{names:?}");
    assert!(names.iter().all(|name| !name.starts_with('.')), "{names:?}");
}

#[test]
fn a_lost_device_costs_only_the_photo_in_flight() {
    let Some(paths) = samples() else { return };
    let settings = preset("Web JPEG");
    let jobs: Vec<Job> = paths.iter().map(|path| job(path, 0.0)).collect();
    let fault = ExportOptions {
        schedule: SchedulerConfig { initial_edge: 512, max_edge: 512, ..SchedulerConfig::BACKGROUND },
        fault: FaultInjection::LoseDeviceOnceAfter(2),
        ..ExportOptions::default()
    };
    let clean = tempdir().unwrap();
    let hurt = tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    run(&Batch::new(numbered(jobs.clone()), &settings, clean.path()), &cancel, &quiet);
    let mut batch = Batch::new(numbered(jobs), &settings, hurt.path());
    batch.options = fault;
    let summary = run(&batch, &cancel, &quiet);
    assert_eq!((summary.written, summary.failed), (3, 0));
    assert_eq!(summary.device_losses, 3);
    assert!(listing(clean.path()) == listing(hurt.path()), "recovered files differ from clean ones");
}

#[test]
fn a_tiny_memory_budget_still_finishes_every_photo() {
    let Some(paths) = samples() else { return };
    let settings = preset("Web JPEG");
    let jobs: Vec<Job> = paths.iter().map(|path| job(path, 0.0)).collect();
    let directory = tempdir().unwrap();
    let mut batch = Batch::new(numbered(jobs), &settings, directory.path());
    batch.memory_budget = 1;
    let summary = run(&batch, &AtomicBool::new(false), &quiet);
    assert_eq!(summary.written, 3);
}

#[test]
fn events_report_every_photo_once() {
    let Some(paths) = samples() else { return };
    let settings = preset("Web JPEG");
    let jobs: Vec<Job> = paths.iter().map(|path| job(path, 0.0)).collect();
    let directory = tempdir().unwrap();
    let seen = Mutex::new(Vec::new());
    let batch = Batch::new(numbered(jobs), &settings, directory.path());
    run(&batch, &AtomicBool::new(false), &|event| {
        if let Event::Finished { index, .. } = event {
            seen.lock().unwrap().push(index);
        }
    });
    let mut seen = seen.into_inner().unwrap();
    seen.sort_unstable();
    assert_eq!(seen, [0, 1, 2]);
}

#[test]
fn an_empty_batch_is_a_no_op() {
    let settings = preset("Web JPEG");
    let directory = tempdir().unwrap();
    let summary = run(&Batch::new(Vec::new(), &settings, directory.path()), &AtomicBool::new(false), &quiet);
    assert_eq!((summary.written, summary.skipped, summary.failed, summary.cancelled), (0, 0, 0, false));
}

#[test]
fn a_folder_that_vanishes_midway_fails_the_rest_with_reasons_and_leaves_nothing() {
    let Some(paths) = samples() else { return };
    let jobs: Vec<Job> = paths.iter().cycle().take(5).map(|path| job(path, 0.0)).collect();
    let parent = tempdir().unwrap();
    let directory = parent.path().join("out");
    fs::create_dir(&directory).unwrap();
    let settings = preset("Web JPEG");
    let failures = Mutex::new(Vec::new());
    let removed = AtomicBool::new(false);
    let batch = Batch::new(numbered(jobs), &settings, &directory);
    let summary = run(&batch, &AtomicBool::new(false), &|event| match event {
        Event::Finished { .. } if !removed.swap(true, Ordering::SeqCst) => {
            fs::remove_dir_all(&directory).unwrap();
        }
        Event::Failed { message, .. } => failures.lock().unwrap().push(message),
        _ => {}
    });
    assert_eq!((summary.written, summary.failed), (1, 4));
    let failures = failures.into_inner().unwrap();
    assert!(failures.iter().all(|message| !message.is_empty()), "{failures:?}");
    assert!(!directory.exists(), "the pipeline must not recreate the folder");
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}
