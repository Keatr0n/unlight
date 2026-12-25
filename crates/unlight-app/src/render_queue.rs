//! Background work for the pictures of edited variants: reading them back from the preview
//! cache, and rendering the ones nobody has made yet from the raw. Reading is cheap and always
//! runs. Rendering decodes a raw and uses the GPU, so it waits while the user is dragging or a
//! photo is opening, and only ever has one photo in flight.

use crate::picture_render::render_picture;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
};
use unlight_catalog::{Catalog, Fingerprint, PreviewCache, PreviewSize, RgbaImage, VariantId, render_hash};
use unlight_engine::{Engine, EngineError, GpuContext, Precision, Session};
use unlight_recipe::Recipe;

/// A picture to render from the raw.
#[derive(Clone, Debug)]
pub struct Want {
    pub variant: VariantId,
    pub hash: u64,
    pub path: PathBuf,
    pub fingerprint: Fingerprint,
    /// LibRaw flip code of the file.
    pub camera_flip: i32,
    /// The recipe, when the app has it. Otherwise it's read from the catalog.
    pub recipe: Option<Arc<Recipe>>,
}

pub enum Event {
    Fetched {
        variant: VariantId,
        hash: u64,
        size: PreviewSize,
        image: Option<RgbaImage>,
    },
    Rendered {
        variant: VariantId,
        /// What was asked for. The recipe the render used may have moved on from it.
        asked: u64,
        hash: u64,
        fingerprint: Fingerprint,
        grid: RgbaImage,
        loupe: RgbaImage,
    },
    RenderFailed {
        variant: VariantId,
        hash: u64,
        fingerprint: Fingerprint,
        /// The GPU went away, which says nothing about the photo. The app recovers by
        /// opening a new window, and the render is asked for again there.
        device_lost: bool,
        /// The catalog still had the photo unedited, so its edit hasn't been written yet.
        unwritten: bool,
    },
}

enum Disk {
    Fetch { variant: VariantId, hash: u64, fingerprint: Fingerprint, size: PreviewSize },
    Keep { fingerprint: Fingerprint, hash: u64, size: PreviewSize, image: RgbaImage },
}

#[derive(Default)]
struct Pending {
    disk: VecDeque<Disk>,
    renders: VecDeque<Want>,
    /// The render under way, so it isn't asked for twice.
    running: Option<(VariantId, u64)>,
}

struct Shared {
    pending: Mutex<Pending>,
    wake: Condvar,
    paused: AtomicBool,
    stopping: AtomicBool,
    previews: Arc<PreviewCache>,
    catalog: Arc<Catalog>,
    context: Arc<GpuContext>,
}

fn lock(mutex: &Mutex<Pending>) -> MutexGuard<'_, Pending> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct RenderQueue {
    shared: Arc<Shared>,
    results: Receiver<Event>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl Shared {
    fn next_disk(&self) -> Option<Disk> {
        let mut pending = lock(&self.pending);
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = pending.disk.pop_front() {
                return Some(job);
            }
            pending = self.wake.wait(pending).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits for something to render and for the go-ahead to do it.
    fn next_render(&self) -> Option<Want> {
        let mut pending = lock(&self.pending);
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return None;
            }
            if !self.paused.load(Ordering::SeqCst)
                && let Some(want) = pending.renders.pop_front()
            {
                pending.running = Some((want.variant, want.hash));
                return Some(want);
            }
            pending = self.wake.wait(pending).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn wait_while_paused(&self) -> bool {
        let mut pending = lock(&self.pending);
        while self.paused.load(Ordering::SeqCst) {
            if self.stopping.load(Ordering::SeqCst) {
                return false;
            }
            pending = self.wake.wait(pending).unwrap_or_else(PoisonError::into_inner);
        }
        !self.stopping.load(Ordering::SeqCst)
    }
}

fn serve_disk(shared: &Shared, events: &Sender<Event>, repaint: &(dyn Fn() + Send + Sync)) {
    while let Some(job) = shared.next_disk() {
        match job {
            Disk::Fetch { variant, hash, fingerprint, size } => {
                let image = shared.previews.get_render(fingerprint, hash, size);
                if events.send(Event::Fetched { variant, hash, size, image }).is_err() {
                    return;
                }
                repaint();
            }
            Disk::Keep { fingerprint, hash, size, image } => {
                let _ = shared.previews.put_render(fingerprint, hash, size, &image);
            }
        }
    }
}

/// Why a render didn't happen.
enum Failure {
    DeviceLost,
    Unwritten,
    Other,
}

impl From<EngineError> for Failure {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::DeviceLost(_) => Self::DeviceLost,
            _ => Self::Other,
        }
    }
}

