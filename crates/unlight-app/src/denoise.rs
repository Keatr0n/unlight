//! AI Denoise on workers. A job reads a photo's demosaiced scene on a device of its own, has
//! the AI worker clean it, and writes the result beside the original as `<name>-Denoised.ulr`,
//! the same kind of file Photo Merge makes. The editor stays usable throughout.

use crate::{
    state::{
        AppState, Dialog,
        denoise::{Preview, PreviewImages, Quality},
        write::Write,
    },
    wake::Wake,
};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use unlight_ai::{
    DenoiseOptions, Denoised, LinearImage, Manifest, MaskStore, Model, ModelStatus, ModelStore,
    Network, Progress, RestorationSpec, Ticket, Worker, exposure_gain, preview_size, tile_count,
};
use unlight_catalog::VariantId;
use unlight_engine::read_scene;
use unlight_merge::{Image, denoised, denoised_path, render_srgb8, write_merged};
use unlight_raw::RawImage;
use unlight_recipe::Recipe;

const FAST_MODEL: &str = "nafnet-sidd-fast";
const BEST_MODEL: &str = "nafnet-sidd";
/// Reading the photo, demosaicing it on the GPU and writing the result, on top of the network.
const OVERHEAD_SECONDS: f32 = 15.0;
/// How much slower a tile gets once the processor has warmed up, against the short sample the
/// estimate is measured from. On a Ryzen AI 9 HX 370 a 24 MP photo took Best 2.6 s a tile where
/// the sample took 1.7. Fast finishes too soon to slow down.
const BEST_SUSTAINED: f32 = 1.5;
const POLL: Duration = Duration::from_millis(40);

pub fn model_name(quality: Quality) -> &'static str {
    match quality {
        Quality::Fast => FAST_MODEL,
        Quality::Best => BEST_MODEL,
    }
}

/// What the dialog should offer for a quality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelState {
    Ready,
    /// Not downloaded. The prompt carries its size and licence.
    Missing {
        prompt: String,
    },
    Downloading(Progress),
    Unavailable,
}

struct Services {
    manifest: Manifest,
    models: ModelStore,
    worker: Worker,
}

impl Services {
    fn new(models: ModelStore, masks: MaskStore, wake: Wake) -> unlight_ai::Result<Self> {
        let worker = Worker::new(models.clone(), masks, move || wake.wake());
        Ok(Self {
            manifest: Manifest::bundled()?,
            models,
            worker,
        })
    }

    fn model(&self, quality: Quality) -> Option<&Model> {
        self.manifest.find(model_name(quality)).ok()
    }
}

/// One photo to denoise.
#[derive(Clone, Debug)]
pub struct Job {
    pub variant: VariantId,
    pub path: PathBuf,
    pub quality: Quality,
    /// From 0 to 1.
    pub strength: f32,
}

#[derive(Debug)]
enum Outcome {
    Finished(PathBuf),
    Cancelled,
    Failed(String),
}

/// How far through its photo the running job is, in millionths.
#[derive(Default)]
struct Meter(AtomicU64);

impl Meter {
    fn set(&self, progress: Progress) {
        let share = progress.done as f64 / progress.total.max(1) as f64;
        self.0.store((share * 1e6) as u64, Ordering::Relaxed);
    }

    fn get(&self) -> f32 {
        self.0.load(Ordering::Relaxed) as f32 / 1e6
    }
}

struct Running {
    job: Job,
    meter: Arc<Meter>,
    cancel: Arc<AtomicBool>,
    outcome: Receiver<Outcome>,
    thread: Option<JoinHandle<()>>,
}

struct PreviewRun {
    quality: Quality,
    cancel: Arc<AtomicBool>,
    outcome: Receiver<Result<PreviewImages, String>>,
}

/// What `poll` found.
#[derive(Debug, PartialEq)]
pub enum Event {
    PreviewReady(Quality, PreviewImages),
    PreviewFailed(Quality, String),
    /// The file is written. The catalog doesn't have it yet.
    Finished {
        source: VariantId,
        path: PathBuf,
    },
    Failed {
        name: String,
        message: String,
    },
    /// The last job ended, however it ended.
    Drained,
}

