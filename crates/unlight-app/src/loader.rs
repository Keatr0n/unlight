//! Background work for the open photos: previews from the cache, and raw decodes. The UI
//! thread only queues jobs and picks up results, so opening a photo can't stall a frame.

use anyhow::Result;
use crate::raw_cache::{RAW_CACHE_BYTES, RawStore};
use std::{
    collections::{HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
};
use unlight_catalog::{Fingerprint, LibraryRow, PreviewCache, PreviewSize, PreviewSource, RgbaImage};
use unlight_engine::{Engine, EngineError, GpuContext, Precision, Session};
use unlight_raw::{Metadata, RawImage};
use unlight_recipe::Recipe;

const WORKERS: usize = 3;
/// One more worker that only takes the photo being looked at, so a stale decode that is
/// already running can never make the photo on screen wait for a thread.
const EXPRESS_WORKERS: usize = 1;

/// A row's preview identity, owned so it can cross threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewJob {
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
    pub orientation: i32,
}

impl PreviewJob {
    pub fn of(row: &LibraryRow) -> Self {
        Self {
            path: row.path.clone(),
            fingerprint: row.fingerprint,
            orientation: row.orientation,
        }
    }

    fn fetch(&self, cache: &PreviewCache, size: PreviewSize) -> unlight_catalog::Result<RgbaImage> {
        let source = PreviewSource {
            fingerprint: self.fingerprint,
            path: &self.path,
            orientation: self.orientation,
        };
        cache.get(&source, size)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    Thumbnail(PreviewJob),
    Preview(PreviewJob),
    Session { path: PathBuf, recipe: Box<Recipe> },
    /// Decodes into the raw cache, so a later `Session` job skips the slow part.
    Warm { path: PathBuf },
}

pub enum Loaded {
    Thumbnail {
        path: PathBuf,
        image: RgbaImage,
    },
    ThumbnailFailed {
        path: PathBuf,
    },
    Preview {
        path: PathBuf,
        image: RgbaImage,
    },
    PreviewFailed {
        path: PathBuf,
    },
    Session {
        path: PathBuf,
        session: Box<Session>,
        metadata: Metadata,
    },
    SessionFailed {
        path: PathBuf,
        message: String,
        device_lost: bool,
    },
    /// A decode the user had moved on from before it reached the GPU. The raw is cached.
    SessionSkipped {
        path: PathBuf,
    },
}

/// Jobs waiting for a worker. The express lane holds the photo on screen.
#[derive(Default)]
struct Queue {
    express: VecDeque<Job>,
    normal: VecDeque<Job>,
}

impl Queue {
    fn push(&mut self, job: Job) {
        let position = self.normal.iter().position(|queued| matches!(queued, Job::Thumbnail(_)));
        let position = position.unwrap_or(self.normal.len());
        self.normal.insert(position, job);
    }

    fn cancel_photo_jobs(&mut self) -> Vec<Job> {
        let mut cancelled: Vec<Job> = self.express.drain(..).collect();
        let (thumbnails, others): (Vec<Job>, Vec<Job>) = self
            .normal
            .drain(..)
            .partition(|job| matches!(job, Job::Thumbnail(_)));
        cancelled.extend(others);
        self.normal.extend(thumbnails);
        cancelled
    }

    fn pop(&mut self, express_only: bool) -> Option<Job> {
        self.express
            .pop_front()
            .or_else(|| if express_only { None } else { self.normal.pop_front() })
    }
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// Photos the user could still want, which is what decides whether a decode that was
    /// queued earlier is worth finishing.
    wanted: Mutex<HashSet<PathBuf>>,
    raws: RawStore,
    stopping: AtomicBool,
    engines: Mutex<Vec<Engine>>,
    context: Arc<GpuContext>,
    previews: Arc<PreviewCache>,
}

impl Shared {
    fn next_job(&self, express_only: bool) -> Option<Job> {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = queue.pop(express_only) {
                return Some(job);
            }
            queue = self.wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn is_wanted(&self, path: &Path) -> bool {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner).contains(path)
    }

    /// Decodes the file, or hands back a cached or in-progress decode of it.
    fn decode(&self, path: &Path) -> Result<Arc<RawImage>, unlight_raw::Error> {
        self.raws.get_or_decode(path, unlight_raw::load)
    }