fn render_both(
    shared: &Shared,
    engine: &mut Option<Engine>,
    want: &Want,
) -> Result<(u64, RgbaImage, RgbaImage), Failure> {
    if shared.context.is_lost() {
        return Err(Failure::DeviceLost);
    }
    let recipe = match &want.recipe {
        Some(recipe) => recipe.as_ref().clone(),
        None => shared.catalog.variant(want.variant).map_err(|_| Failure::Other)?.recipe,
    };
    let hash = render_hash(&recipe).ok_or(Failure::Unwritten)?;
    let raw = unlight_raw::load(&want.path).map_err(|_| Failure::Other)?;
    if !shared.wait_while_paused() {
        return Err(Failure::Other);
    }
    let taken = match engine.take() {
        Some(engine) => engine,
        None => Engine::new(shared.context.clone(), Precision::F16)?,
    };
    let mut session = Session::open(taken, &raw, &recipe)?;
    session.set_mask_rasters(crate::mask_rasters());
    let rendered = [PreviewSize::Grid, PreviewSize::Loupe]
        .map(|size| render_picture(&mut session, &recipe, size, want.camera_flip));
    let Session { engine: spare, .. } = session;
    *engine = Some(spare);
    let [grid, loupe] = rendered;
    let (grid, loupe) = (grid?, loupe?);
    let _ = shared.previews.put_render(want.fingerprint, hash, PreviewSize::Grid, &grid);
    let _ = shared.previews.put_render(want.fingerprint, hash, PreviewSize::Loupe, &loupe);
    Ok((hash, grid, loupe))
}

fn serve_renders(shared: &Shared, events: &Sender<Event>, repaint: &(dyn Fn() + Send + Sync)) {
    let mut engine = None;
    while let Some(want) = shared.next_render() {
        let outcome = render_both(shared, &mut engine, &want);
        lock(&shared.pending).running = None;
        let event = match outcome {
            Ok((hash, grid, loupe)) => Event::Rendered {
                variant: want.variant,
                asked: want.hash,
                hash,
                fingerprint: want.fingerprint,
                grid,
                loupe,
            },
            Err(failure) => Event::RenderFailed {
                variant: want.variant,
                hash: want.hash,
                fingerprint: want.fingerprint,
                device_lost: matches!(failure, Failure::DeviceLost),
                unwritten: matches!(failure, Failure::Unwritten),
            },
        };
        if events.send(event).is_err() {
            return;
        }
        repaint();
    }
}

impl RenderQueue {
    pub fn new(
        context: Arc<GpuContext>,
        previews: Arc<PreviewCache>,
        catalog: Arc<Catalog>,
        repaint: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            wake: Condvar::new(),
            paused: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            previews,
            catalog,
            context,
        });
        let (sender, results) = mpsc::channel();
        let spawn = |name: &str, work: fn(&Shared, &Sender<Event>, &(dyn Fn() + Send + Sync))| {
            let (shared, sender, repaint) = (shared.clone(), sender.clone(), repaint.clone());
            thread::Builder::new()
                .name(name.to_owned())
                .spawn(move || work(&shared, &sender, repaint.as_ref()))
        };
        let threads = [spawn("unlight-pictures", serve_disk), spawn("unlight-renders", serve_renders)]
            .into_iter()
            .filter_map(Result::ok)
            .collect();
        Self { shared, results, threads }
    }

    /// Looks for a render on disk.
    pub fn fetch(&self, variant: VariantId, hash: u64, fingerprint: Fingerprint, size: PreviewSize) {
        lock(&self.shared.pending).disk.push_back(Disk::Fetch { variant, hash, fingerprint, size });
        self.shared.wake.notify_all();
    }

    /// Drops fetches that nobody looks at any more, so scrolling past a thousand photos
    /// doesn't read a thousand files.
    /// Returns the ones dropped.
    pub fn retain_fetches(
        &self,
        keep: impl Fn(VariantId, u64, PreviewSize) -> bool,
    ) -> Vec<(VariantId, u64, PreviewSize)> {
        let mut pending = lock(&self.shared.pending);
        let mut dropped = Vec::new();
        pending.disk.retain(|job| match job {
            Disk::Fetch { variant, hash, size, .. } if !keep(*variant, *hash, *size) => {
                dropped.push((*variant, *hash, *size));
                false
            }
            _ => true,
        });
        dropped
    }

    /// The render under way, if any.
    pub fn running(&self) -> Option<(VariantId, u64)> {
        lock(&self.shared.pending).running
    }

    /// Writes a render made elsewhere to the cache.
    pub fn keep(&self, fingerprint: Fingerprint, hash: u64, size: PreviewSize, image: RgbaImage) {
        lock(&self.shared.pending).disk.push_back(Disk::Keep { fingerprint, hash, size, image });
        self.shared.wake.notify_all();
    }

    /// Replaces what waits to be rendered, most wanted first. A render already running
    /// finishes.
    pub fn set_renders(&self, wanted: Vec<Want>) {
        lock(&self.shared.pending).renders = wanted.into();
        self.shared.wake.notify_all();
    }

    /// Holds renders back while the user needs the GPU and the CPU for something else.
    pub fn set_paused(&self, paused: bool) {
        if self.shared.paused.swap(paused, Ordering::SeqCst) != paused {
            self.shared.wake.notify_all();
        }
    }

    pub fn try_next(&self) -> Option<Event> {
        self.results.try_recv().ok()
    }
}

impl Drop for RenderQueue {
    fn drop(&mut self) {
        self.shared.stopping.store(true, Ordering::SeqCst);
        self.shared.wake.notify_all();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}
