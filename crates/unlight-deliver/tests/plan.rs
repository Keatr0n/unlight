//! What a plan adds to a batch: a folder, a number and extra metadata per photo, photos that
//! are exported as themselves, and the name check made as each file takes its name. Photos
//! exported as themselves need no GPU; the rendered ones skip when `UNLIGHT_SAMPLES` isn't set.

use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use tempfile::tempdir;
use unlight_deliver::{Batch, Event, Extras, Job, Original, SidecarWriter, run};
use unlight_output::{CollisionPolicy, ExportPreset, ExportSettings, ImageMetadata};
use unlight_recipe::{Orientation, Recipe};

fn settings(template: &str) -> ExportSettings {
    let mut settings = ExportPreset::builtin().into_iter().next().unwrap().settings;
    settings.filename_template = template.into();
    settings.collision = CollisionPolicy::Unique;
    settings
}

fn sidecar(text: &'static str) -> SidecarWriter {
    Arc::new(move |path: &Path| fs::write(path, text).map_err(|error| error.to_string()))
}

fn copy_job(path: &Path, sequence: u32, writer: SidecarWriter) -> Job {
    Job {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path: path.to_owned(),
        recipe: Recipe::default(),
        orientation: Orientation::Normal,
        rating: 0,
        problem: None,
        sequence,
        extras: Extras { custom_text: Some("wedding".into()), ..Extras::default() },
        original: Some(Original {
            sidecar: writer,
            metadata: ImageMetadata { source_name: path.file_stem().unwrap().to_string_lossy().into_owned(), ..ImageMetadata::default() },
        }),
    }
}

fn collect(batch: &Batch<'_>) -> (Vec<Event>, unlight_deliver::Summary) {
    let events = Mutex::new(Vec::new());
    let summary = run(batch, &AtomicBool::new(false), &|event| events.lock().unwrap().push(event));
    (events.into_inner().unwrap(), summary)
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn each_original_goes_to_the_folder_its_job_says_and_a_missing_one_keeps_its_number() {
    let source = tempdir().unwrap();
    let out = tempdir().unwrap();
    let files: Vec<PathBuf> = ["a.dng", "b.dng", "c.dng"].iter().map(|name| source.path().join(name)).collect();
    for file in [&files[0], &files[2]] {
        fs::write(file, file.file_name().unwrap().as_encoded_bytes()).unwrap();
    }
    let jobs = files
        .iter()
        .enumerate()
        .map(|(index, file)| copy_job(file, 10 + index as u32, sidecar("<xmp/>")))
        .collect();
    let settings = settings("{name}");
    let mut batch = Batch::new(jobs, &settings, out.path());
    let seen = Mutex::new(Vec::new());
    let locate = |job: &Job, metadata: &ImageMetadata| -> Result<PathBuf, String> {
        seen.lock().unwrap().push((metadata.sequence, metadata.custom_text.clone()));
        let folder = out.path().join(format!("{}-{}", metadata.sequence, metadata.custom_text.clone().unwrap_or_default()));
        fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let _ = job;
        Ok(folder)
    };
    batch.locate = Some(&locate);
    let (events, summary) = collect(&batch);

    assert_eq!((summary.written, summary.failed), (2, 1), "{events:?}");
    assert_eq!(names(out.path()), ["10-wedding", "12-wedding"]);
    assert_eq!(names(&out.path().join("10-wedding")), ["a.dng", "a.xmp"]);
    assert_eq!(names(&out.path().join("12-wedding")), ["c.dng", "c.xmp"]);
    assert_eq!(fs::read(out.path().join("12-wedding/c.dng")).unwrap(), b"c.dng");
    let mut seen = seen.into_inner().unwrap();
    seen.sort();
    assert_eq!(seen, [(10, Some("wedding".to_owned())), (12, Some("wedding".to_owned()))]);
    let failed: Vec<usize> = events.iter().filter_map(|event| if let Event::Failed { index, .. } = event { Some(*index) } else { None }).collect();
    assert_eq!(failed, [1], "the missing photo is the one that fails, at its own index");
}

#[test]
fn originals_with_the_same_name_are_numbered_in_photo_order() {
    let source = tempdir().unwrap();
    let out = tempdir().unwrap();
    let mut jobs = Vec::new();
    for (index, folder) in ["one", "two", "three", "four"].iter().enumerate() {
        let path = source.path().join(folder).join("IMG_1.dng");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, folder.as_bytes()).unwrap();
        jobs.push(copy_job(&path, index as u32 + 1, sidecar("<xmp/>")));
    }
    let settings = settings("{name}");
    let mut batch = Batch::new(jobs, &settings, out.path());
    batch.encoders = 4;
    let (_, summary) = collect(&batch);
    assert_eq!(summary.written, 4);
    for (name, content) in [("IMG_1.dng", "one"), ("IMG_1-1.dng", "two"), ("IMG_1-2.dng", "three"), ("IMG_1-3.dng", "four")] {
        assert_eq!(fs::read(out.path().join(name)).unwrap(), content.as_bytes(), "{name}");
    }
}