    fn is_cached(&self, path: &Path) -> bool {
        self.raws.is_cached(path)
    }

    fn take_engine(&self) -> Result<Engine, EngineError> {
        let spare = self.engines.lock().unwrap_or_else(PoisonError::into_inner).pop();
        match spare {
            Some(engine) => Ok(engine),
            None => Engine::new(self.context.clone(), Precision::F16),
        }
    }

    fn return_engine(&self, engine: Engine) {
        self.engines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(engine);
    }
}

pub struct Loader {
    shared: Arc<Shared>,
    results: Receiver<Loaded>,
    workers: Vec<thread::JoinHandle<()>>,
}

fn message_for(error: &unlight_raw::Error) -> String {
    match error {
        unlight_raw::Error::UnsupportedCompression { camera } => {
            format!("{camera} files with this compression can't be edited yet")
        }
        other => other.to_string(),
    }
}

fn open_session(shared: &Shared, path: &Path, recipe: &Recipe) -> Option<Loaded> {
    let failed = |message: String, device_lost: bool| {
        Some(Loaded::SessionFailed {
            path: path.to_path_buf(),
            message,
            device_lost,
        })
    };
    let raw = match shared.decode(path) {
        Ok(raw) => raw,
        Err(error) => return failed(message_for(&error), false),
    };
    if shared.stopping.load(Ordering::SeqCst) {
        return None;
    }
    if !shared.is_wanted(path) {
        return Some(Loaded::SessionSkipped { path: path.to_path_buf() });
    }
    let engine = match shared.take_engine() {
        Ok(engine) => engine,
        Err(error) => return failed(error.to_string(), true),
    };
    match Session::open(engine, &raw, recipe) {
        Ok(mut session) => {
            session.set_mask_rasters(crate::mask_rasters());
            Some(Loaded::Session {
                path: path.to_path_buf(),
                session: Box::new(session),
                metadata: raw.metadata.clone(),
            })
        }
        Err(error) => {
            let device_lost = matches!(error, EngineError::DeviceLost(_));
            failed(error.to_string(), device_lost)
        }
    }
}

fn load(shared: &Shared, job: &Job) -> Option<Loaded> {
    match job {
        Job::Thumbnail(preview) => {
            let path = preview.path.clone();
            Some(match preview.fetch(&shared.previews, PreviewSize::Grid) {
                Ok(image) => Loaded::Thumbnail { path, image },
                Err(_) => Loaded::ThumbnailFailed { path },
            })
        }
        Job::Preview(preview) => {
            let path = preview.path.clone();
            Some(match preview.fetch(&shared.previews, PreviewSize::Loupe) {
                Ok(image) => Loaded::Preview { path, image },
                Err(_) => Loaded::PreviewFailed { path },
            })
        }
        Job::Session { path, recipe } => open_session(shared, path, recipe),
        Job::Warm { path } => {
            if shared.is_wanted(path) && !shared.is_cached(path) {
                let _ = shared.decode(path);
            }
            None
        }
    }
}

fn work(shared: &Shared, results: &Sender<Loaded>, repaint: &(dyn Fn() + Send + Sync), express_only: bool) {
    while let Some(job) = shared.next_job(express_only) {
        if let Some(loaded) = load(shared, &job) {
            if results.send(loaded).is_err() {
                return;
            }
            repaint();
        }
    }
}

impl Loader {
    /// `repaint` wakes the UI when a result arrives, since an idle app isn't polling.
    pub fn new(
        context: Arc<GpuContext>,
        previews: Arc<PreviewCache>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            wanted: Mutex::new(HashSet::new()),
            raws: RawStore::new(RAW_CACHE_BYTES),
            stopping: AtomicBool::new(false),
            engines: Mutex::new(Vec::new()),
            context,
            previews,
        });
        let (sender, results) = mpsc::channel();
        let workers = (0..WORKERS + EXPRESS_WORKERS)
            .map(|index| {
                let (shared, sender, repaint) = (shared.clone(), sender.clone(), repaint.clone());
                let express_only = index >= WORKERS;
                thread::Builder::new()
                    .name(format!("unlight-load-{index}"))
                    .spawn(move || work(&shared, &sender, repaint.as_ref(), express_only))
            })
            .filter_map(Result::ok)
            .collect();
        Self {
            shared,
            results,
            workers,
        }
    }

    /// Takes back the queued photo jobs, leaving the thumbnails.
    pub fn cancel_photo_jobs(&self) -> Vec<Job> {
        self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner).cancel_photo_jobs()
    }

    /// Queues a job ahead of the thumbnails.
    pub fn push(&self, job: Job) {
        self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner).push(job);
        self.shared.wake.notify_all();
    }

    /// Queues a job for the worker kept free for the photo on screen.
    pub fn push_express(&self, job: Job) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.express.push_back(job);
        self.shared.wake.notify_all();
    }

    /// Says which photos a decode is still worth finishing for. Anything else that reaches
    /// the GPU stage is dropped, and its raw stays cached in case it comes back.
    pub fn set_wanted(&self, paths: impl IntoIterator<Item = PathBuf>) {
        *self.shared.wanted.lock().unwrap_or_else(PoisonError::into_inner) = paths.into_iter().collect();
    }

    pub fn add_wanted(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.shared.wanted.lock().unwrap_or_else(PoisonError::into_inner).extend(paths);
    }

    /// Replaces the queued thumbnails with these. Returns the ones dropped unstarted.
    pub fn set_thumbnails(&self, wanted: impl IntoIterator<Item = PreviewJob>) -> Vec<PreviewJob> {
        let mut guard = self.shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let queue = &mut *guard;
        let (thumbnails, others): (Vec<Job>, Vec<Job>) = queue
            .normal
            .drain(..)
            .partition(|job| matches!(job, Job::Thumbnail(_)));
        queue.normal.extend(others);
        queue.normal.extend(wanted.into_iter().map(Job::Thumbnail));
        self.shared.wake.notify_all();
        thumbnails
            .into_iter()
            .filter_map(|job| match job {
                Job::Thumbnail(preview) => Some(preview),
                _ => None,
            })
            .collect()
    }

    pub fn try_next(&self) -> Option<Loaded> {
        self.results.try_recv().ok()
    }

    /// Takes back the engine of a session nobody needs, so the next decode can reuse it.
    pub fn recycle(&self, session: Session) {
        let Session { engine, .. } = session;
        self.shared.return_engine(engine);
    }
}

