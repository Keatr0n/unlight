//! The batch API: jobs in, events and a summary out. The scheduling is in `pipeline`; what is
//! done to each photo at each stage is here.

use crate::{
    Error,
    memory::{default_budget, photo_cost},
    metadata::image_metadata,
    orient,
    original::{self, Original, PendingCopy},
    pipeline::{self, Decoded, Limits, Work},
};
use std::{
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use unlight_engine::{EngineError, ExportEngine, ExportOptions, ExportedImage, export};
use unlight_output::{ExportSettings, Image, ImageMetadata, PendingImage, encode_image};
use unlight_raw::{Metadata, RawImage};
use unlight_recipe::{Orientation, Recipe};

/// One photo to deliver. Its place in the list is its `{seq}` number minus one.
#[derive(Clone, Debug)]
pub struct Job {
    /// What the photo is called in progress messages.
    pub name: String,
    pub path: PathBuf,
    /// What to render: the recipe with any switched-off panels already taken out.
    pub recipe: Recipe,
    /// The user's turn, on top of the camera's.
    pub orientation: Orientation,
    pub rating: u8,
    /// Set when the photo couldn't even be looked up. It fails with this text but keeps its
    /// place, so the numbering of the others doesn't move.
    pub problem: Option<String>,
    /// The number `{seq}` stands for.
    pub sequence: u32,
    pub extras: Extras,
    /// Set to export the raw file itself, with a sidecar, instead of rendering it.
    pub original: Option<Original>,
}

/// Text a plan adds to the metadata of every file it produces. Empty fields leave what the
/// camera recorded alone.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub custom_text: Option<String>,
    pub creator: Option<String>,
    pub copyright: Option<String>,
}

impl Extras {
    fn apply(&self, metadata: &mut ImageMetadata) {
        metadata.custom_text = self.custom_text.clone();
        if self.creator.is_some() {
            metadata.creator = self.creator.clone();
        }
        if self.copyright.is_some() {
            metadata.copyright = self.copyright.clone();
        }
    }
}

/// Where a photo's file goes, given what is known about it by then.
pub type Locate<'a> = &'a (dyn Fn(&Job, &ImageMetadata) -> Result<PathBuf, String> + Sync);

/// Looks at the folder, the name and the extension of a file about to take its name, when
/// every earlier photo already has its own. A replacement name makes it take the first free
/// number after that name.
pub type NameGuard<'a> = &'a (dyn Fn(&Path, &str, &str) -> Option<String> + Sync);

pub struct Batch<'a> {
    pub jobs: Vec<Job>,
    pub settings: &'a ExportSettings,
    /// Where files go unless `locate` says otherwise.
    pub directory: &'a Path,
    /// Chooses each photo's folder, once it is known what the photo is. It runs in an encode
    /// worker, so it may use the camera's metadata.
    pub locate: Option<Locate<'a>>,
    pub guard: Option<NameGuard<'a>>,
    /// Device recovery, precision, scheduling and mask data. The colour space comes from the
    /// settings.
    pub options: ExportOptions,
    /// Bytes that photos in flight may hold between them.
    pub memory_budget: usize,
    pub decoders: usize,
    /// Devices rendering at once. A second one fills the gaps where the first waits on the CPU.
    pub gpu_workers: usize,
    /// Bytes of GPU memory that photos being rendered may use between them.
    pub gpu_budget: usize,
    pub encoders: usize,
}

/// Fits two 24 MP photos on a card with 4 GiB, which the editor shares. A 61 MP photo alone
/// takes all of it.
const GPU_BUDGET: usize = 3 << 30;

impl<'a> Batch<'a> {
    pub fn new(jobs: Vec<Job>, settings: &'a ExportSettings, directory: &'a Path) -> Self {
        let cores = thread::available_parallelism().map_or(4, usize::from);
        Self {
            jobs,
            settings,
            directory,
            locate: None,
            guard: None,
            options: ExportOptions::default(),
            memory_budget: default_budget(),
            decoders: 2,
            gpu_workers: 2,
            gpu_budget: GPU_BUDGET,
            encoders: (cores / 3).clamp(2, 6),
        }
    }
}

/// Time spent in each stage, added up over photos. Stages overlap, so the sum exceeds the
/// wall clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub decode: Duration,
    pub open: Duration,
    pub prepare: Duration,
    pub tiles: Duration,
    /// Orienting, resizing, sharpening and encoding into a temporary file.
    pub encode: Duration,
    /// Taking the final name.
    pub publish: Duration,
}

impl Timings {
    pub(crate) fn add(&mut self, other: &Timings) {
        self.decode += other.decode;
        self.open += other.open;
        self.prepare += other.prepare;
        self.tiles += other.tiles;
        self.encode += other.encode;
        self.publish += other.publish;
    }
}

