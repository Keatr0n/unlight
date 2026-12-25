//! The pictures of edited variants, as textures. A variant whose recipe isn't the default is
//! shown as a render of its edit instead of the camera's embedded preview. Each one comes from
//! the first of these that has it: the live session of the photo being edited, the preview
//! cache on disk, or a background render from the raw. Until the right one arrives the last
//! one stays up, marked as out of date.
//!
//! Pictures are keyed by variant and the recipe key ([`unlight_catalog::render_hash`]), so
//! virtual copies of one file each have their own, and a picture says what it was made from.

use crate::{
    darkroom::{LivePhoto, to_texture},
    picture_render::render_picture,
    render_queue::{Event, RenderQueue, Want},
};
use eframe::egui;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use unlight_catalog::{
    Catalog, Fingerprint, LibraryRow, PhotoStatus, PreviewCache, PreviewSize, RgbaImage, VariantId,
    is_cropped, render_hash,
};
use unlight_engine::GpuContext;
use unlight_recipe::{Orientation, Recipe};

/// About 500 MB of texture at the grid's size.
const MAX_GRID_PICTURES: usize = 1000;
/// A loupe picture is around 11 MB.
const MAX_LOUPE_PICTURES: usize = 24;
/// While the user drags, the focused photo's picture follows at this pace.
const DRAG_RENDER_INTERVAL: f64 = 0.25;
/// Working out a recipe's key means writing it out, which a brush-heavy recipe makes slow.
const DRAG_HASH_INTERVAL: f64 = 0.12;
/// Bookkeeping about pictures made is dropped when it grows past this.
const MAX_REMEMBERED: usize = 50_000;
/// How often a render may come back for a recipe that has moved on before it gives up.
const MAX_RETRIES: u8 = 3;

struct Texture {
    handle: egui::TextureHandle,
    hash: u64,
}

#[derive(Default)]
struct Slot {
    grid: Option<Texture>,
    loupe: Option<Texture>,
    last_used: u64,
}

impl Slot {
    fn of(&self, size: PreviewSize) -> Option<&Texture> {
        match size {
            PreviewSize::Grid => self.grid.as_ref(),
            PreviewSize::Loupe => self.loupe.as_ref(),
        }
    }

    fn put(&mut self, size: PreviewSize, texture: Texture) {
        match size {
            PreviewSize::Grid => self.grid = Some(texture),
            PreviewSize::Loupe => self.loupe = Some(texture),
        }
    }
}

/// A row on screen that wants a picture of its edit.
#[derive(Clone)]
struct Seen {
    variant: VariantId,
    hash: u64,
    size: PreviewSize,
    path: std::path::PathBuf,
    fingerprint: Fingerprint,
    camera_flip: i32,
    available: bool,
}

/// What a row's edit looks like, to keep a loaded row right while its edit is still moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowLook {
    pub turned: Orientation,
    pub recipe_hash: Option<u64>,
    pub cropped: bool,
}

/// How a thumbnail's picture stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Shows its edit as saved.
    Settled,
    /// An edit made in Develop that hasn't reached the catalog yet.
    Unsaved,
    /// Waiting for a render of its current edit, with an older picture shown meanwhile.
    Rendering,
}

pub struct Found<'a> {
    pub texture: &'a egui::TextureHandle,
    pub current: bool,
}

/// The open photo's edit as last seen, so that a changed recipe is noticed cheaply and its key
/// worked out only when it matters.
struct Focus {
    variant: VariantId,
    recipe: Recipe,
    hash: Option<u64>,
    hashed_at: f64,
    rendered_at: f64,
}

pub struct Pictures {
    queue: RenderQueue,
    slots: HashMap<VariantId, Slot>,
    loupe_order: VecDeque<VariantId>,
    seen: Vec<Seen>,
    seen_keys: HashSet<(VariantId, PreviewSize)>,
    fetching: HashSet<(VariantId, u64, PreviewSize)>,
    /// Pictures the cache didn't have.
    missed: HashSet<(VariantId, u64)>,
    queued: Vec<(VariantId, u64)>,
    /// Renders that didn't work, with the file they were tried on: a photo that changes
    /// is tried again.
    failed: HashMap<(VariantId, u64), Fingerprint>,
    lost: bool,
    /// Pictures known to be in the preview cache.
    persisted: HashSet<(VariantId, u64)>,
    retries: HashMap<(VariantId, u64), u8>,
    frame: u64,
    focus: Option<Focus>,
    unsaved: Option<VariantId>,
}

