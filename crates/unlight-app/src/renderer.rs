//! Drives `Session::render`. The rendered texture is what egui displays, with no copy. Each
//! render is keyed on everything that affects it, so an unchanged frame never touches the GPU.

use crate::{
    darkroom::LivePhoto,
    reveal::{Reveal, RevealKind},
    reveal_pass::RevealPass,
};
use eframe::{egui, egui_wgpu::RenderState};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use unlight_engine::{EngineError, GpuContext, PendingHistogram, Proof, ViewRequest, ViewTarget};
use unlight_recipe::Recipe;

/// Stamps every render, so a view built from renders knows when one of them has changed.
static RENDER_STAMP: AtomicU64 = AtomicU64::new(1);

const HISTOGRAM_EDGE: f32 = 640.0;
/// The histogram can trail a slider a little; the photo itself can't.
const HISTOGRAM_INTERVAL: f64 = 0.066;
/// How soon to look again at a count the GPU hasn't finished.
const HISTOGRAM_POLL: f64 = 0.008;
/// Full-resolution tiles to demosaic per frame while zoomed in. One tile takes tens of
/// milliseconds, so any more would make the UI visibly lurch.
const TILES_PER_FRAME: usize = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct PaneRequest {
    pub recipe: Recipe,
    /// In sensor orientation.
    pub region: [f32; 4],
    /// In sensor orientation.
    pub size: [u32; 2],
    pub clipping: bool,
    /// Index of a mask to show in red.
    pub mask_overlay: Option<usize>,
    /// The soft proof to show. It stays in the view, and never reaches an export.
    pub proof: Option<Proof>,
}

#[derive(Clone, Debug, PartialEq)]
struct RenderKey {
    serial: u64,
    request: PaneRequest,
}

/// What a histogram was counted for: the photo, its recipe and the proof shown.
type HistogramKey = (u64, Recipe, Option<Proof>);

struct Pane {
    target: ViewTarget,
    texture: egui::TextureId,
    rendered: Option<RenderKey>,
    complete: bool,
    /// Changes whenever the texture's contents do.
    stamp: u64,
}

impl Pane {
    fn ensure(slot: &mut Option<Self>, state: &RenderState, live: &LivePhoto, [width, height]: [u32; 2]) {
        if let Some(pane) = slot
            && (pane.target.width, pane.target.height) == (width, height)
        {
            return;
        }
        let target = live.session.view_target(width.max(1), height.max(1));
        let filter = wgpu::FilterMode::Linear;
        let mut renderer = state.renderer.write();
        let texture = match slot {
            Some(pane) => {
                renderer.update_egui_texture_from_wgpu_texture(
                    &state.device,
                    &target.view,
                    filter,
                    pane.texture,
                );
                pane.texture
            }
            None => renderer.register_native_texture(&state.device, &target.view, filter),
        };
        *slot = Some(Self {
            target,
            texture,
            rendered: None,
            complete: false,
            stamp: RENDER_STAMP.fetch_add(1, Ordering::Relaxed),
        });
    }

    /// Renders unless nothing changed. Returns whether it touched the GPU.
    fn render(&mut self, live: &mut LivePhoto, request: &PaneRequest) -> Result<bool, EngineError> {
        let unchanged = self
            .rendered
            .as_ref()
            .is_some_and(|key| key.serial == live.serial && key.request == *request);
        if self.complete && unchanged {
            return Ok(false);
        }
        let key = RenderKey {
            serial: live.serial,
            request: request.clone(),
        };
        let view = ViewRequest {
            region: request.region,
            show_clipping: request.clipping,
            mask_overlay: request.mask_overlay,
            proof: request.proof.clone(),
        };
        self.complete =
            live.session
                .render_progressive(&request.recipe, &view, &self.target, TILES_PER_FRAME)?;
        self.rendered = Some(key);
        self.stamp = RENDER_STAMP.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }
}

/// Bins for red, green and blue, with what the display needs worked out once.
#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    pub bins: Vec<u32>,
    pub total: u64,
}

impl Histogram {
    pub fn new(bins: Vec<u32>) -> Self {
        let total = bins.iter().take(256).map(|bin| u64::from(*bin)).sum();
        Self { bins, total }
    }

    pub fn channel(&self, channel: usize) -> &[u32] {
        &self.bins[channel * 256..(channel + 1) * 256]
    }

    fn fraction_at(&self, bin: usize) -> [f32; 3] {
        [0, 1, 2].map(|channel| self.channel(channel)[bin] as f32 / self.total.max(1) as f32)
    }

    pub fn shadow_clipping(&self) -> [f32; 3] {
        self.fraction_at(0)
    }

    pub fn highlight_clipping(&self) -> [f32; 3] {
        self.fraction_at(255)
    }
}

