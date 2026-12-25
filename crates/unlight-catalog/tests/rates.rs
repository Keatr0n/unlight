//! How fast the catalog scans and the preview cache fills, as wall time against CPU time, which
//! shows whether the work really spreads over the cores even when the machine is busy. Only
//! runs when asked:
//!
//! `UNLIGHT_SAMPLES=... cargo test --release -p unlight-catalog --test rates -- --ignored --nocapture`

mod common;

use common::{SyntheticRaw, TestCatalog, sample_files, samples_dir};
use rayon::prelude::*;
use std::{fs, time::Instant};
use unlight_catalog::{Fingerprint, PreviewCache, PreviewSize, PreviewSource};

fn cpu_seconds() -> f64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split_whitespace().collect();
    let ticks = |index: usize| fields[index].parse::<f64>().unwrap();
    (ticks(11) + ticks(12)) / 100.0
}

fn report(name: &str, items: usize, wall: f64, cpu: f64) {
    println!(
        "{name:<34} {items:5} items  wall {:7.0} ms  cpu {:7.0} ms  cpu/wall {:5.2}  {:7.1}/s",
        wall * 1000.0,
        cpu * 1000.0,
        cpu / wall,
        items as f64 / wall
    );
}

#[test]
#[ignore = "a benchmark"]
fn scan_rate_on_a_thousand_files() {
    let test = TestCatalog::new();
    for seed in 0..1000 {
        SyntheticRaw::seeded(seed).write(&test.path(&format!("{}/{seed}.dng", seed % 20)));
    }
    let (cpu, start) = (cpu_seconds(), Instant::now());
    let scan = test.scan();
    report("scan 1000 synthetic dng", scan.added, start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
    let (cpu, start) = (cpu_seconds(), Instant::now());
    let rescan = test.scan();
    report("rescan, nothing changed", rescan.unchanged, start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
}

#[test]
#[ignore = "a benchmark"]
fn grid_thumbnail_rate_by_thread_count() {
    let samples = sample_files(&samples_dir().expect("UNLIGHT_SAMPLES"));
    let metadata: Vec<_> = samples
        .iter()
        .enumerate()
        .map(|(index, path)| (path.clone(), Fingerprint([index as u8; 16])))
        .collect();
    for threads in [1, 3, 8, 16] {
        let cache_dir = tempfile::tempdir().unwrap();
        let cache = PreviewCache::open(cache_dir.path(), 1 << 30).unwrap();
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        let (cpu, start) = (cpu_seconds(), Instant::now());
        let made: usize = pool.install(|| {
            metadata
                .par_iter()
                .filter(|(path, fingerprint)| {
                    let source = PreviewSource { fingerprint: *fingerprint, path, orientation: 0 };
                    cache.get(&source, PreviewSize::Grid).is_ok()
                })
                .count()
        });
        report(&format!("grid thumbnails, {threads:2} threads"), made, start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
    }
}
