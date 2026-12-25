//! Times a raw decode per sample, as wall time, CPU time and a hash of what came out, so a
//! change can be checked for identical output and for how well it uses the cores, which
//! holds up under load where wall time doesn't. Needs the real raws, so it only runs when asked:
//!
//! `UNLIGHT_SAMPLES=... cargo test --release -p unlight-raw --test decode_time -- --ignored --nocapture`
//!
//! Run it again with `OMP_NUM_THREADS=1 RAYON_NUM_THREADS=1` for the single-thread baseline.

use std::{
    collections::hash_map::DefaultHasher,
    env, fs,
    hash::{Hash, Hasher},
    time::Instant,
};

/// User plus system CPU seconds of the whole process, from the kernel's 100 Hz counters.
fn cpu_seconds() -> f64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split_whitespace().collect();
    let ticks = |index: usize| fields[index].parse::<f64>().unwrap();
    (ticks(11) + ticks(12)) / 100.0
}

#[test]
#[ignore = "needs the real raws"]
fn decode_time_per_sample() {
    let dir = env::var("UNLIGHT_SAMPLES").expect("UNLIGHT_SAMPLES");
    let mut paths: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths.iter().filter(|p| p.is_file()) {
        let mut runs = Vec::new();
        let mut summary = String::new();
        for _ in 0..3 {
            let (cpu, start) = (cpu_seconds(), Instant::now());
            match unlight_raw::load(path) {
                Ok(raw) => {
                    let mut hasher = DefaultHasher::new();
                    raw.samples.hash(&mut hasher);
                    (raw.white.to_bits(), raw.width, raw.height).hash(&mut hasher);
                    summary = format!("{}x{} hash {:016x}", raw.width, raw.height, hasher.finish());
                    let (wall, cpu) = (start.elapsed().as_secs_f64(), cpu_seconds() - cpu);
                    runs.push((wall, cpu));
                }
                Err(error) => {
                    summary = format!("error: {error}");
                    break;
                }
            }
        }
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (wall, cpu) = runs.get(runs.len() / 2).copied().unwrap_or_default();
        println!(
            "{:<26} {summary:<44} wall {:7.0} ms  cpu {:7.0} ms  cpu/wall {:4.2}",
            path.file_name().unwrap().to_string_lossy(),
            wall * 1000.0,
            cpu * 1000.0,
            cpu / wall.max(1e-9),
        );
    }
}