/// The renders behind a reveal, and the view made from them.
struct RevealPanes {
    first: Option<Pane>,
    second: Option<Pane>,
    output: Option<Pane>,
    pass: RevealPass,
    /// The device the pass was built for. A different one means a new window after a loss.
    context: Arc<GpuContext>,
    kind: Option<RevealKind>,
    combined: Option<(RevealKind, [u64; 2], [u32; 2])>,
}

#[derive(Default)]
pub struct ViewRenderer {
    /// Set while a reveal stands in for the photo, so the photo itself isn't rendered unseen.
    pub holding_reveal: bool,
    /// How long the last reveal took to render and combine, for measuring.
    pub reveal_time: Duration,
    reveal: Option<RevealPanes>,
    after: Option<Pane>,
    before: Option<Pane>,
    histogram_target: Option<ViewTarget>,
    histogram_key: Option<HistogramKey>,
    histogram: Option<Histogram>,
    /// The count the GPU is still working on, and the key it was started for.
    histogram_pending: Option<(PendingHistogram, HistogramKey)>,
    histogram_time: f64,
    renders: u64,
}

/// What a render left for later.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOutcome {
    /// A zoomed view is still sharpening, so the next frame has work to do.
    pub refining: bool,
    /// Seconds until the histogram should catch up, or be looked at again.
    pub histogram_due_in: Option<f64>,
}

impl ViewRenderer {
    /// Renders the panes if needed, and says what's still outstanding.
    pub fn update(
        &mut self,
        state: &RenderState,
        live: &mut LivePhoto,
        after: &PaneRequest,
        before: Option<&PaneRequest>,
        now: f64,
    ) -> Result<RenderOutcome, EngineError> {
        live.session.begin_frame()?;
        Pane::ensure(&mut self.after, state, live, after.size);
        let mut refining = false;
        if let Some(pane) = &mut self.after
            && !self.holding_reveal
        {
            self.renders += u64::from(pane.render(live, after)?);
            refining |= !pane.complete;
        }
        if let Some(request) = before {
            Pane::ensure(&mut self.before, state, live, request.size);
            if let Some(pane) = &mut self.before {
                self.renders += u64::from(pane.render(live, request)?);
                refining |= !pane.complete;
            }
        }
        let histogram_due_in = self.update_histogram(live, after, now)?;
        Ok(RenderOutcome {
            refining,
            histogram_due_in,
        })
    }

    /// The histogram always measures the whole photo, whatever the viewport is zoomed to,
    /// so it renders from a small target of its own. It shows the proof when there is one,
    /// which is how a photo's distribution looks in the target space, but never the warning
    /// colour, which isn't part of the photo.
    fn update_histogram(
        &mut self,
        live: &mut LivePhoto,
        request: &PaneRequest,
        now: f64,
    ) -> Result<Option<f64>, EngineError> {
        let recipe = &request.recipe;
        if let Some((pending, _)) = &self.histogram_pending {
            return Ok(match pending.poll(&live.session.engine.ctx)? {
                Some(bins) => {
                    let (_, key) = self.histogram_pending.take().ok_or(EngineError::Gpu("histogram lost".into()))?;
                    self.histogram = Some(Histogram::new(bins));
                    self.histogram_key = Some(key);
                    // The panel that draws it may already have been drawn this frame.
                    Some(0.0)
                }
                None => Some(HISTOGRAM_POLL),
            });
        }
        let proof = request.proof.clone().map(|proof| Proof { gamut_warning: false, ..proof });
        let unchanged = self
            .histogram_key
            .as_ref()
            .is_some_and(|(serial, last, last_proof)| *serial == live.serial && last == recipe && *last_proof == proof);
        if unchanged {
            return Ok(None);
        }
        let wait = self.histogram_time + HISTOGRAM_INTERVAL - now;
        if wait > 0.0 {
            return Ok(Some(wait));
        }
        let [width, height] = live.session.output_size(recipe).map(|side| side as f32);
        let scale = HISTOGRAM_EDGE / width.max(height).max(1.0);
        let size = [((width * scale) as u32).max(1), ((height * scale) as u32).max(1)];
        let target = match self.histogram_target.take() {
            Some(target) if [target.width, target.height] == size => target,
            _ => live.session.view_target(size[0], size[1]),
        };
        let view = ViewRequest {
            proof: proof.clone(),
            ..ViewRequest::default()
        };
        live.session.render_queued(recipe, &view, &target)?;
        let pending = live.session.histogram_queued(&target)?;
        self.histogram_target = Some(target);
        self.histogram_pending = Some((pending, (live.serial, recipe.clone(), proof)));
        self.histogram_time = now;
        Ok(Some(HISTOGRAM_POLL))
    }

