//! Full-resolution rendering on a dedicated device. A lost device only costs the tile in
//! flight: a fresh device takes over and already-finished tiles are kept.

use crate::{
    error::{EngineError, Result},
    gpu::GpuContext,
    params::MAX_TILE_EDGE,
    pipelines::{Engine, Precision},
    scheduler::{SchedulerConfig, Tile, TileScheduler},
    masks::MaskRasterSource,
    session::{SceneViews, Session},
    tools,
};
use rayon::prelude::*;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
use unlight_color::output::OutputSpace;
use unlight_raw::RawImage;
use unlight_recipe::Recipe;

const RGBA32F_BYTES: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaultInjection {
    None,
    /// Lose the device once, after this many develop tiles.
    LoseDeviceOnceAfter(u32),
    /// Lose the device on every attempt, after this many develop tiles.
    LoseDeviceAlwaysAfter(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct ExportOptions {
    pub precision: Precision,
    pub output_space: OutputSpace,
    pub schedule: SchedulerConfig,
    pub max_recoveries: u32,
    pub fault: FaultInjection,
    /// Where `MaskShape::Raster` finds its data.
    pub mask_rasters: Option<&'static dyn MaskRasterSource>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            precision: Precision::F32,
            output_space: OutputSpace::Srgb,
            schedule: SchedulerConfig::BACKGROUND,
            max_recoveries: 3,
            fault: FaultInjection::None,
            mask_rasters: None,
        }
    }
}

/// Interleaved RGB, encoded for the requested output space.
#[derive(Clone, Debug)]
pub struct ExportedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<f32>,
    pub device_losses: u32,
    pub tiles: u32,
    pub stages: StageTimes,
}

/// Where the render spent its time, summed over attempts.
#[derive(Clone, Copy, Debug, Default)]
pub struct StageTimes {
    /// Device, pipelines, upload and preview pyramid.
    pub open: Duration,
    /// Demosaic, repairs and noise reduction on the whole frame.
    pub prepare: Duration,
    /// Tiles through the GPU and back into the pixel buffer.
    pub tiles: Duration,
}

struct Attempt<'a> {
    raw: &'a RawImage,
    recipe: &'a Recipe,
    options: &'a ExportOptions,
    lose_after: Option<u32>,
    denoised_scene: Option<&'a [[f32; 4]]>,
    cancel: Option<&'a AtomicBool>,
}

fn copy_tile(pixels: &mut [f32], image_width: u32, tile: Tile, stride: u32, data: &[u8]) {
    let image_width = image_width as usize;
    let tile_width = tile.width as usize;
    let rows = pixels.par_chunks_mut(image_width * 3).skip(tile.y as usize).take(tile.height as usize);
    rows.enumerate().for_each(|(row, line)| {
        let start = row * stride as usize;
        let source = &data[start..start + tile_width * RGBA32F_BYTES as usize];
        let target = &mut line[tile.x as usize * 3..(tile.x as usize + tile_width) * 3];
        for (pixel, texel) in target.as_chunks_mut::<3>().0.iter_mut().zip(source.as_chunks::<16>().0) {
            let values: &[f32] = bytemuck::cast_slice(texel.as_slice());
            pixel.copy_from_slice(&values[..3]);
        }
    });
}

/// A tile submitted to the GPU whose pixels haven't been collected yet.
struct InFlight {
    tile: Tile,
    slot: usize,
    submission: wgpu::SubmissionIndex,
    mapped: Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
}

fn cancelled(flag: Option<&AtomicBool>) -> bool {
    flag.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Waits for one tile, copies it out of its readback buffer and unmaps the buffer. Only that
/// tile's submission is waited for, so the tile queued behind it keeps the GPU busy meanwhile.
fn collect(
    engine: &Engine,
    flight: &InFlight,
    readback: &wgpu::Buffer,
    pixels: &mut [f32],
    image_width: u32,
) -> Result<()> {
    engine.ctx.wait_for(flight.submission.clone())?;
    let gpu_error = |message: String| EngineError::Gpu(message);
    let mapped = match flight.mapped.try_recv() {
        Ok(result) => result,
        Err(_) => {
            engine.ctx.wait()?;
            flight.mapped.recv().map_err(|error| gpu_error(error.to_string()))?
        }
    };
    mapped.map_err(|error| gpu_error(error.to_string()))?;
    let view = readback.slice(..).get_mapped_range().map_err(|error| gpu_error(error.to_string()))?;
    copy_tile(pixels, image_width, flight.tile, MAX_TILE_EDGE * RGBA32F_BYTES, &view);
    drop(view);
    readback.unmap();
    Ok(())
}

struct TileJob<'a> {
    develop: &'a wgpu::BindGroup,
    sharpen: &'a wgpu::BindGroup,
    finish: &'a wgpu::BindGroup,
    finish_params: &'a crate::params::FinishParams,
    output: &'a wgpu::Texture,
}

