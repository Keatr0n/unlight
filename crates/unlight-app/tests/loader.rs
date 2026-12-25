//! The loader's scheduling on real files and a real device: what it skips, what it keeps, and
//! what the raw cache saves.

mod support;

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use support::Fixture;
use unlight_app::loader::{Job, Loaded, Loader};
use unlight_catalog::PreviewCache;
use unlight_engine::GpuContext;
use unlight_recipe::Recipe;

fn loader(fixture: &Fixture) -> Loader {
    let context = GpuContext::new().expect("no Vulkan device for the app tests");
    let previews = Arc::new(PreviewCache::open(&fixture.dir.path().join("previews"), 1 << 28).expect("preview cache"));
    Loader::new(context, previews, Arc::new(|| {}))
}

fn session_job(path: &Path) -> Job {
    Job::Session { path: path.to_path_buf(), recipe: Box::new(Recipe::default()) }
}

fn next(loader: &Loader) -> Loaded {
    let start = Instant::now();
    loop {
        if let Some(loaded) = loader.try_next() {
            return loaded;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the loader never answered");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_decode_nobody_wants_any_more_stops_before_the_gpu() {
    let fixture = Fixture::with_photos(1);
    let path = fixture.photos.join("photo-000.dng");
    let loader = loader(&fixture);
    loader.set_wanted([]);
    loader.push(session_job(&path));
    assert!(matches!(next(&loader), Loaded::SessionSkipped { .. }));
}

#[test]
fn a_warmed_photo_opens_from_the_cache() {
    let fixture = Fixture::with_photos(1);
    let path = fixture.photos.join("photo-000.dng");
    let loader = loader(&fixture);
    loader.set_wanted([path.clone()]);
    loader.push(Job::Warm { path: path.clone() });
    loader.push(session_job(&path));
    assert!(matches!(next(&loader), Loaded::Session { .. }));
}

#[test]
fn photos_queued_in_either_lane_all_decode() {
    let fixture = Fixture::with_photos(6);
    let loader = loader(&fixture);
    let paths: Vec<_> = (0..6).map(|index| fixture.photos.join(format!("photo-{index:03}.dng"))).collect();
    loader.set_wanted(paths.clone());
    for path in &paths[1..] {
        loader.push(session_job(path));
    }
    loader.push_express(session_job(&paths[0]));
    let mut seen = Vec::new();
    for _ in 0..paths.len() {
        if let Loaded::Session { path, .. } = next(&loader) {
            seen.push(path);
        }
    }
    assert_eq!(seen.len(), paths.len());
    assert!(seen.contains(&paths[0]));
    assert!(loader.try_next().is_none());
}
