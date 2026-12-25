//! The whole path from raw files to finished, tagged images on disk.

use anyhow::{Context, Result, anyhow, bail};
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
use unlight_deliver::{Batch, Event, Extras, Job, Summary, Timings};
use unlight_output::ExportPreset;
use unlight_recipe::Recipe;

pub struct Options {
    pub timings: bool,
    pub serial: bool,
    pub gpu_workers: usize,
}

/// The presets saved by the app's export dialog, if it has been used.
fn saved_presets() -> Vec<ExportPreset> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")));
    base.and_then(|base| std::fs::read(base.join("unlight/export.json")).ok())
        .map(|bytes| unlight_output::user_presets(&bytes))
        .unwrap_or_default()
}

/// The built-in presets, then the user's own.
fn all_presets() -> Vec<ExportPreset> {
    let mut presets = ExportPreset::builtin();
    presets.extend(saved_presets());
    presets
}

pub fn list_presets() {
    for preset in all_presets() {
        println!("{}", preset.name);
    }
}

fn job(file: &Path, recipe: &Recipe, index: usize) -> Job {
    Job {
        name: file.display().to_string(),
        path: file.to_owned(),
        recipe: recipe.clone(),
        orientation: recipe.orientation,
        rating: 0,
        problem: None,
        sequence: index as u32 + 1,
        extras: Extras::default(),
        original: None,
    }
}

fn report(event: Event) {
    match event {
        Event::Finished { path: Some(path), skipped: false, .. } => println!("{}", path.display()),
        Event::Finished { .. } | Event::Started { .. } => {}
        Event::Failed { name, message, .. } => eprintln!("{name}: {message}"),
    }
}

fn seconds(duration: Duration) -> String {
    format!("{:7.2} s", duration.as_secs_f64())
}

fn print_timings(timings: &Timings) {
    let rows = [
        ("decode", timings.decode),
        ("device, upload, pyramid", timings.open),
        ("demosaic and repairs", timings.prepare),
        ("tiles", timings.tiles),
        ("orient, resize, encode", timings.encode),
        ("publish", timings.publish),
    ];
    println!("stage totals, summed over photos and threads:");
    for (name, duration) in rows {
        println!("  {name:<26}{}", seconds(duration));
    }
}

fn print_summary(summary: &Summary, options: &Options) {
    let done = summary.written + summary.skipped;
    let each = if done > 0 { summary.elapsed.as_secs_f64() / done as f64 } else { 0.0 };
    println!(
        "{} written, {} skipped, {} failed in {:.2} s ({each:.2} s per photo)",
        summary.written,
        summary.skipped,
        summary.failed,
        summary.elapsed.as_secs_f64()
    );
    if summary.device_losses > 0 {
        println!("{} device losses recovered", summary.device_losses);
    }
    if options.timings && !options.serial {
        print_timings(&summary.timings);
    }
}

pub fn run(files: &[impl AsRef<Path>], directory: &Path, preset: &str, recipe: &Recipe, options: &Options) -> Result<()> {
    let presets = all_presets();
    let settings = &presets
        .iter()
        .find(|candidate| candidate.name.eq_ignore_ascii_case(preset))
        .ok_or_else(|| anyhow!("no preset named {preset:?}, see --list-presets"))?
        .settings;
    std::fs::create_dir_all(directory)
        .with_context(|| format!("creating {}", directory.display()))?;

    let jobs: Vec<Job> = files.iter().enumerate().map(|(index, file)| job(file.as_ref(), recipe, index)).collect();
    let mut batch = Batch::new(jobs, settings, directory);
    batch.gpu_workers = options.gpu_workers;
    let cancel = AtomicBool::new(false);
    let summary = if options.serial {
        unlight_deliver::run_serial(&batch, &cancel, &report)
    } else {
        unlight_deliver::run(&batch, &cancel, &report)
    };
    print_summary(&summary, options);
    if summary.failed > 0 {
        bail!("{} of {} photos failed", summary.failed, files.len());
    }
    Ok(())
}