#[test]
fn a_failed_sidecar_still_reports_that_the_photo_was_copied() {
    let source = tempdir().unwrap();
    let out = tempdir().unwrap();
    let path = source.path().join("IMG_1.dng");
    fs::write(&path, b"raw").unwrap();
    let failing: SidecarWriter = Arc::new(|_| Err("no space left".to_owned()));
    let settings = settings("{name}");
    let batch = Batch::new(vec![copy_job(&path, 1, failing)], &settings, out.path());
    let (events, summary) = collect(&batch);
    assert_eq!(summary.failed, 1);
    let message = events
        .iter()
        .find_map(|event| if let Event::Failed { message, .. } = event { Some(message.clone()) } else { None })
        .unwrap();
    assert!(message.contains("was copied, but its sidecar wasn't"), "{message}");
    assert!(message.contains("no space left"), "{message}");
    assert!(out.path().join("IMG_1.dng").is_file());
}

fn sample() -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("UNLIGHT_SAMPLES")?).join("pixel4xl.dng");
    path.is_file().then_some(path)
}

fn render_job(path: &Path, sequence: u32) -> Job {
    Job { original: None, ..copy_job(path, sequence, sidecar("")) }
}

#[test]
fn the_name_check_sees_each_file_in_photo_order_with_the_literal_name() {
    let Some(sample) = sample() else {
        return;
    };
    let source = tempdir().unwrap();
    let out = tempdir().unwrap();
    // Neither name may be taken for a template: the second has braces in it.
    let first = source.path().join("z.dng");
    let second = source.path().join("a{b}.dng");
    fs::copy(&sample, &first).unwrap();
    fs::copy(&sample, &second).unwrap();
    let jobs = vec![render_job(&first, 1), render_job(&second, 2)];
    let settings = settings("{name}");
    let mut batch = Batch::new(jobs, &settings, out.path());
    let asked = Mutex::new(Vec::new());
    let guard = |_: &Path, stem: &str, extension: &str| {
        asked.lock().unwrap().push(format!("{stem}.{extension}"));
        None
    };
    batch.guard = Some(&guard);
    let (events, summary) = collect(&batch);
    assert_eq!(summary.written, 2, "{events:?}");
    assert_eq!(*asked.lock().unwrap(), ["z.jpg", "a{b}.jpg"]);
    assert_eq!(names(out.path()), ["a{b}.jpg", "z.jpg"]);
}

#[test]
fn a_name_the_check_replaces_takes_the_next_free_number() {
    let Some(sample) = sample() else {
        return;
    };
    let source = tempdir().unwrap();
    let out = tempdir().unwrap();
    let path = source.path().join("shot.dng");
    fs::copy(&sample, &path).unwrap();
    fs::write(out.path().join("shot.jpg"), b"precious").unwrap();
    let mut settings = settings("{name}");
    settings.collision = CollisionPolicy::Overwrite;
    let mut batch = Batch::new(vec![render_job(&path, 1)], &settings, out.path());
    let guard = |_: &Path, stem: &str, _: &str| (stem == "shot").then(|| "shot-copy".to_owned());
    batch.guard = Some(&guard);
    let (events, summary) = collect(&batch);
    assert_eq!(summary.written, 1, "{events:?}");
    assert_eq!(fs::read(out.path().join("shot.jpg")).unwrap(), b"precious");
    assert!(out.path().join("shot-copy.jpg").is_file());
}