/// Queues one tile's passes and its copy into `readback`, and asks for it to be mapped.
fn submit_tile(
    session: &Session,
    job: &TileJob,
    tile: Tile,
    slot: usize,
    readback: &wgpu::Buffer,
) -> InFlight {
    let engine = &session.engine;
    let pad = Session::pad();
    engine.write_tile(&session.tile_params(tile, pad));
    let mut encoder = engine.encoder();
    let padded = [tile.width + 2 * pad, tile.height + 2 * pad];
    let inner = [tile.width, tile.height];
    let pipelines = &engine.pipelines;
    engine.dispatch(&mut encoder, &pipelines.develop, job.develop, padded, "develop", None);
    if job.finish_params.sharpen_amount > 0.0 || job.finish_params.local_detail > 0.0 {
        engine.dispatch(&mut encoder, &pipelines.sharpen_rows, job.sharpen, padded, "sharpen rows", None);
    }
    engine.dispatch(&mut encoder, &pipelines.finish_export, job.finish, inner, "finish", None);
    encoder.copy_texture_to_buffer(
        job.output.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(MAX_TILE_EDGE * RGBA32F_BYTES),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d { width: tile.width, height: tile.height, depth_or_array_layers: 1 },
    );
    let submission = engine.ctx.queue.submit([encoder.finish()]);
    let (sender, mapped) = mpsc::channel();
    readback.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    InFlight { tile, slot, submission, mapped }
}

/// Renders every remaining tile of the scheduler. Two readback buffers let the CPU copy one
/// tile out while the GPU works on the next. A lost device puts both tiles back.
fn render_tiles(
    attempt: &Attempt,
    session: &Session,
    job: &TileJob,
    scheduler: &mut TileScheduler,
    pixels: &mut [f32],
    output_width: u32,
    completed: &mut u32,
) -> Result<()> {
    let engine = &session.engine;
    let readbacks: [wgpu::Buffer; 2] = std::array::from_fn(|_| {
        engine.ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("export readback"),
            size: u64::from(MAX_TILE_EDGE * RGBA32F_BYTES) * u64::from(MAX_TILE_EDGE),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    });
    let mut submitted = 0u32;
    let mut queue: std::collections::VecDeque<InFlight> = Default::default();
    let mut last_done = Instant::now();
    let fail = |scheduler: &mut TileScheduler, queue: &std::collections::VecDeque<InFlight>, error| {
        for flight in queue {
            scheduler.requeue(flight.tile);
        }
        Err(error)
    };
    loop {
        if cancelled(attempt.cancel) {
            return Err(EngineError::Cancelled);
        }
        if queue.len() < 2
            && let Some(tile) = scheduler.next_tile()
        {
            if attempt.lose_after == Some(submitted) {
                engine.ctx.simulate_device_loss();
            }
            let slot = submitted as usize % 2;
            submitted += 1;
            if queue.is_empty() {
                last_done = Instant::now();
            }
            queue.push_back(submit_tile(session, job, tile, slot, &readbacks[slot]));
            if queue.len() < 2 {
                continue;
            }
        }
        let Some(flight) = queue.front() else { return Ok(()) };
        if let Err(error) = collect(engine, flight, &readbacks[flight.slot], pixels, output_width) {
            return fail(scheduler, &queue, error);
        }
        let done = Instant::now();
        scheduler.record(flight.tile, done.duration_since(last_done));
        last_done = done;
        queue.pop_front();
        *completed += 1;
    }
}