impl Pictures {
    pub fn new(
        context: Arc<GpuContext>,
        previews: Arc<PreviewCache>,
        catalog: Arc<Catalog>,
        ctx: &egui::Context,
    ) -> Self {
        let waker = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || waker.request_repaint());
        Self {
            queue: RenderQueue::new(context, previews, catalog, repaint),
            slots: HashMap::new(),
            loupe_order: VecDeque::new(),
            seen: Vec::new(),
            seen_keys: HashSet::new(),
            fetching: HashSet::new(),
            missed: HashSet::new(),
            queued: Vec::new(),
            failed: HashMap::new(),
            lost: false,
            persisted: HashSet::new(),
            retries: HashMap::new(),
            frame: 0,
            focus: None,
            unsaved: None,
        }
    }

    /// Says a row is on screen at `size`, so its picture gets made if it needs one.
    pub fn see(&mut self, row: &LibraryRow, size: PreviewSize) {
        let Some(hash) = row.recipe_hash else {
            return;
        };
        if row.status != PhotoStatus::Available && !self.failed.is_empty() {
            self.failed.retain(|(variant, _), _| *variant != row.variant);
        }
        if let Some(slot) = self.slots.get_mut(&row.variant) {
            slot.last_used = self.frame;
        }
        if !self.seen_keys.insert((row.variant, size)) {
            return;
        }
        self.seen.push(Seen {
            variant: row.variant,
            hash,
            size,
            path: row.path.clone(),
            fingerprint: row.fingerprint,
            camera_flip: row.orientation,
            available: row.status == PhotoStatus::Available,
        });
    }

    /// The best picture of the variant's edit at hand for `hash`, current or not.
    pub fn find(&self, variant: VariantId, hash: u64, size: PreviewSize) -> Option<Found<'_>> {
        let slot = self.slots.get(&variant)?;
        let other = match size {
            PreviewSize::Grid => PreviewSize::Loupe,
            PreviewSize::Loupe => PreviewSize::Grid,
        };
        let candidates = [slot.of(size), slot.of(other)];
        let current = candidates.iter().flatten().find(|texture| texture.hash == hash);
        let chosen = current.or_else(|| candidates.iter().flatten().next())?;
        Some(Found { texture: &chosen.handle, current: chosen.hash == hash })
    }

    pub fn standing(&self, row: &LibraryRow) -> Standing {
        if self.unsaved == Some(row.variant) {
            return Standing::Unsaved;
        }
        if self.pending(row) { Standing::Rendering } else { Standing::Settled }
    }

    /// Whether a render of the row's current edit is still expected. A photo that can't be
    /// rendered, because its file is missing or a render already failed, keeps what it has.
    pub fn pending(&self, row: &LibraryRow) -> bool {
        let Some(hash) = row.recipe_hash else {
            return false;
        };
        row.status == PhotoStatus::Available
            && !self.is_failed(row.variant, hash, row.fingerprint)
            && !self.find(row.variant, hash, PreviewSize::Grid).is_some_and(|found| found.current)
    }

    fn is_failed(&self, variant: VariantId, hash: u64, fingerprint: Fingerprint) -> bool {
        self.failed.get(&(variant, hash)) == Some(&fingerprint)
    }

    fn store(&mut self, ctx: &egui::Context, variant: VariantId, hash: u64, size: PreviewSize, image: &RgbaImage) {
        let name = match size {
            PreviewSize::Grid => "edited thumbnail",
            PreviewSize::Loupe => "edited preview",
        };
        let handle = to_texture(ctx, name, image);
        let frame = self.frame;
        let slot = self.slots.entry(variant).or_default();
        slot.last_used = frame;
        slot.put(size, Texture { handle, hash });
        if size == PreviewSize::Loupe {
            self.loupe_order.retain(|other| *other != variant);
            self.loupe_order.push_back(variant);
        }
    }

    /// Whether the GPU was found lost since this was last asked.
    pub fn take_loss(&mut self) -> bool {
        std::mem::take(&mut self.lost)
    }

    /// Takes in what the background work has finished. Returns whether the GPU was lost.
    pub fn pump(&mut self, ctx: &egui::Context) -> bool {
        while let Some(event) = self.queue.try_next() {
            match event {
                Event::Fetched { variant, hash, size, image } => {
                    self.fetching.remove(&(variant, hash, size));
                    match image {
                        Some(image) => {
                            self.persisted.insert((variant, hash));
                            self.store(ctx, variant, hash, size, &image);
                        }
                        None => {
                            self.missed.insert((variant, hash));
                        }
                    }
                }
                Event::Rendered { variant, asked, hash, fingerprint, grid, loupe } => {
                    self.persisted.insert((variant, hash));
                    self.store(ctx, variant, hash, PreviewSize::Grid, &grid);
                    self.store(ctx, variant, hash, PreviewSize::Loupe, &loupe);
                    if hash != asked {
                        self.retry(variant, asked, fingerprint);
                    }
                }
                Event::RenderFailed { device_lost: true, .. } => self.lost = true,
                Event::RenderFailed { variant, hash, fingerprint, unwritten: true, .. } => {
                    self.retry(variant, hash, fingerprint);
                }
                Event::RenderFailed { variant, hash, fingerprint, .. } => {
                    self.failed.insert((variant, hash), fingerprint);
                }
            }
        }
        std::mem::take(&mut self.lost)
    }

    /// The recipe a render used was older than the one asked for, because the catalog hadn't
    /// caught up. Ask again, a few times.
    fn retry(&mut self, variant: VariantId, asked: u64, fingerprint: Fingerprint) {
        let tries = self.retries.entry((variant, asked)).or_default();
        *tries += 1;
        if *tries >= MAX_RETRIES {
            self.failed.insert((variant, asked), fingerprint);
        } else {
            self.missed.remove(&(variant, asked));
        }
    }

    fn is_current(&self, variant: VariantId, hash: u64, size: PreviewSize) -> bool {
        self.slots.get(&variant).and_then(|slot| slot.of(size)).is_some_and(|texture| texture.hash == hash)
    }

    fn ask_for_disk(&mut self, seen: &Seen) {
        let key = (seen.variant, seen.hash, seen.size);
        if self.fetching.insert(key) {
            self.queue.fetch(seen.variant, seen.hash, seen.fingerprint, seen.size);
        }
    }

    /// Sends what this frame's rows need to the background, most visible first.
    pub fn end_frame(&mut self, paused: bool, focused: Option<VariantId>, live_focus: bool) {
        self.queue.set_paused(paused);
        let seen = std::mem::take(&mut self.seen);
        let wanted: HashSet<(VariantId, u64, PreviewSize)> =
            seen.iter().map(|seen| (seen.variant, seen.hash, seen.size)).collect();
        for key in self.queue.retain_fetches(|variant, hash, size| wanted.contains(&(variant, hash, size))) {
            self.fetching.remove(&key);
        }
        let mut renders = Vec::new();
        let running = self.queue.running();
        for seen in &seen {
            let key = (seen.variant, seen.hash);
            if self.is_current(seen.variant, seen.hash, seen.size) || self.is_failed(seen.variant, seen.hash, seen.fingerprint) {
                continue;
            }
            if !self.missed.contains(&key) {
                self.ask_for_disk(seen);
                continue;
            }
            let in_hand = focused == Some(seen.variant) && live_focus;
            let queued = renders.iter().any(|want: &Want| (want.variant, want.hash) == key);
            if seen.available && !in_hand && running != Some(key) && !queued {
                renders.push(Want {
                    variant: seen.variant,
                    hash: seen.hash,
                    path: seen.path.clone(),
                    fingerprint: seen.fingerprint,
                    camera_flip: seen.camera_flip,
                    recipe: None,
                });
            }
        }
        let keys: Vec<_> = renders.iter().map(|want| (want.variant, want.hash)).collect();
        if keys != self.queued {
            self.queue.set_renders(renders);
            self.queued = keys;
        }
        self.seen_keys.clear();
        self.frame += 1;
        self.evict(focused);
    }

    fn evict(&mut self, focused: Option<VariantId>) {
        if self.persisted.len() > MAX_REMEMBERED {
            self.persisted.clear();
        }
        if self.missed.len() > MAX_REMEMBERED {
            self.missed.clear();
            self.failed.clear();
            self.retries.clear();
        }
        while self.loupe_order.len() > MAX_LOUPE_PICTURES {
            let Some(variant) = self.loupe_order.pop_front() else { break };
            if let Some(slot) = self.slots.get_mut(&variant) {
                slot.loupe = None;
            }
        }
        if self.slots.len() <= MAX_GRID_PICTURES {
            return;
        }
        let mut ages: Vec<(u64, VariantId)> = self
            .slots
            .iter()
            .filter(|(variant, _)| Some(**variant) != focused)
            .map(|(variant, slot)| (slot.last_used, *variant))
            .collect();
        ages.sort_unstable();
        let excess = self.slots.len() - MAX_GRID_PICTURES;
        for (_, variant) in ages.into_iter().take(excess) {
            self.slots.remove(&variant);
            self.loupe_order.retain(|other| *other != variant);
        }
    }

    /// Follows the open photo's edit: works out what its picture should be as the recipe
    /// moves, renders it from the live session, and keeps it in the preview cache once the
    /// user lets go. Returns how the row should look, for the library to show the same.
    pub fn follow_edit(
        &mut self,
        ctx: &egui::Context,
        row: &LibraryRow,
        edit: &crate::state::edit::PhotoEdit,
        live: Option<&mut LivePhoto>,
        dragging: bool,
        now: f64,
    ) -> RowLook {
        self.unsaved = (edit.recipe != *edit.history().current()).then_some(row.variant);
        let focus = match &mut self.focus {
            Some(focus) if focus.variant == row.variant => focus,
            slot => slot.insert(Focus {
                variant: row.variant,
                recipe: edit.recipe.clone(),
                hash: render_hash(&edit.recipe),
                hashed_at: f64::NEG_INFINITY,
                rendered_at: f64::NEG_INFINITY,
            }),
        };
        if focus.recipe != edit.recipe {
            if dragging && now - focus.hashed_at < DRAG_HASH_INTERVAL {
                ctx.request_repaint_after(Duration::from_secs_f64(DRAG_HASH_INTERVAL));
            } else {
                focus.recipe = edit.recipe.clone();
                focus.hash = render_hash(&focus.recipe);
                focus.hashed_at = now;
            }
        }
        let look = RowLook {
            turned: focus.recipe.orientation,
            recipe_hash: focus.hash,
            cropped: is_cropped(&focus.recipe),
        };
        if let (Some(hash), Some(live)) = (focus.hash, live) {
            self.render_live(ctx, row, hash, live, dragging, now);
        }
        look
    }

    fn render_live(
        &mut self,
        ctx: &egui::Context,
        row: &LibraryRow,
        hash: u64,
        live: &mut LivePhoto,
        dragging: bool,
        now: f64,
    ) {
        let variant = row.variant;
        let current = |size| self.is_current(variant, hash, size);
        let on_disk = |size| self.fetching.contains(&(variant, hash, size));
        let settled = !dragging;
        let loupe_wanted = self.seen_keys.contains(&(variant, PreviewSize::Loupe));
        let grid_due = (!current(PreviewSize::Grid) && !on_disk(PreviewSize::Grid))
            || (settled && !self.persisted.contains(&(variant, hash)));
        let loupe_due = loupe_wanted && settled && !current(PreviewSize::Loupe) && !on_disk(PreviewSize::Loupe);
        if self.is_failed(variant, hash, row.fingerprint) {
            return;
        }
        let Some(focus) = self.focus.as_mut() else { return };
        let throttled = dragging && now - focus.rendered_at < DRAG_RENDER_INTERVAL;
        if grid_due && throttled {
            ctx.request_repaint_after(Duration::from_secs_f64(DRAG_RENDER_INTERVAL));
        }
        let sizes = [(PreviewSize::Grid, grid_due && !throttled), (PreviewSize::Loupe, loupe_due)];
        if sizes.iter().all(|(_, due)| !due) {
            return;
        }
        let recipe = focus.recipe.clone();
        for (size, due) in sizes {
            if !due {
                continue;
            }
            self.focus.iter_mut().for_each(|focus| focus.rendered_at = now);
            let image = match render_picture(&mut live.session, &recipe, size, row.orientation) {
                Ok(image) => image,
                Err(unlight_engine::EngineError::DeviceLost(_)) => {
                    self.lost = true;
                    return;
                }
                Err(_) => {
                    self.failed.insert((variant, hash), row.fingerprint);
                    return;
                }
            };
            self.store(ctx, variant, hash, size, &image);
            if settled {
                self.queue.keep(row.fingerprint, hash, size, image);
                if size == PreviewSize::Grid {
                    self.persisted.insert((variant, hash));
                }
            }
        }
    }
}
