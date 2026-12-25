//! The export dialog's choices and the queue of exports behind it. The work happens on a
//! worker in `crate::export`; this is what the dialog, the top bar and the toast show.

use crate::{
    export_checks::{self, FolderProbe, Notice},
    export_plan::{ExportPlan, Place, expand_home},
    export_prefs::{ExportConfig, ExportPrefs, Preset},
};
use std::{collections::BTreeSet, path::PathBuf};
use unlight_catalog::VariantId;
use unlight_output::ExportSettings;

/// How long to wait after the folder field changes before looking at the disk again.
const PROBE_DELAY: f64 = 0.35;
/// How long the finished toast stays.
pub const TOAST_SECONDS: f64 = 12.0;
const FINISHED_RUNS_KEPT: usize = 6;

/// "40 s", "3 min", "1 h 20 min": coarse on purpose, since the estimate is.
pub fn describe_wait(seconds: f64) -> String {
    let seconds = seconds.max(0.0).round() as u64;
    match seconds {
        0..=4 => "a few seconds".to_owned(),
        5..=59 => format!("{} s", (seconds + 2) / 5 * 5),
        60..=3599 => format!("{} min", (seconds + 30) / 60),
        _ => format!("{} h {} min", seconds / 3600, (seconds % 3600 + 30) / 60 % 60),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameEdit {
    Save,
    Rename,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingName {
    pub kind: NameEdit,
    pub text: String,
}

/// The export dialog's choices.
pub struct ExportForm {
    pub presets: Vec<Preset>,
    /// The preset the settings were last loaded from.
    pub selected: Option<usize>,
    /// Presets to export with as well as the current settings.
    pub ticked: BTreeSet<usize>,
    pub config: ExportConfig,
    pub name: Option<PendingName>,
    /// Which settings sections are open.
    pub open: [bool; 7],
    probe: Option<(PathBuf, FolderProbe)>,
    pending: Option<PathBuf>,
    changed_at: f64,
}

/// Whether two configs differ in anything a preset holds. The folder doesn't count when the
/// preset leaves it blank, since built-in presets all do.
fn same_as_preset(config: &ExportConfig, preset: &ExportConfig) -> bool {
    if preset.location.folder.is_empty() {
        let mut location = preset.location.clone();
        location.folder.clone_from(&config.location.folder);
        location.place = config.location.place;
        ExportConfig { location, ..preset.clone() } == *config
    } else {
        preset == config
    }
}

/// What a pass over the photos is called, and how it exports.
pub type Pass = (String, ExportConfig);

impl ExportForm {
    pub fn new(prefs: &ExportPrefs) -> Self {
        let presets = prefs.presets();
        let config = prefs.last.clone();
        let selected = presets.iter().position(|preset| same_as_preset(&config, &preset.config));
        Self {
            presets,
            selected,
            ticked: BTreeSet::new(),
            config,
            name: None,
            open: [true, true, true, false, false, false, false],
            probe: None,
            pending: None,
            changed_at: f64::NEG_INFINITY,
        }
    }

    /// Takes a preset's settings, keeping the folder it doesn't name.
    pub fn choose_preset(&mut self, index: usize) {
        let Some(preset) = self.presets.get(index) else {
            return;
        };
        let mut config = preset.config.clone();
        if config.location.folder.is_empty() {
            config.location.folder.clone_from(&self.config.location.folder);
            config.location.place = self.config.location.place;
        }
        self.config = config;
        self.selected = Some(index);
        self.ticked.remove(&index);
    }

    pub fn selected_preset(&self) -> Option<&Preset> {
        self.selected.and_then(|index| self.presets.get(index))
    }

    /// Whether the settings have moved away from the preset they came from.
    pub fn modified(&self) -> bool {
        self.selected_preset()
            .is_none_or(|preset| !same_as_preset(&self.config, &preset.config))
    }

    /// Swaps in a fresh preset list after a save, rename or delete, keeping what's ticked by
    /// name.
    pub fn reload_presets(&mut self, prefs: &ExportPrefs, select: Option<&str>) {
        let ticked: Vec<String> = self
            .ticked
            .iter()
            .filter_map(|index| self.presets.get(*index).map(|preset| preset.name.clone()))
            .collect();
        let selected = select
            .map(str::to_owned)
            .or_else(|| self.selected_preset().map(|preset| preset.name.clone()));
        self.presets = prefs.presets();
        let find = |name: &str| self.presets.iter().position(|preset| preset.name == name);
        self.selected = selected.as_deref().and_then(find);
        self.ticked = ticked.iter().filter_map(|name| find(name)).collect();
    }

    /// The runs Export would start: the current settings, then each ticked preset, which
    /// borrows the current folder when it names none.
    pub fn passes(&self) -> Vec<Pass> {
        let current_name = self
            .selected_preset()
            .map_or_else(|| "Current settings".to_owned(), |preset| preset.name.clone());
        let mut passes = vec![(current_name, self.config.clone())];
        for index in &self.ticked {
            let Some(preset) = self.presets.get(*index) else {
                continue;
            };
            if Some(*index) == self.selected {
                continue;
            }
            passes.push((preset.name.clone(), with_folder_of(&preset.config, &self.config)));
        }
        passes
    }

    /// Everything wrong with the passes, for the footer.
    pub fn notices(&self, count: usize, source: Option<[u32; 2]>) -> Vec<Notice> {
        let probe = self.probe.as_ref().map(|(_, probe)| probe);
        let mut all = export_checks::notices(&self.config, count, source, probe);
        for (name, config) in self.passes().into_iter().skip(1) {
            for mut notice in export_checks::notices(&config, count, source, probe) {
                notice.text = format!("{name}: {}", notice.text);
                all.push(notice);
            }
        }
        all
    }

    /// Looks at the chosen folder again if it changed, once typing has paused.
    /// Returns whether a look is still waiting, so the caller keeps repainting.
    pub fn refresh_probe(&mut self, now: f64) -> bool {
        let wanted = export_checks::fixed_folder(&self.config.plan());
        if self.probe.as_ref().map(|(path, _)| path) == wanted.as_ref() {
            self.pending = None;
            return false;
        }
        let Some(path) = wanted else {
            self.probe = None;
            self.pending = None;
            return false;
        };
        if self.pending.as_ref() != Some(&path) {
            self.changed_at = if self.probe.is_none() { f64::NEG_INFINITY } else { now };
            self.pending = Some(path.clone());
        }
        if now - self.changed_at < PROBE_DELAY {
            return true;
        }
        let probe = export_checks::probe_folder(&path);
        self.probe = Some((path, probe));
        self.pending = None;
        false
    }

    /// Forgets what was learned about the folder, after a browse or a recent folder is picked.
    pub fn probe_now(&mut self) {
        self.probe = None;
        self.pending = None;
    }
}

fn with_folder_of(preset: &ExportConfig, current: &ExportConfig) -> ExportConfig {
    let mut config = preset.clone();
    if config.location.folder.is_empty() && config.location.place == Place::Chosen {
        config.location = current.location.clone();
    }
    config
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportFailure {
    pub name: String,
    pub message: String,
    /// The photo that failed, so it can be tried again.
    pub variant: Option<VariantId>,
}

/// One pass over a set of photos, waiting, under way or finished.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportRun {
    pub id: u64,
    pub label: String,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
    pub current: String,
    pub failures: Vec<ExportFailure>,
    pub started: bool,
    pub finished: bool,
    pub cancelled: bool,
    pub started_at: Option<f64>,
    /// Where to look for the result.
    pub directory: Option<PathBuf>,
    pub open_after: bool,
    /// Its failures have been queued again.
    pub retried: bool,
}

impl ExportRun {
    pub fn summary(&self) -> String {
        let written = self.done.saturating_sub(self.skipped + self.failures.len());
        let mut text = format!("{written} of {} exported", self.total);
        if self.skipped > 0 {
            text.push_str(&format!(", {} skipped", self.skipped));
        }
        if !self.failures.is_empty() {
            text.push_str(&format!(", {} failed", self.failures.len()));
        }
        if self.cancelled {
            text.push_str(", cancelled");
        }
        text
    }

    pub fn is_active(&self) -> bool {
        !self.finished
    }

    pub fn fraction(&self) -> f32 {
        self.done as f32 / self.total.max(1) as f32
    }

    /// Seconds to go at the pace so far, once there's a pace to go by.
    pub fn seconds_left(&self, now: f64) -> Option<f64> {
        let started = self.started_at?;
        if self.done == 0 || self.finished {
            return None;
        }
        let per_file = (now - started).max(0.0) / self.done as f64;
        Some(per_file * self.total.saturating_sub(self.done) as f64)
    }
}

/// What one run needs to start.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRequest {
    pub run: u64,
    pub variants: Vec<VariantId>,
    pub settings: ExportSettings,
    pub plan: ExportPlan,
}

#[derive(Default)]
pub struct ExportQueue {
    pub runs: Vec<ExportRun>,
    /// Handed to the app, which owns the worker.
    pub requests: Vec<ExportRequest>,
    /// The progress popover under the top bar.
    pub panel_open: bool,
    /// The run to announce, and when to stop.
    pub toast: Option<(u64, f64)>,
    next_id: u64,
}

impl ExportQueue {
    pub fn enqueue(&mut self, label: String, variants: Vec<VariantId>, config: &ExportConfig) -> u64 {
        self.enqueue_with(label, variants, config.settings.clone(), config.plan())
    }

    pub fn enqueue_with(&mut self, label: String, variants: Vec<VariantId>, settings: ExportSettings, plan: ExportPlan) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.runs.push(ExportRun {
            id,
            label,
            total: variants.len(),
            open_after: plan.location.open_after,
            ..ExportRun::default()
        });
        self.requests.push(ExportRequest { run: id, variants, settings, plan });
        id
    }

    pub fn run(&self, id: u64) -> Option<&ExportRun> {
        self.runs.iter().find(|run| run.id == id)
    }

    pub fn run_mut(&mut self, id: u64) -> Option<&mut ExportRun> {
        self.runs.iter_mut().find(|run| run.id == id)
    }

    /// The run being worked on now.
    pub fn current(&self) -> Option<&ExportRun> {
        self.runs.iter().find(|run| run.started && !run.finished)
    }

    pub fn is_busy(&self) -> bool {
        self.runs.iter().any(ExportRun::is_active)
    }

    pub fn waiting(&self) -> usize {
        self.runs.iter().filter(|run| !run.started && !run.finished).count()
    }

    /// Files still to do across the running export and everything waiting.
    pub fn files_left(&self) -> usize {
        self.runs
            .iter()
            .filter(|run| run.is_active())
            .map(|run| run.total.saturating_sub(run.done))
            .sum()
    }

    /// Seconds until everything queued is done, at the pace of the run in progress.
    pub fn seconds_left(&self, now: f64) -> Option<f64> {
        let current = self.current()?;
        let started = current.started_at?;
        if current.done == 0 {
            return None;
        }
        let per_file = (now - started).max(0.0) / current.done as f64;
        Some(per_file * self.files_left() as f64)
    }

    /// Drops the oldest finished runs, so the list doesn't grow for ever.
    pub fn tidy(&mut self) {
        let finished = self.runs.iter().filter(|run| run.finished).count();
        let mut surplus = finished.saturating_sub(FINISHED_RUNS_KEPT);
        self.runs.retain(|run| {
            let drop_it = run.finished && surplus > 0;
            if drop_it {
                surplus -= 1;
            }
            !drop_it
        });
    }

    /// Marks every run that was waiting or under way as cancelled. For a state handed to a new
    /// window after the GPU was lost: the worker went with the old one.
    pub fn abandon_unfinished(&mut self) {
        self.requests.clear();
        for run in self.runs.iter_mut().filter(|run| run.is_active()) {
            run.finished = true;
            run.cancelled = true;
        }
    }

    pub fn clear_finished(&mut self) {
        self.runs.retain(ExportRun::is_active);
        self.toast = None;
    }

    /// The folder to open for a run: the one the worker used, or the chosen one.
    pub fn folder_of(run: &ExportRun, plan: Option<&ExportPlan>) -> Option<PathBuf> {
        run.directory.clone().or_else(|| {
            plan.filter(|plan| plan.location.place == Place::Chosen)
                .map(|plan| expand_home(&plan.location.folder))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_prefs::builtin_presets;

    fn prefs() -> ExportPrefs {
        let mut prefs = ExportPrefs::default();
        prefs.last.location.folder = "/out".into();
        prefs
    }

    #[test]
    fn the_form_opens_on_the_last_settings_and_finds_their_preset() {
        let mut prefs = prefs();
        prefs.last.settings = builtin_presets()[1].config.settings.clone();
        let form = ExportForm::new(&prefs);
        assert_eq!(form.config.location.folder, "/out");
        assert_eq!(form.selected_preset().map(|preset| preset.name.as_str()), Some("Web JPEG"));
        assert!(!form.modified());
    }

    #[test]
    fn editing_marks_a_preset_modified_and_an_unknown_start_is_custom() {
        let mut form = ExportForm::new(&prefs());
        form.choose_preset(1);
        assert!(!form.modified());
        form.config.settings.filename_template = "{name}_x".into();
        assert!(form.modified());
        form.config.settings = ExportSettings { ppi: Some(72), ..ExportSettings::default() };
        form.selected = None;
        assert!(form.modified());
    }

    #[test]
    fn choosing_a_preset_keeps_the_folder_it_does_not_name() {
        let mut form = ExportForm::new(&prefs());
        form.choose_preset(3);
        assert_eq!(form.config.settings, form.presets[3].config.settings);
        assert_eq!(form.config.location.folder, "/out");
    }

    #[test]
    fn a_preset_that_names_a_folder_brings_it() {
        let mut prefs = prefs();
        prefs.add_preset("Client", ExportConfig {
            location: crate::export_plan::Location { folder: "/clients".into(), ..Default::default() },
            ..ExportConfig::default()
        });
        let mut form = ExportForm::new(&prefs);
        let index = form.presets.iter().position(|preset| preset.name == "Client").unwrap();
        form.choose_preset(index);
        assert_eq!(form.config.location.folder, "/clients");
    }

    #[test]
    fn ticked_presets_become_extra_passes_with_the_current_folder() {
        let mut form = ExportForm::new(&prefs());
        form.choose_preset(0);
        form.ticked.extend([1, 2]);
        let passes = form.passes();
        let names: Vec<&str> = passes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Full-size JPEG", "Web JPEG", "Web AVIF"]);
        assert!(passes.iter().all(|(_, config)| config.location.folder == "/out"));
        assert_ne!(passes[0].1.settings, passes[1].1.settings);
    }

    #[test]
    fn choosing_a_preset_unticks_it() {
        let mut form = ExportForm::new(&prefs());
        form.ticked.insert(2);
        form.choose_preset(2);
        assert!(form.ticked.is_empty());
        assert_eq!(form.passes().len(), 1);
    }

    #[test]
    fn ticks_follow_their_presets_across_a_reload() {
        let mut prefs = prefs();
        let mut form = ExportForm::new(&prefs);
        form.ticked.insert(1);
        let name = prefs.add_preset("Mine", ExportConfig::default());
        form.reload_presets(&prefs, Some(&name));
        assert_eq!(form.ticked.iter().copied().collect::<Vec<_>>(), [1]);
        assert_eq!(form.selected_preset().unwrap().name, "Mine");
    }

    #[test]
    fn the_queue_counts_what_is_left_and_estimates_the_time() {
        let mut queue = ExportQueue::default();
        let config = ExportConfig::default();
        let first = queue.enqueue("a".into(), vec![VariantId(1); 4], &config);
        queue.enqueue("b".into(), vec![VariantId(1); 2], &config);
        assert_eq!(queue.waiting(), 2);
        assert!(queue.current().is_none());
        let run = queue.run_mut(first).unwrap();
        run.started = true;
        run.started_at = Some(10.0);
        run.done = 2;
        assert_eq!(queue.waiting(), 1);
        assert_eq!(queue.files_left(), 4);
        assert_eq!(queue.seconds_left(14.0), Some(8.0));
        assert_eq!(queue.run(first).unwrap().seconds_left(14.0), Some(4.0));
        assert_eq!(queue.requests.len(), 2);
    }

    #[test]
    fn no_estimate_before_the_first_file_finishes() {
        let mut queue = ExportQueue::default();
        let id = queue.enqueue("a".into(), vec![VariantId(1); 4], &ExportConfig::default());
        let run = queue.run_mut(id).unwrap();
        run.started = true;
        run.started_at = Some(0.0);
        assert_eq!(queue.seconds_left(5.0), None);
    }

    #[test]
    fn runs_cut_short_by_a_lost_device_are_closed_as_cancelled() {
        let mut queue = ExportQueue::default();
        let running = queue.enqueue("a".into(), vec![VariantId(1)], &ExportConfig::default());
        queue.run_mut(running).unwrap().started = true;
        queue.enqueue("b".into(), vec![VariantId(2)], &ExportConfig::default());
        queue.abandon_unfinished();
        assert!(!queue.is_busy());
        assert!(queue.requests.is_empty());
        assert!(queue.runs.iter().all(|run| run.finished && run.cancelled));
    }

    #[test]
    fn only_the_newest_finished_runs_are_kept() {
        let mut queue = ExportQueue::default();
        for number in 0..10 {
            let id = queue.enqueue(format!("run {number}"), vec![], &ExportConfig::default());
            queue.run_mut(id).unwrap().finished = true;
        }
        let live = queue.enqueue("live".into(), vec![], &ExportConfig::default());
        queue.tidy();
        assert_eq!(queue.runs.len(), FINISHED_RUNS_KEPT + 1);
        assert!(queue.run(live).is_some());
        assert_eq!(queue.runs[0].label, "run 4");
        queue.clear_finished();
        assert_eq!(queue.runs.len(), 1);
    }

    #[test]
    fn waits_are_described_coarsely() {
        assert_eq!(describe_wait(2.0), "a few seconds");
        assert_eq!(describe_wait(42.0), "40 s");
        assert_eq!(describe_wait(59.0), "60 s");
        assert_eq!(describe_wait(95.0), "2 min");
        assert_eq!(describe_wait(3_900.0), "1 h 5 min");
        assert_eq!(describe_wait(-3.0), "a few seconds");
    }

    #[test]
    fn the_summary_separates_failures_from_files_written() {
        let run = ExportRun {
            total: 4,
            done: 4,
            skipped: 1,
            failures: vec![ExportFailure::default()],
            ..ExportRun::default()
        };
        assert_eq!(run.summary(), "2 of 4 exported, 1 skipped, 1 failed");
    }

    #[test]
    fn the_folder_is_probed_after_a_pause_in_typing() {
        let directory = tempfile::tempdir().unwrap();
        let mut form = ExportForm::new(&prefs());
        form.config.location.folder = directory.path().display().to_string();
        assert!(form.refresh_probe(0.0) || form.probe.is_some());
        form.config.location.folder = directory.path().join("sub").display().to_string();
        let waiting = form.refresh_probe(0.1);
        assert!(waiting, "a change right after a look waits");
        assert!(!form.refresh_probe(1.0));
        let (_, probe) = form.probe.as_ref().unwrap();
        assert!(!probe.exists && probe.writable);
        form.config.location.place = Place::SameAsOriginal;
        assert!(!form.refresh_probe(2.0));
    }
}