#[derive(Default)]
pub struct Denoiser {
    wake: Wake,
    services: Option<Services>,
    queue: VecDeque<Job>,
    running: Option<Running>,
    preview: Option<PreviewRun>,
    download: Option<(Quality, Ticket<PathBuf>)>,
    serial: u64,
    unavailable: Option<String>,
    /// The last thing that went wrong with the models, for the dialog to show.
    pub message: Option<String>,
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_cancelled(error: &unlight_ai::Error) -> bool {
    matches!(error, unlight_ai::Error::Cancelled)
}

/// Waits for a ticket, passing its progress on and stopping it if asked to.
fn wait<T>(ticket: &Ticket<T>, meter: &Meter, cancel: &AtomicBool) -> unlight_ai::Result<T> {
    let mut asked = false;
    loop {
        if let Some(result) = ticket.poll() {
            return result;
        }
        if cancel.load(Ordering::Relaxed) && !asked {
            ticket.cancel();
            asked = true;
        }
        meter.set(ticket.progress());
        thread::sleep(POLL);
    }
}

fn scene_of(raw: &RawImage) -> Result<LinearImage, String> {
    let pixels = read_scene(raw, &Recipe::default()).map_err(|error| error.to_string())?;
    Ok(LinearImage {
        width: raw.width,
        height: raw.height,
        pixels,
    })
}

fn rgb_image(image: &LinearImage) -> Image {
    Image {
        width: image.width as usize,
        height: image.height as usize,
        pixels: image
            .pixels
            .iter()
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect(),
    }
}

fn enhance(
    job: &Job,
    worker: &Worker,
    model: &Model,
    meter: &Meter,
    cancel: &AtomicBool,
) -> Outcome {
    let result = (|| -> Result<PathBuf, String> {
        let target = denoised_path(&job.path).ok_or("this photo has no name to build one from")?;
        ensure_writable(&target)?;
        let raw = unlight_raw::load(&job.path).map_err(|error| error.to_string())?;
        let scene = scene_of(&raw)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(unlight_ai::Error::Cancelled.to_string());
        }
        let options = DenoiseOptions {
            strength: job.strength,
            gain: None,
        };
        let cleaned = wait(&worker.denoise(model, scene, options), meter, cancel)
            .map_err(|error| error.to_string())?;
        let merged = denoised(&raw, rgb_image(&cleaned.image), &job.path);
        write_merged(&target, &merged)
            .map_err(|error| format!("couldn't write {}: {error}", name_of(&target)))?;
        Ok(target)
    })();
    match result {
        Ok(path) => Outcome::Finished(path),
        Err(_) if cancel.load(Ordering::Relaxed) => Outcome::Cancelled,
        Err(message) => Outcome::Failed(message),
    }
}

/// Finds out before the long work whether the result can be put where it belongs, so that a
/// read-only folder or a full disk is reported at once and not after minutes of denoising.
fn ensure_writable(target: &Path) -> Result<(), String> {
    let directory = target.parent().unwrap_or(Path::new("."));
    let probe = directory.join(format!(".unlight-denoise-probe-{}", std::process::id()));
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe);
    let _ = fs::remove_file(&probe);
    made.map(drop).map_err(|error| {
        format!(
            "can't write beside the photo, in {}: {error}. Move the photo to a folder you can write to",
            directory.display()
        )
    })
}

/// The region of the photo the preview shows: its middle, as much of it as the model's tiles
/// make worth timing.
fn preview_region(spec: &RestorationSpec, scene: &LinearImage) -> LinearImage {
    let [wanted_width, wanted_height] = preview_size(spec);
    let (width, height) = (
        wanted_width.min(scene.width),
        wanted_height.min(scene.height),
    );
    let (left, top) = ((scene.width - width) / 2, (scene.height - height) / 2);
    let pixels = (top..top + height)
        .flat_map(|row| {
            let start = (row * scene.width + left) as usize;
            scene.pixels[start..start + width as usize].iter().copied()
        })
        .collect();
    LinearImage {
        width,
        height,
        pixels,
    }
}