fn run_attempt(
    engine: Engine,
    attempt: &Attempt,
    scheduler: &mut TileScheduler,
    pixels: &mut [f32],
    completed: &mut u32,
    stages: &mut StageTimes,
) -> Result<Engine> {
    let (raw, recipe) = (attempt.raw, attempt.recipe);
    let opening = Instant::now();
    let schedule = attempt.options.schedule;
    let mut session = Session::open(engine, raw, recipe)?;
    session.set_mask_rasters(attempt.options.mask_rasters);
    session.sync(recipe)?;
    let [output_width, output_height] = session.output_size(recipe);
    stages.open += opening.elapsed();

    let preparing = Instant::now();
    let image = session.engine.storage_texture(
        "scene image",
        [raw.width, raw.height, 1],
        1,
        attempt.options.precision.format(),
    );
    let image_view = image.create_view(&Default::default());
    session.engine.demosaic(&session.source, &image_view, schedule)?;
    let repaired = session.repaired_image(&image_view, schedule)?;
    let rawer = repaired.as_ref().unwrap_or(&image_view);
    let denoised = match attempt.denoised_scene {
        Some(scene) => Some(session.engine.upload_scene(scene, [raw.width, raw.height])),
        None => session.denoise_image(&recipe.detail.noise_reduction, rawer, schedule)?,
    };
    let cleaner = session.cleaner_image(recipe, rawer, schedule)?;
    let scene_view = denoised.as_ref().unwrap_or(rawer);
    let scene = SceneViews { image: scene_view, cleaner: cleaner.as_ref().unwrap_or(scene_view), rawer };

    let aspect = raw.width as f32 / raw.height as f32;
    let step = [1.0 / output_width as f32, 1.0 / output_height as f32];
    let mut develop = tools::develop_params(&session.source, recipe, &session.stats, &session.optics);
    develop.view_step = step;
    let mut finish = tools::finish_params(recipe, aspect, 1.0);
    tools::apply_output_space(&mut finish, attempt.options.output_space);
    finish.view_step = step;
    finish.dither = 0.0;
    session.apply_masks(recipe, &mut develop, &mut finish, 1.0);
    session.write_develop(&develop, &finish);

    let developed = session.develop_tile_view();
    let blurred_rows = session.develop_tile_view();
    let local_results = session.local_tile_view();
    let tile_output = session.engine.storage_texture(
        "export tile",
        [MAX_TILE_EDGE, MAX_TILE_EDGE, 1],
        1,
        wgpu::TextureFormat::Rgba32Float,
    );
    let tile_view = tile_output.create_view(&Default::default());
    let develop_group = session.develop_group(&scene, &developed, &local_results);
    let sharpen_group = session.sharpen_group(&developed, &blurred_rows);
    let finish_group = session.finish_group(
        &session.engine.pipelines.finish_export,
        &developed,
        &blurred_rows,
        &local_results,
        &tile_view,
    );
    stages.prepare += preparing.elapsed();

    let tiling = Instant::now();
    let job = TileJob {
        develop: &develop_group,
        sharpen: &sharpen_group,
        finish: &finish_group,
        finish_params: &finish,
        output: &tile_output,
    };
    render_tiles(attempt, &session, &job, scheduler, pixels, output_width, completed)?;
    stages.tiles += tiling.elapsed();
    Ok(session.into_engine())
}

/// The photo after demosaicing and repairs but before noise reduction, as linear RGBA, for a
/// denoiser that runs outside the engine.
pub fn read_scene(raw: &RawImage, recipe: &Recipe) -> Result<Vec<[f32; 4]>> {
    let schedule = SchedulerConfig::BACKGROUND;
    let engine = Engine::new(GpuContext::new()?, Precision::F32)?;
    let mut session = Session::open(engine, raw, recipe)?;
    session.sync(recipe)?;
    let size = [raw.width, raw.height];
    let image = session.engine.storage_texture("scene image", [size[0], size[1], 1], 1, Precision::F32.format());
    let view = image.create_view(&Default::default());
    session.engine.demosaic(&session.source, &view, schedule)?;
    let repaired = session.repaired_image(&view, schedule)?;
    session.engine.read_scene(repaired.as_ref().unwrap_or(&view).texture(), size)
}

/// A small copy of a photo, from its preview pyramid.
#[derive(Clone, Debug)]
pub struct ReducedScene {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 3]>,
}

