//! What an export may and may not touch: the source folder is never written to, an original
//! carries its own variant's settings, and files beside the originals keep their neighbours.

mod support;

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use support::{Fixture, LOAD_TIMEOUT};
use unlight_app::{
    export::{ExportEvent, ExportJob, Exporter},
    export_plan::{ExportPlan, Location, Place},
    store::Store,
};
use unlight_catalog::{Filter, Page, PhotoId, Sort, VariantId, xmp::read_sidecar};
use unlight_output::{CollisionPolicy, ExportSettings};
use unlight_recipe::Recipe;

const ALL: Page = Page { offset: 0, limit: 100 };

struct Outcome {
    written: Vec<PathBuf>,
    failures: Vec<String>,
}

fn rows(store: &Store) -> Vec<(PhotoId, VariantId)> {
    let rows = store.catalog.query(&Filter::default(), Sort::default(), ALL).unwrap();
    rows.iter().map(|row| (row.photo, row.variant)).collect()
}

fn export(store: &Store, variants: Vec<VariantId>, settings: ExportSettings, plan: ExportPlan) -> Outcome {
    let job = ExportJob { variants, settings, plan };
    let exporter = Exporter::start(store.catalog.clone(), job, Arc::new(|| {})).unwrap();
    let start = Instant::now();
    let mut outcome = Outcome { written: Vec::new(), failures: Vec::new() };
    loop {
        assert!(start.elapsed() < LOAD_TIMEOUT, "the export never finished");
        match exporter.try_next() {
            Some(ExportEvent::Finished { path, .. }) => outcome.written.extend(path),
            Some(ExportEvent::Failed(failure)) => outcome.failures.push(failure.message),
            Some(ExportEvent::Done { .. }) => return outcome,
            Some(ExportEvent::Started { .. }) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn original_into(folder: &Path) -> ExportPlan {
    ExportPlan {
        original: true,
        location: Location { folder: folder.display().to_string(), ..Location::default() },
        ..ExportPlan::default()
    }
}

fn age(path: &Path) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
}

#[test]
fn exporting_an_original_leaves_the_sources_sidecar_and_its_conflict_alone() {
    let fixture = Fixture::with_photos(1);
    let store = fixture.store();
    fixture.scan(&store);
    let (photo, variant) = rows(&store)[0];
    let sidecar = store.catalog.write_sidecar(photo).unwrap();
    store.catalog.set_rating(&[variant], 3).unwrap();
    let foreign = r#"<rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+0.50"/></rdf:RDF>"#;
    fs::write(&sidecar, fs::read_to_string(&sidecar).unwrap().replace("</rdf:RDF>", foreign)).unwrap();
    age(&sidecar);
    fixture.scan(&store);
    assert_eq!(store.catalog.sidecar_conflicts().unwrap(), [photo]);
    let before = fs::read(&sidecar).unwrap();
    let modified = fs::metadata(&sidecar).unwrap().modified().unwrap();

    let out = fixture.dir.path().join("out");
    let outcome = export(&store, vec![variant], ExportSettings::default(), original_into(&out));

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(fs::read(&sidecar).unwrap(), before);
    assert_eq!(fs::metadata(&sidecar).unwrap().modified().unwrap(), modified);
    assert_eq!(store.catalog.sidecar_conflicts().unwrap(), [photo]);
    assert_eq!(store.catalog.dirty_sidecars().unwrap(), [photo]);
    let copy = fs::read_to_string(out.join("photo-000.xmp")).unwrap();
    assert!(copy.contains("crs:Exposure2012"), "what another program wrote travels along");
    assert!(out.join("photo-000.dng").is_file());
}

#[test]
fn an_original_can_be_exported_from_a_folder_that_cannot_be_written() {
    let fixture = Fixture::with_photos(1);
    let store = fixture.store();
    fixture.scan(&store);
    let (_, variant) = rows(&store)[0];
    fs::set_permissions(&fixture.photos, fs::Permissions::from_mode(0o555)).unwrap();

    let out = fixture.dir.path().join("out");
    let outcome = export(&store, vec![variant], ExportSettings::default(), original_into(&out));

    fs::set_permissions(&fixture.photos, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert!(out.join("photo-000.dng").is_file());
    assert!(out.join("photo-000.xmp").is_file());
    assert!(!fixture.photos.join("photo-000.xmp").exists(), "nothing appeared in the source folder");
}

#[test]
fn an_original_of_a_virtual_copy_carries_that_copys_edit() {
    let fixture = Fixture::with_photos(1);
    let store = fixture.store();
    fixture.scan(&store);
    let (_, master) = rows(&store)[0];
    let copy = store.catalog.create_virtual_copy(master).unwrap();
    let mut recipe = Recipe::default();
    recipe.basic.exposure = 1.25;
    store.catalog.save_recipe(copy, &recipe, "Exposure").unwrap();

    let out = fixture.dir.path().join("out");
    let outcome = export(&store, vec![master, copy], ExportSettings::default(), original_into(&out));

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(read_sidecar(&out.join("photo-000.xmp")).unwrap().recipe, None);
    assert_eq!(read_sidecar(&out.join("photo-000-1.xmp")).unwrap().recipe, Some(recipe));
}

#[test]
fn the_folder_reported_is_the_one_the_file_went_to() {
    let fixture = Fixture::with_photos(1);
    let store = fixture.store();
    fixture.scan(&store);
    let (_, variant) = rows(&store)[0];
    let out = fixture.dir.path().join("out");
    let mut plan = original_into(&out);
    plan.location.use_subfolder = true;
    plan.location.subfolder = "{year}".to_owned();

    let outcome = export(&store, vec![variant], ExportSettings::default(), plan);

    assert_eq!(outcome.written.len(), 1);
    assert_eq!(outcome.written[0].parent().unwrap(), out.join("2024"));
}

#[test]
fn overwriting_beside_the_originals_never_replaces_a_cameras_file() {
    let fixture = Fixture::with_photos(1);
    let store = fixture.store();
    fixture.scan(&store);
    let (_, variant) = rows(&store)[0];
    let camera_jpeg = fixture.photos.join("PHOTO-000.JPG");
    fs::write(&camera_jpeg, b"the camera's own").unwrap();
    let plan = ExportPlan {
        location: Location { place: Place::SameAsOriginal, ..Location::default() },
        ..ExportPlan::default()
    };
    let settings = ExportSettings { collision: CollisionPolicy::Overwrite, ..ExportSettings::default() };

    let outcome = export(&store, vec![variant], settings, plan);

    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(fs::read(&camera_jpeg).unwrap(), b"the camera's own");
    assert_eq!(outcome.written, [fixture.photos.join("photo-000-1.jpg")]);
}