fn rgba(rgb: &[u8]) -> Vec<u8> {
    let (pixels, _) = rgb.as_chunks::<3>();
    pixels
        .iter()
        .flat_map(|[red, green, blue]| [*red, *green, *blue, 255])
        .collect()
}

fn preview_of(
    path: &Path,
    worker: &Worker,
    model: &Model,
    serial: u64,
    cancel: &AtomicBool,
) -> Result<PreviewImages, String> {
    let Network::Restoration(spec) = &model.network else {
        return Err(format!("{} can't denoise", model.name));
    };
    let raw = unlight_raw::load(path).map_err(|error| error.to_string())?;
    let scene = scene_of(&raw)?;
    let gain = exposure_gain(&scene);
    let region = preview_region(spec, &scene);
    drop(scene);
    let options = DenoiseOptions {
        strength: 1.0,
        gain: Some(gain),
    };
    let cleaned: Denoised = wait(
        &worker.denoise(model, region.clone(), options),
        &Meter::default(),
        cancel,
    )
    .map_err(|error| error.to_string())?;
    let toned =
        |image: &LinearImage| rgba(&render_srgb8(&denoised(&raw, rgb_image(image), path), gain));
    Ok(PreviewImages {
        width: region.width,
        height: region.height,
        before: toned(&region),
        after: toned(&cleaned.image),
        seconds_per_tile: cleaned.run_time.as_secs_f32() / cleaned.tiles.max(1) as f32,
        serial,
    })
}