#[derive(Debug)]
pub enum Event {
    /// The GPU has begun on this photo.
    Started { index: usize, name: String },
    /// `path` is the file written, or for a skipped photo the one that was already there.
    Finished { index: usize, path: Option<PathBuf>, skipped: bool, device_losses: u32, timings: Timings },
    Failed { index: usize, name: String, message: String },
}

#[derive(Debug, Default)]
pub struct Summary {
    pub written: usize,
    pub skipped: usize,
    pub failed: usize,
    pub device_losses: u32,
    pub cancelled: bool,
    pub elapsed: Duration,
    pub timings: Timings,
}

fn output_size(raw: &RawImage, recipe: &Recipe) -> [u32; 2] {
    let crop = &recipe.crop;
    let side = |span: f32, full: u32| ((span * full as f32).round() as u32).max(1);
    [side(crop.right - crop.left, raw.width), side(crop.bottom - crop.top, raw.height)]
}

fn export_options(options: &ExportOptions, settings: &ExportSettings) -> ExportOptions {
    ExportOptions { output_space: settings.color_space, ..*options }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_else(|| "a worker panicked".into())
}

fn guarded<T>(work: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|payload| Err(Error::Internal(panic_text(payload.as_ref()))))
}

/// A rendered photo with what the encoder needs from the raw file it came from, or the mark of
/// a photo that is exported as itself.
enum Developed {
    Rendered { image: Box<ExportedImage>, metadata: Box<Metadata>, camera_orientation: i32 },
    Original,
}

/// A finished file with no name yet.
enum Staged {
    Image(PendingImage),
    Copy(PendingCopy),
}

struct RealWork<'a> {
    batch: &'a Batch<'a>,
    options: ExportOptions,
}

fn photo_metadata(job: &Job, meta: &Metadata) -> ImageMetadata {
    let mut metadata = image_metadata(&job.path, meta, job.sequence, job.rating);
    job.extras.apply(&mut metadata);
    metadata
}

impl RealWork<'_> {
    fn directory_for(&self, job: &Job, metadata: &ImageMetadata) -> Result<PathBuf, Error> {
        match self.batch.locate {
            Some(locate) => locate(job, metadata).map_err(Error::Unavailable),
            None => Ok(self.batch.directory.to_owned()),
        }
    }

    fn stage_render(&self, index: usize, developed: Developed) -> Result<Staged, Error> {
        let job = &self.batch.jobs[index];
        let Developed::Rendered { image, metadata, camera_orientation } = developed else {
            return Err(Error::Internal("an original reached the renderer's output".into()));
        };
        let orientation = Orientation::from_libraw(camera_orientation).then(job.orientation);
        let (pixels, width, height) = orient::apply(orientation, image.pixels, image.width, image.height);
        let finished = Image::new(width, height, self.batch.settings.color_space, pixels)?;
        let metadata = photo_metadata(job, &metadata);
        let directory = self.directory_for(job, &metadata)?;
        Ok(Staged::Image(encode_image(&finished, self.batch.settings, &metadata, &directory)?))
    }

    fn stage_original(&self, job: &Job, original: &Original) -> Result<Staged, Error> {
        if !job.path.is_file() {
            return Err(Error::Missing(job.path.clone()));
        }
        let mut metadata = original.metadata.clone();
        metadata.sequence = job.sequence;
        job.extras.apply(&mut metadata);
        let directory = self.directory_for(job, &metadata)?;
        Ok(Staged::Copy(original::stage(&job.path, &directory, original.sidecar.clone())?))
    }
}

impl Work for RealWork<'_> {
    type Raw = RawImage;
    type Image = Developed;
    type File = Staged;
    type Renderer = ExportEngine;

    fn name(&self, index: usize) -> String {
        self.batch.jobs[index].name.clone()
    }

    fn original_image(&self, index: usize) -> Option<Developed> {
        let job = &self.batch.jobs[index];
        (job.original.is_some() && job.problem.is_none()).then_some(Developed::Original)
    }

    fn decode(&self, index: usize) -> Result<Decoded<RawImage>, Error> {
        let job = &self.batch.jobs[index];
        if let Some(problem) = &job.problem {
            return Err(Error::Unavailable(problem.clone()));
        }
        if !job.path.is_file() {
            return Err(Error::Missing(job.path.clone()));
        }
        let started = Instant::now();
        let raw = unlight_raw::load(&job.path)?;
        let timings = Timings { decode: started.elapsed(), ..Timings::default() };
        let cost = photo_cost([raw.width, raw.height], output_size(&raw, &job.recipe));
        Ok(Decoded { raw, cost, timings })
    }

    fn renderer(&self) -> ExportEngine {
        let mut engine = ExportEngine::new();
        // A failure here shows up again, per photo, when the first render needs the device.
        let _ = engine.warm(self.options.precision);
        engine
    }

    fn render(
        &self,
        engine: &mut ExportEngine,
        index: usize,
        raw: &RawImage,
        cancel: &AtomicBool,
    ) -> Result<(Developed, Timings, u32), Error> {
        let job = &self.batch.jobs[index];
        let image = engine
            .render(raw, &job.recipe, &self.options, None, Some(cancel))
            .map_err(|error| match error {
                EngineError::Cancelled => Error::Cancelled,
                other => other.into(),
            })?;
        let stages = image.stages;
        let timings = Timings { open: stages.open, prepare: stages.prepare, tiles: stages.tiles, ..Timings::default() };
        let losses = image.device_losses;
        let developed = Developed::Rendered {
            image: Box::new(image),
            metadata: Box::new(raw.metadata.clone()),
            camera_orientation: raw.metadata.orientation,
        };
        Ok((developed, timings, losses))
    }

    fn stage(&self, index: usize, developed: Developed) -> Result<Staged, Error> {
        let job = &self.batch.jobs[index];
        match (&job.original, &developed) {
            (Some(original), Developed::Original) => self.stage_original(job, original),
            _ => self.stage_render(index, developed),
        }
    }

    fn publish(&self, _index: usize, file: Staged) -> Result<PathBuf, Error> {
        match file {
            Staged::Image(pending) => Ok(match self.batch.guard {
                Some(guard) => pending.publish_checked(guard)?,
                None => pending.publish()?,
            }),
            Staged::Copy(copy) => copy.publish(),
        }
    }
}

