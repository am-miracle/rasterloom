//! executes the connected render pass and reads back the preview image

use std::{sync::OnceLock, time::Duration};

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BufferDescriptor, BufferUsages, Color,
    CommandEncoderDescriptor, Extent3d, LoadOp, MapMode, Operations, PollType,
    RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
    TextureViewDescriptor,
};

use super::{
    compiler::{GLOBALS_BYTES, GLOBALS_SIZE},
    context::Gpu,
};

const WIDTH: u32 = 512;
const HEIGHT: u32 = 320;
// keep each readback row aligned to 256 bytes
const ROW_BYTES: u32 = WIDTH * 4;

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the preview size is a pair of exact small constants"
)]
const RESOLUTION: [f32; 2] = [WIDTH as f32, HEIGHT as f32];
const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;

pub(crate) struct Preview {
    pub image: RenderImage,
    pub animated: bool,
    pub elapsed: Duration,
}

pub(crate) const PREVIEW_SIZE: (u32, u32) = (WIDTH, HEIGHT);
pub(crate) const PREVIEW_FORMAT: &str = "Bgra8Unorm";
pub(crate) const READBACK_BYTES: u32 = ROW_BYTES * HEIGHT;

#[derive(Default)]
pub(crate) struct PreviewRenderer {
    gpu: OnceLock<Result<Gpu, String>>,
}

impl PreviewRenderer {
    pub(crate) fn render(&self, source: &str, time: f32) -> Result<Preview, String> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        let started = std::time::Instant::now();
        let mut preview = render(gpu, source, time)?;
        preview.elapsed = started.elapsed();
        Ok(preview)
    }

    pub(crate) fn adapter(&self) -> Option<&str> {
        match self.gpu.get()? {
            Ok(gpu) => Some(&gpu.adapter),
            Err(_) => None,
        }
    }
}

fn globals(time: f32) -> [u8; GLOBALS_BYTES] {
    let mut bytes = [0; GLOBALS_BYTES];
    bytes[..4].copy_from_slice(&time.to_ne_bytes());
    bytes[8..12].copy_from_slice(&RESOLUTION[0].to_ne_bytes());
    bytes[12..].copy_from_slice(&RESOLUTION[1].to_ne_bytes());
    bytes
}

fn render(gpu: &Gpu, source: &str, time: f32) -> Result<Preview, String> {
    let device = &gpu.device;
    let shader = gpu.compiler.compile(device, source, FORMAT)?;

    let uniforms = device.create_buffer(&BufferDescriptor {
        label: Some("Rasterloom globals"),
        size: GLOBALS_SIZE,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&uniforms, 0, &globals(time));
    let bindings = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom globals"),
        layout: gpu.compiler.globals(),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: uniforms.as_entire_binding(),
        }],
    });

    let size = Extent3d {
        width: WIDTH,
        height: HEIGHT,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("Rasterloom preview texture"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let buffer = device.create_buffer(&BufferDescriptor {
        label: Some("Rasterloom preview readback"),
        size: u64::from(READBACK_BYTES),
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let view = texture.create_view(&TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&shader.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &buffer,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ROW_BYTES),
                rows_per_image: Some(HEIGHT),
            },
        },
        size,
    );
    let submission = gpu
        .queue
        .submit([encoder.finish()])
        .ok_or("GPU rejected the preview commands")?;
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    slice.map_async(MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    device
        .poll(PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(5)),
        })
        .map_err(|error| error.to_string())?;
    receiver
        .try_recv()
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;

    // gpui reads these bytes in bgra order
    let bytes = slice
        .get_mapped_range()
        .map_err(|error| error.to_string())?;
    let pixels = RgbaImage::from_raw(WIDTH, HEIGHT, bytes.to_vec())
        .ok_or("GPU returned a preview with an unexpected size")?;
    Ok(Preview {
        image: RenderImage::new([Frame::new(pixels)]),
        animated: shader.animated,
        elapsed: Duration::ZERO,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Project;

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn renders_the_gradient_and_recovers_after_a_shader_error() {
        let project = Project::new();
        let source = project.source(project.output().unwrap()).unwrap();
        let renderer = PreviewRenderer::default();
        let preview = renderer.render(source, 0.0).unwrap();
        assert!(!preview.animated, "the gradient does not bind Globals");
        let bytes = preview.image.as_bytes(0).unwrap();
        let first = &bytes[..4];
        let right = usize::try_from(ROW_BYTES - 4).unwrap_or(0);
        assert_eq!(bytes.len(), usize::try_from(READBACK_BYTES).unwrap_or(0));
        assert!(first[0] > first[2], "left edge should be blue");
        assert!(
            bytes[right + 2] > bytes[right],
            "right edge should be amber"
        );

        assert!(renderer.render("@fragment fn", 0.0).is_err());
        assert!(renderer.render(source, 0.0).is_ok());
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_shader_that_binds_globals_animates() {
        let source = r"
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(0.5 + 0.5 * sin(globals.time + uv.x)), 1.0);
}
";
        let renderer = PreviewRenderer::default();
        let first = renderer.render(source, 0.0).unwrap();
        assert!(first.animated);
        let later = renderer.render(source, 1.5).unwrap();
        assert_ne!(
            first.image.as_bytes(0).unwrap(),
            later.image.as_bytes(0).unwrap(),
            "advancing the clock should change the frame"
        );
    }
}