/// Workers have to be gone before the process exits: a thread still inside the driver while
/// its libraries unload is a crash on the way out.
impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.wake.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warm(name: &str) -> Job {
        Job::Warm { path: name.into() }
    }

    fn thumbnail(name: &str) -> Job {
        Job::Thumbnail(PreviewJob { path: name.into(), fingerprint: Fingerprint([0; 16]), orientation: 0 })
    }

    #[test]
    fn the_express_worker_never_takes_ordinary_jobs() {
        let mut queue = Queue::default();
        queue.push(warm("neighbour"));
        assert_eq!(queue.pop(true), None);
        queue.express.push_back(warm("focus"));
        assert_eq!(queue.pop(true), Some(warm("focus")));
    }

    #[test]
    fn ordinary_workers_take_the_focused_photo_first() {
        let mut queue = Queue::default();
        queue.push(warm("neighbour"));
        queue.express.push_back(warm("focus"));
        assert_eq!(queue.pop(false), Some(warm("focus")));
        assert_eq!(queue.pop(false), Some(warm("neighbour")));
    }

    #[test]
    fn photo_jobs_queue_ahead_of_thumbnails() {
        let mut queue = Queue::default();
        queue.push(thumbnail("grid"));
        queue.push(warm("a"));
        queue.push(warm("b"));
        assert_eq!(queue.pop(false), Some(warm("a")));
        assert_eq!(queue.pop(false), Some(warm("b")));
        assert_eq!(queue.pop(false), Some(thumbnail("grid")));
    }

    #[test]
    fn cancelling_takes_photo_jobs_from_both_lanes_and_keeps_thumbnails() {
        let mut queue = Queue::default();
        queue.push(thumbnail("grid"));
        queue.push(warm("a"));
        queue.express.push_back(warm("focus"));
        assert_eq!(queue.cancel_photo_jobs(), vec![warm("focus"), warm("a")]);
        assert_eq!(queue.pop(false), Some(thumbnail("grid")));
        assert_eq!(queue.pop(false), None);
    }
}