/// The photo at a long edge of `max_edge` or less, or the pyramid's smallest level if that's
/// bigger, on the same scale and in the same colour as `read_scene` but without paying for a
/// demosaic. It comes from a device of its own, so a merge can't disturb the editor.
pub fn read_reduced(raw: &RawImage, max_edge: u32) -> Result<ReducedScene> {
    let schedule = SchedulerConfig::BACKGROUND;
    let engine = Engine::new(GpuContext::new()?, Precision::F32)?;
    let source = engine.load(raw, schedule)?;
    let preview = engine.build_preview(&source, schedule)?;
    let last = preview.levels - 1;
    let level = (0..last).find(|&level| preview.width.max(preview.height) >> level <= max_edge).unwrap_or(last);
    let (width, height) = ((preview.width >> level).max(1), (preview.height >> level).max(1));
    let pixels = engine.read_preview_region(&preview, level, [0, 0, width, height])?;
    Ok(ReducedScene { width, height, pixels })
}

/// Renders a photo at full resolution, recovering from lost devices along the way.
pub fn export(raw: &RawImage, recipe: &Recipe, options: &ExportOptions) -> Result<ExportedImage> {
    ExportEngine::new().render(raw, recipe, options, None, None)
}

/// Like `export`, with `denoised_scene` taking the place of the engine's noise reduction. It is
/// a result of processing what `read_scene` returned.
pub fn export_with_scene(
    raw: &RawImage,
    recipe: &Recipe,
    options: &ExportOptions,
    denoised_scene: &[[f32; 4]],
) -> Result<ExportedImage> {
    ExportEngine::new().render(raw, recipe, options, Some(denoised_scene), None)
}

/// A device and its compiled pipelines, kept from one photo to the next. A batch pays for them
/// once; a lost device is replaced and costs only the photo in flight.
#[derive(Default)]
pub struct ExportEngine {
    engine: Option<Engine>,
}

impl ExportEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the device ahead of the first photo, so that it can overlap decoding.
    pub fn warm(&mut self, precision: Precision) -> Result<()> {
        let engine = self.take(precision)?;
        self.engine = Some(engine);
        Ok(())
    }

    fn take(&mut self, precision: Precision) -> Result<Engine> {
        match self.engine.take() {
            Some(engine) if engine.precision == precision && !engine.ctx.is_lost() => Ok(engine),
            _ => Engine::new(GpuContext::new()?, precision),
        }
    }

    /// Renders one photo. `cancel` is looked at between tiles and ends the render with
    /// `EngineError::Cancelled`.
    pub fn render(
        &mut self,
        raw: &RawImage,
        recipe: &Recipe,
        options: &ExportOptions,
        denoised_scene: Option<&[[f32; 4]]>,
        cancel: Option<&AtomicBool>,
    ) -> Result<ExportedImage> {
        let schedule = SchedulerConfig {
            max_edge: options.schedule.max_edge.min(MAX_TILE_EDGE),
            ..options.schedule
        };
        let crop = &recipe.crop;
        let width = (((crop.right - crop.left) * raw.width as f32).round() as u32).max(1);
        let height = (((crop.bottom - crop.top) * raw.height as f32).round() as u32).max(1);
        let mut scheduler = TileScheduler::new(width, height, schedule);
        let mut pixels = vec![0.0f32; width as usize * height as usize * 3];
        let mut tiles = 0;
        let mut device_losses = 0;
        let mut stages = StageTimes::default();

        loop {
            if cancelled(cancel) {
                return Err(EngineError::Cancelled);
            }
            let lose_after = match options.fault {
                FaultInjection::None => None,
                FaultInjection::LoseDeviceOnceAfter(count) => (device_losses == 0).then_some(count),
                FaultInjection::LoseDeviceAlwaysAfter(count) => Some(count),
            };
            let attempt = Attempt { raw, recipe, options, lose_after, denoised_scene, cancel };
            let started = Instant::now();
            let engine = self.take(options.precision)?;
            stages.open += started.elapsed();
            match run_attempt(engine, &attempt, &mut scheduler, &mut pixels, &mut tiles, &mut stages) {
                Ok(engine) => {
                    self.engine = Some(engine);
                    return Ok(ExportedImage { width, height, pixels, device_losses, tiles, stages });
                }
                Err(EngineError::DeviceLost(_)) if device_losses < options.max_recoveries => {
                    device_losses += 1;
                }
                Err(EngineError::DeviceLost(_)) => {
                    return Err(EngineError::RecoveryExhausted(device_losses + 1));
                }
                Err(error) => return Err(error),
            }
        }
    }
}