/// Delivers the batch, reporting through `events` from whichever thread has news. Returns once
/// every photo is done, failed or abandoned after `cancel` was set. Files already published stay;
/// nothing partial is left behind.
pub fn run(batch: &Batch<'_>, cancel: &AtomicBool, events: &(dyn Fn(Event) + Sync)) -> Summary {
    let work = RealWork { batch, options: export_options(&batch.options, batch.settings) };
    let limits = Limits {
        decoders: batch.decoders,
        gpu_workers: batch.gpu_workers,
        encoders: batch.encoders,
        memory_budget: batch.memory_budget,
        gpu_budget: batch.gpu_budget,
    };
    pipeline::run(&work, batch.jobs.len(), &limits, cancel, events)
}

/// One photo after another, each on a device of its own: how exports ran before the pipeline.
/// It is the reference the pipeline is tested against.
pub fn run_serial(batch: &Batch<'_>, cancel: &AtomicBool, events: &(dyn Fn(Event) + Sync)) -> Summary {
    let started = Instant::now();
    let options = export_options(&batch.options, batch.settings);
    let mut summary = Summary::default();
    for (index, job) in batch.jobs.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            summary.cancelled = true;
            break;
        }
        events(Event::Started { index, name: job.name.clone() });
        let result = guarded(|| {
            if let Some(problem) = &job.problem {
                return Err(Error::Unavailable(problem.clone()));
            }
            if !job.path.is_file() {
                return Err(Error::Missing(job.path.clone()));
            }
            if let Some(original) = &job.original {
                let work = RealWork { batch, options };
                let staged = work.stage_original(job, original)?;
                return Ok((work.publish(index, staged).map_err(|error| match error {
                    Error::Output(error) => error,
                    other => unlight_output::Error::Settings(other.to_string()),
                }), 0));
            }
            let raw = unlight_raw::load(&job.path)?;
            let rendered = export(&raw, &job.recipe, &options)?;
            let losses = rendered.device_losses;
            let orientation = Orientation::from_libraw(raw.metadata.orientation).then(job.orientation);
            let (pixels, width, height) = orientation.apply(rendered.pixels, rendered.width, rendered.height);
            let image = Image::new(width, height, batch.settings.color_space, pixels)?;
            let metadata = photo_metadata(job, &raw.metadata);
            let directory = match batch.locate {
                Some(locate) => locate(job, &metadata).map_err(Error::Unavailable)?,
                None => batch.directory.to_owned(),
            };
            let written = encode_image(&image, batch.settings, &metadata, &directory)
                .and_then(|pending| match batch.guard {
                    Some(guard) => pending.publish_checked(guard),
                    None => pending.publish(),
                });
            Ok((written, losses))
        });
        match result {
            Ok((Ok(path), device_losses)) => {
                summary.written += 1;
                summary.device_losses += device_losses;
                events(Event::Finished { index, path: Some(path), skipped: false, device_losses, timings: Timings::default() });
            }
            Ok((Err(unlight_output::Error::Skipped { path }), device_losses)) => {
                summary.skipped += 1;
                events(Event::Finished { index, path: Some(path), skipped: true, device_losses, timings: Timings::default() });
            }
            Ok((Err(error), _)) | Err(Error::Output(error)) => {
                summary.failed += 1;
                events(Event::Failed { index, name: job.name.clone(), message: Error::Output(error).to_string() });
            }
            Err(error) => {
                summary.failed += 1;
                events(Event::Failed { index, name: job.name.clone(), message: error.to_string() });
            }
        }
    }
    summary.elapsed = started.elapsed();
    summary
}