impl Denoiser {
    /// A denoiser whose tools can't be set up, for `reason`. Every job it is given fails.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        let mut denoiser = Self::default();
        denoiser.set_unavailable(reason.into());
        denoiser
    }

    fn set_unavailable(&mut self, reason: String) {
        self.unavailable = Some(reason.clone());
        self.message = Some(reason);
    }

    /// Uses these stores instead of the default ones.
    pub fn with_stores(models: ModelStore, masks: MaskStore) -> unlight_ai::Result<Self> {
        let mut denoiser = Self::default();
        denoiser.services = Some(Services::new(models, masks, denoiser.wake.clone())?);
        Ok(denoiser)
    }

    /// What to call when a worker has news, so that the window redraws.
    pub fn wake(&self) -> &Wake {
        &self.wake
    }

    fn services(&mut self) -> Option<&Services> {
        if self.services.is_none() && self.unavailable.is_none() {
            let wake = self.wake.clone();
            let opened = ModelStore::open_default().and_then(|models| {
                MaskStore::open_default().and_then(|masks| Services::new(models, masks, wake))
            });
            match opened {
                Ok(services) => self.services = Some(services),
                Err(error) => self.set_unavailable(error.to_string()),
            }
        }
        self.services.as_ref()
    }

    pub fn model_state(&mut self, quality: Quality) -> ModelState {
        if let Some((_, ticket)) = self
            .download
            .as_ref()
            .filter(|(active, _)| *active == quality)
        {
            return ModelState::Downloading(ticket.progress());
        }
        let Some(services) = self.services() else {
            return ModelState::Unavailable;
        };
        let Some(model) = services.model(quality) else {
            return ModelState::Unavailable;
        };
        match services.models.status(model) {
            ModelStatus::Ready => ModelState::Ready,
            _ => ModelState::Missing {
                prompt: model.consent_prompt(),
            },
        }
    }

    /// The user has seen the size and licence and said yes.
    pub fn download(&mut self, quality: Quality) {
        self.message = None;
        let Some(services) = self.services() else {
            return;
        };
        let Some(model) = services.model(quality) else {
            return;
        };
        let ticket = services.worker.download(model);
        self.download = Some((quality, ticket));
    }

    pub fn cancel_download(&mut self) {
        if let Some((_, ticket)) = &self.download {
            ticket.cancel();
        }
    }

    /// Seconds the network needs for this photo, from a measured tile.
    pub fn estimate(
        &mut self,
        quality: Quality,
        size: [u32; 2],
        seconds_per_tile: f32,
    ) -> Option<f32> {
        let model = self.services()?.model(quality)?;
        let Network::Restoration(spec) = &model.network else {
            return None;
        };
        let sustained = match quality {
            Quality::Fast => 1.0,
            Quality::Best => BEST_SUSTAINED,
        };
        Some(tile_count(spec, size[0], size[1]) as f32 * seconds_per_tile * sustained + OVERHEAD_SECONDS)
    }

    /// Starts timing and showing a region of this photo, unless that is already going.
    pub fn start_preview(&mut self, path: &Path, quality: Quality) {
        if self.preview.is_some() {
            return;
        }
        self.serial += 1;
        let serial = self.serial;
        let wake = self.wake.clone();
        let Some(services) = self.services() else {
            return;
        };
        let Some(model) = services.model(quality).cloned() else {
            return;
        };
        let worker = services.worker.clone();
        let (sender, outcome) = mpsc::channel();
        let path = path.to_owned();
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let started = thread::Builder::new()
            .name("unlight-denoise-preview".into())
            .spawn(move || {
                let _ = sender.send(preview_of(&path, &worker, &model, serial, &thread_cancel));
                wake.wake();
            });
        if started.is_ok() {
            self.preview = Some(PreviewRun {
                quality,
                cancel,
                outcome,
            });
        }
    }

    /// Whether a preview is being made for `quality`.
    pub fn previewing(&self, quality: Quality) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|run| run.quality == quality)
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some()
            || !self.queue.is_empty()
            || self.preview.is_some()
            || self.download.is_some()
    }

    /// Queues photos. They are done one at a time, in order.
    pub fn enqueue(&mut self, jobs: Vec<Job>) {
        self.queue.extend(jobs);
    }

    pub fn cancel(&mut self) {
        self.queue.clear();
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Starts queued jobs until one is running. A job that can't start has still ended, so it
    /// is reported as failed rather than lost.
    fn start_next(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while self.running.is_none() {
            let Some(job) = self.queue.pop_front() else {
                break;
            };
            match self.start(job.clone()) {
                Ok(running) => self.running = Some(running),
                Err(message) => events.push(Event::Failed {
                    name: name_of(&job.path),
                    message,
                }),
            }
        }
        events
    }

    fn start(&mut self, job: Job) -> Result<Running, String> {
        let wake = self.wake.clone();
        let Some(services) = self.services() else {
            return Err(self
                .unavailable
                .clone()
                .unwrap_or_else(|| "the AI tools aren't available".to_owned()));
        };
        let model = services
            .model(job.quality)
            .cloned()
            .ok_or("the model isn't in the manifest")?;
        let worker = services.worker.clone();
        let (meter, cancel) = (Arc::new(Meter::default()), Arc::new(AtomicBool::new(false)));
        let (sender, outcome) = mpsc::channel();
        let (thread_job, thread_meter, thread_cancel) =
            (job.clone(), Arc::clone(&meter), Arc::clone(&cancel));
        let thread = thread::Builder::new()
            .name("unlight-denoise".into())
            .spawn(move || {
                let _ = sender.send(enhance(
                    &thread_job,
                    &worker,
                    &model,
                    &thread_meter,
                    &thread_cancel,
                ));
                wake.wake();
            })
            .map_err(|error| format!("couldn't start a worker: {error}"))?;
        Ok(Running {
            job,
            meter,
            cancel,
            outcome,
            thread: Some(thread),
        })
    }

    pub fn progress(&self) -> Option<(String, f32)> {
        let running = self.running.as_ref()?;
        Some((name_of(&running.job.path), running.meter.get()))
    }

    /// Collects whatever has finished and starts what is next.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if let Some((_, ticket)) = &self.download
            && let Some(result) = ticket.poll()
        {
            self.download = None;
            if let Err(error) = result
                && !is_cancelled(&error)
            {
                self.message = Some(error.to_string());
            }
        }
        if let Some(run) = &self.preview
            && let Ok(result) = run.outcome.try_recv()
        {
            let quality = run.quality;
            self.preview = None;
            events.push(match result {
                Ok(images) => Event::PreviewReady(quality, images),
                Err(message) => Event::PreviewFailed(quality, message),
            });
        }
        let ended = self.collect_running(&mut events);
        let started = self.start_next();
        let unstartable = !started.is_empty();
        events.extend(started);
        if (ended || unstartable) && self.running.is_none() && self.queue.is_empty() {
            events.push(Event::Drained);
        }
        events
    }

    /// Takes the running job's outcome if it has one. A worker that vanished without saying
    /// anything, by panicking, is a failure like any other.
    fn collect_running(&mut self, events: &mut Vec<Event>) -> bool {
        let Some(running) = &mut self.running else {
            return false;
        };
        let outcome = match running.outcome.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                Outcome::Failed("the denoise worker stopped unexpectedly".to_owned())
            }
        };
        if let Some(thread) = running.thread.take() {
            let _ = thread.join();
        }
        let (name, source) = (name_of(&running.job.path), running.job.variant);
        self.running = None;
        match outcome {
            Outcome::Finished(path) => events.push(Event::Finished { source, path }),
            Outcome::Cancelled => {}
            Outcome::Failed(message) => events.push(Event::Failed { name, message }),
        }
        true
    }
}