    /// Makes the view a reveal shows in place of the photo, from the same region and size as
    /// `request`. Returns its texture and whether it is still sharpening.
    pub fn reveal(
        &mut self,
        state: &RenderState,
        live: &mut LivePhoto,
        request: &PaneRequest,
        reveal: &Reveal,
    ) -> Result<(egui::TextureId, bool), EngineError> {
        let context = &live.session.engine.ctx;
        if self.reveal.as_ref().is_some_and(|panes| !Arc::ptr_eq(&panes.context, context)) {
            self.reveal = None;
        }
        let started = Instant::now();
        let panes = self.reveal.get_or_insert_with(|| RevealPanes {
            first: None,
            second: None,
            output: None,
            pass: RevealPass::new(context),
            context: context.clone(),
            kind: None,
            combined: None,
        });
        let kind = reveal.kind;
        if panes.kind != Some(kind) {
            for pane in [&mut panes.first, &mut panes.second].into_iter().flatten() {
                pane.complete = false;
            }
            panes.kind = Some(kind);
        }
        let plain = |recipe: &Recipe| PaneRequest {
            recipe: recipe.clone(),
            clipping: false,
            mask_overlay: None,
            proof: None,
            ..request.clone()
        };
        let (first, second) = match kind {
            RevealKind::Area | RevealKind::Fine => (&reveal.neutral, Some(&reveal.pushed)),
            RevealKind::Halo => (&reveal.current, Some(&reveal.neutral)),
            _ => (&reveal.current, None),
        };
        Pane::ensure(&mut panes.first, state, live, request.size);
        let mut refining = false;
        if let Some(pane) = &mut panes.first {
            live.session.show_sharpen_mask = kind == RevealKind::SharpenMask;
            let rendered = pane.render(live, &plain(first));
            live.session.show_sharpen_mask = false;
            self.renders += u64::from(rendered?);
            refining |= !pane.complete;
        }
        if let Some(recipe) = second {
            Pane::ensure(&mut panes.second, state, live, request.size);
            if let Some(pane) = &mut panes.second {
                self.renders += u64::from(pane.render(live, &plain(recipe))?);
                refining |= !pane.complete;
            }
        }
        let Some(first) = &panes.first else {
            return Err(EngineError::Gpu("no reveal render".into()));
        };
        if !RevealPass::combines(kind) {
            self.reveal_time = started.elapsed();
            return Ok((first.texture, refining));
        }
        Pane::ensure(&mut panes.output, state, live, request.size);
        let (Some(first), Some(output)) = (&panes.first, &panes.output) else {
            return Err(EngineError::Gpu("no reveal view".into()));
        };
        let second = second.and(panes.second.as_ref()).unwrap_or(first);
        let key = (kind, [first.stamp, second.stamp], request.size);
        let texture = output.texture;
        if panes.combined != Some(key) || !output.complete {
            panes
                .pass
                .run(&live.session.engine.ctx, kind, &first.target, &second.target, &output.target)?;
            panes.combined = Some(key);
            if let Some(output) = &mut panes.output {
                output.complete = true;
            }
        }
        self.reveal_time = started.elapsed();
        Ok((texture, refining))
    }

    /// Renders everything again, for when something outside the recipe has changed the photo.
    pub fn invalidate(&mut self) {
        for pane in [&mut self.after, &mut self.before].into_iter().flatten() {
            pane.complete = false;
        }
        if let Some(panes) = &mut self.reveal {
            for pane in [&mut panes.first, &mut panes.second].into_iter().flatten() {
                pane.complete = false;
            }
        }
        self.histogram_key = None;
        self.histogram_pending = None;
    }

    /// How many times a view has gone to the GPU.
    pub fn renders(&self) -> u64 {
        self.renders
    }

    pub fn after_texture(&self) -> Option<egui::TextureId> {
        self.after.as_ref().map(|pane| pane.texture)
    }

    pub fn before_texture(&self) -> Option<egui::TextureId> {
        self.before.as_ref().map(|pane| pane.texture)
    }

    pub fn histogram(&self) -> Option<&Histogram> {
        self.histogram.as_ref()
    }

    /// Forgets the histogram for a new photo. The new one waits a beat, so the switch itself
    /// is as quick as it can be.
    pub fn clear_histogram(&mut self, now: f64) {
        self.histogram = None;
        self.histogram_key = None;
        self.histogram_pending = None;
        self.histogram_time = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_is_reported_per_channel() {
        let mut bins = vec![0u32; 768];
        bins[100] = 90;
        bins[0] = 10;
        bins[256 + 255] = 45;
        let histogram = Histogram::new(bins);
        assert_eq!(histogram.total, 100);
        assert_eq!(histogram.shadow_clipping()[0], 0.1);
        assert_eq!(histogram.highlight_clipping()[1], 0.45);
        assert_eq!(histogram.highlight_clipping()[2], 0.0);
    }
}
