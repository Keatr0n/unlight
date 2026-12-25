//! The one compute pass behind Alt reveals: it reads the renders a reveal asked for and writes
//! the view that stands in for the photo.

use crate::reveal::RevealKind;
use unlight_engine::{GpuContext, ViewTarget};
use wgpu::util::DeviceExt;

const WORKGROUP_EDGE: u32 = 16;
/// Display values of difference that fill the view, for controls that move whole tones, and
/// for those that only touch fine detail. Fixed, so the brightness of a view means the same
/// thing from one frame of a drag to the next.
const AREA_GAIN: f32 = 2.5;
const FINE_GAIN: f32 = 8.0;
const HALO_GAIN: f32 = 5.0;

#[derive(Clone, Copy)]
#[repr(u32)]
enum Mode {
    Difference = 0,
    Highlights = 1,
    Shadows = 2,
    Luminance = 3,
    Halo = 4,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    mode: u32,
    gain: f32,
}

fn bytes(params: &Params) -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&params.mode.to_le_bytes());
    out[4..].copy_from_slice(&params.gain.to_le_bytes());
    out
}

/// How a kind is combined, or `None` for the kinds that are a render shown as it is.
fn mode_for(kind: RevealKind) -> Option<(Mode, f32)> {
    match kind {
        RevealKind::Area => Some((Mode::Difference, AREA_GAIN)),
        RevealKind::Fine => Some((Mode::Difference, FINE_GAIN)),
        RevealKind::Highlights => Some((Mode::Highlights, 1.0)),
        RevealKind::Shadows => Some((Mode::Shadows, 1.0)),
        RevealKind::Luminance => Some((Mode::Luminance, 1.0)),
        RevealKind::Halo => Some((Mode::Halo, HALO_GAIN)),
        RevealKind::SharpenMask => None,
    }
}

pub struct RevealPass {
    pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
}

impl RevealPass {
    pub fn new(context: &GpuContext) -> Self {
        let device = &context.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("reveal"),
            source: wgpu::ShaderSource::Wgsl(include_str!("reveal.wgsl").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("reveal"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("reveal params"),
            contents: &bytes(&Params { mode: 0, gain: 1.0 }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self { pipeline, params }
    }

    pub fn combines(kind: RevealKind) -> bool {
        mode_for(kind).is_some()
    }

    /// Writes the view for `kind` into `output`. `second` is only read by the kinds that
    /// compare two renders, and `first` stands in for it otherwise.
    pub fn run(
        &self,
        context: &GpuContext,
        kind: RevealKind,
        first: &ViewTarget,
        second: &ViewTarget,
        output: &ViewTarget,
    ) -> unlight_engine::Result<()> {
        let Some((mode, gain)) = mode_for(kind) else {
            return Ok(());
        };
        let (device, queue) = (&context.device, &context.queue);
        queue.write_buffer(&self.params, 0, &bytes(&Params { mode: mode as u32, gain }));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("reveal"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&first.view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&second.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&output.view) },
                wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("reveal"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(
                output.width.div_ceil(WORKGROUP_EDGE),
                output.height.div_ceil(WORKGROUP_EDGE),
                1,
            );
        }
        queue.submit([encoder.finish()]);
        context.wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_but_the_mask_is_combined_on_the_gpu() {
        assert!(RevealPass::combines(RevealKind::Area));
        assert!(RevealPass::combines(RevealKind::Halo));
        assert!(!RevealPass::combines(RevealKind::SharpenMask));
    }

    #[test]
    fn parameters_are_laid_out_as_the_shader_reads_them() {
        let packed = bytes(&Params { mode: 4, gain: 2.0 });
        assert_eq!(u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]), 4);
        assert_eq!(f32::from_le_bytes([packed[4], packed[5], packed[6], packed[7]]), 2.0);
    }
}