/// How long closing the app waits for a job to notice it should stop.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Closing the app stops the job and takes away anything it was in the middle of writing.
impl Drop for Denoiser {
    fn drop(&mut self) {
        self.queue.clear();
        if let Some(run) = &self.preview {
            run.cancel.store(true, Ordering::Relaxed);
        }
        if let Some((_, ticket)) = &self.download {
            ticket.cancel();
        }
        let Some(mut running) = self.running.take() else {
            return;
        };
        running.cancel.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + STOP_GRACE;
        while let Some(thread) = &running.thread {
            if thread.is_finished() {
                let _ = running.thread.take().map(JoinHandle::join);
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(POLL);
        }
        if let Some(target) = denoised_path(&running.job.path) {
            let _ = fs::remove_file(unlight_raw::merged::temporary_path(&target));
        }
    }
}

/// Called each frame: moves finished work into the dialog's state and the catalog.
pub fn pump(state: &mut AppState) {
    for event in state.denoise.poll() {
        match event {
            Event::PreviewReady(quality, images) => {
                if let Some(form) = &mut state.denoise_form {
                    // A preview from before the quality was changed shows the wrong model.
                    form.preview = if form.quality == quality {
                        Preview::Ready(images)
                    } else {
                        Preview::None
                    };
                }
            }
            Event::PreviewFailed(quality, message) => {
                if let Some(form) = &mut state.denoise_form {
                    form.preview = if form.quality == quality {
                        Preview::Failed(message)
                    } else {
                        Preview::None
                    };
                }
            }
            Event::Finished { source, path } => finished_file(state, source, path),
            Event::Failed { name, message } => {
                state.report_error(format!("Denoising {name} failed: {message}"));
                if let Some(run) = &mut state.denoise_run {
                    run.done += 1;
                    run.fraction = 0.0;
                    run.failures.push(format!("{name}: {message}"));
                }
            }
            Event::Drained => {}
        }
    }
    if let Some(run) = &mut state.denoise_run
        && let Some((name, fraction)) = state.denoise.progress()
    {
        run.current = name;
        run.fraction = fraction;
    }
    end_run_when_over(state);
}

/// Hands a finished file to the catalog, with the source's recipe as it is now. The user is
/// only taken to it if they were sitting in the dialog waiting for this one photo.
fn finished_file(state: &mut AppState, source: VariantId, path: PathBuf) {
    let select = state.dialog == Some(Dialog::Denoise)
        && state.denoise_run.as_ref().is_some_and(|run| run.total == 1);
    if let Some(run) = &mut state.denoise_run {
        run.done += 1;
        run.fraction = 0.0;
    }
    if let Some(edit) = state.edits.get_mut(&source) {
        edit.commit();
        let mut writes = edit.take_writes();
        state.writes.append(&mut writes);
    }
    state.writes.push(Write::AddDenoised {
        path,
        source,
        select,
    });
}

/// Once every photo has ended: a clean run closes the dialog and says so. One with failures
/// stays, as a summary with the reasons, until the user has read it.
fn end_run_when_over(state: &mut AppState) {
    let idle = state.denoise.running.is_none() && state.denoise.queue.is_empty();
    let Some(run) = &mut state.denoise_run else {
        return;
    };
    if run.finished {
        // Dismissing the dialog is reading the summary.
        if state.dialog != Some(Dialog::Denoise) {
            state.denoise_run = None;
        }
        return;
    }
    if run.is_running() || !idle {
        return;
    }
    if run.cancelled {
        state.denoise_run = None;
        close_dialog(state);
        state.notify("Denoising cancelled");
    } else if run.failures.is_empty() {
        let total = run.total;
        state.denoise_run = None;
        close_dialog(state);
        if total > 1 {
            state.notify(format!("Denoised {total} photos"));
        }
    } else {
        run.finished = true;
        state.dialog = Some(Dialog::Denoise);
    }
}

fn close_dialog(state: &mut AppState) {
    if state.dialog == Some(Dialog::Denoise) {
        state.dialog = None;
    }
}

/// Stops the queue, and tells the dialog's run so.
pub fn cancel_run(state: &mut AppState) {
    state.denoise.cancel();
    if let Some(run) = &mut state.denoise_run {
        run.cancelled = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn job(name: &str) -> Job {
        Job {
            variant: VariantId(1),
            path: PathBuf::from(name),
            quality: Quality::Fast,
            strength: 1.0,
        }
    }

    #[test]
    fn jobs_that_cannot_start_end_as_failed_and_leave_nothing_queued() {
        let mut denoiser = Denoiser::unavailable("no models here");
        denoiser.enqueue(vec![job("/p/a.dng"), job("/p/b.dng")]);

        let events = denoiser.poll();

        let failed = events
            .iter()
            .filter(|event| matches!(event, Event::Failed { message, .. } if message == "no models here"))
            .count();
        assert_eq!(failed, 2, "{events:?}");
        assert!(events.contains(&Event::Drained));
        assert!(!denoiser.is_busy());
    }

    #[test]
    fn a_batch_where_nothing_could_start_ends_with_a_summary_of_why() {
        let mut state = AppState::default();
        state.denoise = Denoiser::unavailable("no models here");
        state.denoise.enqueue(vec![job("/p/a.dng"), job("/p/b.dng")]);
        state.denoise_run = Some(crate::state::denoise::DenoiseRun {
            total: 2,
            ..Default::default()
        });

        pump(&mut state);

        let run = state.denoise_run.as_ref().expect("kept for the user to read");
        assert!(run.finished);
        assert_eq!(run.failures.len(), 2);
        assert_eq!(state.dialog, Some(Dialog::Denoise));
        state.dialog = None;
        pump(&mut state);
        assert!(state.denoise_run.is_none(), "closing the dialog is reading it");
    }

    #[test]
    fn a_clean_run_closes_the_dialog_without_leaving_a_summary() {
        let mut state = AppState::default();
        state.denoise_run = Some(crate::state::denoise::DenoiseRun {
            total: 1,
            done: 1,
            ..Default::default()
        });
        state.dialog = Some(Dialog::Denoise);

        pump(&mut state);

        assert!(state.denoise_run.is_none());
        assert_eq!(state.dialog, None);
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_refused_by_name() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("a-Denoised.ulr");
        assert!(ensure_writable(&target).is_ok());

        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let refused = ensure_writable(&target);
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();

        let message = refused.unwrap_err();
        assert!(message.contains("can't write beside the photo"), "{message}");
        assert!(message.contains(&folder.path().display().to_string()), "{message}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0, "the probe is cleaned up");
    }
}
