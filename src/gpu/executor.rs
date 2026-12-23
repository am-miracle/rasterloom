//! executes the connected render pass and reads back the preview image

use std::{sync::OnceLock, time::Duration};

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BufferDescriptor, BufferUsages, Color,
    CommandEncoderDescriptor, Extent3d, LoadOp, MapMode, Operations, PollType,
    RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TextureFormat, TextureViewDescriptor,
};

use crate::graph::{PARAMS_MAX, Param};

use super::{
    compiler::{GLOBALS_BYTES, GLOBALS_SIZE, PARAMS_BYTES, PARAMS_SIZE},
    context::{Gpu, Targets},
};

pub(super) const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
pub(crate) const PREVIEW_FORMAT: &str = "Bgra8Unorm";
// wgpu requires each copied row to start on a 256 byte boundary
const ROW_ALIGN: u32 = 256;
const SIZE_RANGE: [u32; 2] = [64, 2048];
pub(crate) const DEFAULT_SIZE: (u32, u32) = (512, 320);

/// What the preview feeds a shader's uniform blocks for one frame.
#[derive(Clone, Copy)]
pub(crate) struct Uniforms<'params> {
    pub(crate) time: f32,
    pub(crate) params: &'params [Param],
}

pub(crate) struct Preview {
    pub image: RenderImage,
    pub animated: bool,
    pub elapsed: Duration,
    pub size: (u32, u32),
    pub readback_bytes: u32,
}

/// Clamp a measured pane to something the readback can carry, keeping the
/// width even so the padded row maths stays tidy.
pub(crate) fn preview_size(width: u32, height: u32) -> (u32, u32) {
    (
        width.clamp(SIZE_RANGE[0], SIZE_RANGE[1]) & !1,
        height.clamp(SIZE_RANGE[0], SIZE_RANGE[1]) & !1,
    )
}

#[derive(Default)]
pub(crate) struct PreviewRenderer {
    gpu: OnceLock<Result<Gpu, String>>,
}

impl PreviewRenderer {
    pub(crate) fn render(
        &self,
        source: &str,
        uniforms: Uniforms<'_>,
        size: (u32, u32),
    ) -> Result<Preview, String> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        let started = std::time::Instant::now();
        let mut preview = render(gpu, source, uniforms, preview_size(size.0, size.1))?;
        preview.elapsed = started.elapsed();
        Ok(preview)
    }

    /// Compile without drawing, so a hidden preview still reports errors.
    pub(crate) fn validate(&self, source: &str) -> Result<(), String> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        gpu.compiler
            .compile(&gpu.device, source, FORMAT)
            .map(|_| ())
    }

    pub(crate) fn adapter(&self) -> Option<&str> {
        match self.gpu.get()? {
            Ok(gpu) => Some(&gpu.adapter),
            Err(_) => None,
        }
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "the preview is clamped to 2048 px a side, exact in f32"
)]
fn globals(time: f32, size: (u32, u32)) -> [u8; GLOBALS_BYTES] {
    let mut bytes = [0; GLOBALS_BYTES];
    bytes[..4].copy_from_slice(&time.to_ne_bytes());
    bytes[8..12].copy_from_slice(&(size.0 as f32).to_ne_bytes());
    bytes[12..].copy_from_slice(&(size.1 as f32).to_ne_bytes());
    bytes
}

// slot order is the order the inspector declares the struct in, and a shader
// reading fewer slots than the block carries is still valid
fn params(params: &[Param]) -> [u8; PARAMS_BYTES] {
    let mut bytes = [0; PARAMS_BYTES];
    for (slot, param) in params.iter().take(PARAMS_MAX).enumerate() {
        let at = slot * 4;
        bytes[at..at + 4].copy_from_slice(&param.value.to_ne_bytes());
    }
    bytes
}

// rows leave the GPU padded; copy them back down to a tight rgba image
fn tighten(padded: &[u8], row_bytes: u32, padded_row: u32, height: u32) -> Vec<u8> {
    let row = usize::try_from(row_bytes).unwrap_or(0);
    let stride = usize::try_from(padded_row).unwrap_or(0);
    let rows = usize::try_from(height).unwrap_or(0);
    let mut tight = Vec::with_capacity(row * rows);
    for index in 0..rows {
        let start = index * stride;
        tight.extend_from_slice(&padded[start..start + row]);
    }
    tight
}

fn read_back(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    submission: wgpu::SubmissionIndex,
    row_bytes: u32,
    padded_row: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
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
    let tight = tighten(&bytes, row_bytes, padded_row, height);
    drop(bytes);
    buffer.unmap();
    Ok(tight)
}

fn render(
    gpu: &Gpu,
    source: &str,
    uniforms: Uniforms<'_>,
    (width, height): (u32, u32),
) -> Result<Preview, String> {
    let device = &gpu.device;
    let shader = gpu.compiler.compile(device, source, FORMAT)?;
    let row_bytes = width * 4;
    let padded_row = row_bytes.div_ceil(ROW_ALIGN) * ROW_ALIGN;
    let readback_bytes = padded_row * height;

    let block = |label, size| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let globals_block = block("Rasterloom globals", GLOBALS_SIZE);
    let params_block = block("Rasterloom params", PARAMS_SIZE);
    gpu.queue
        .write_buffer(&globals_block, 0, &globals(uniforms.time, (width, height)));
    gpu.queue
        .write_buffer(&params_block, 0, &params(uniforms.params));
    let bindings = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom uniforms"),
        layout: gpu.compiler.uniforms(),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: globals_block.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: params_block.as_entire_binding(),
            },
        ],
    });

    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // the same pane size comes back every frame, so keep the pair around
    let mut lease = gpu.lease(size, u64::from(readback_bytes));
    let Targets { texture, buffer } = lease.targets().clone();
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
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(height),
            },
        },
        size,
    );
    let submission = gpu
        .queue
        .submit([encoder.finish()])
        .ok_or("GPU rejected the preview commands")?;

    // a failure can leave the buffer mapped, so drop it rather than unmap
    let tight = match read_back(device, &buffer, submission, row_bytes, padded_row, height) {
        Ok(tight) => tight,
        Err(error) => {
            lease.discard();
            return Err(error);
        }
    };
    let pixels = RgbaImage::from_raw(width, height, tight)
        .ok_or("GPU returned a preview with an unexpected size")?;
    Ok(Preview {
        image: RenderImage::new([Frame::new(pixels)]),
        animated: shader.animated,
        elapsed: Duration::ZERO,
        size: (width, height),
        readback_bytes,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{gpu::compiler::params_declaration, graph::Project};

    fn at(time: f32) -> Uniforms<'static> {
        Uniforms { time, params: &[] }
    }

    fn param(name: &str, value: f32) -> Param {
        Param {
            name: name.to_owned(),
            value,
            min: 0.0,
            max: 1.0,
        }
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn renders_the_gradient_and_recovers_after_a_shader_error() {
        let project = Project::new();
        let source = project.source(project.output().unwrap()).unwrap();
        let renderer = PreviewRenderer::default();
        let preview = renderer.render(source, at(0.0), DEFAULT_SIZE).unwrap();
        assert!(!preview.animated, "the gradient does not bind Globals");
        let bytes = preview.image.as_bytes(0).unwrap();
        let first = &bytes[..4];
        let right = usize::try_from(DEFAULT_SIZE.0 * 4 - 4).unwrap_or(0);
        assert_eq!(preview.size, DEFAULT_SIZE);
        assert_eq!(
            bytes.len(),
            usize::try_from(DEFAULT_SIZE.0 * DEFAULT_SIZE.1 * 4).unwrap_or(0)
        );
        assert!(first[0] > first[2], "left edge should be blue");
        assert!(
            bytes[right + 2] > bytes[right],
            "right edge should be amber"
        );

        assert!(
            renderer
                .render("@fragment fn", at(0.0), DEFAULT_SIZE)
                .is_err()
        );
        assert!(renderer.render(source, at(0.0), DEFAULT_SIZE).is_ok());
    }

    // overlapping renders used to share one pooled buffer
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn overlapping_renders_do_not_share_a_readback_buffer() {
        let project = Project::new();
        let source = project
            .source(project.output().unwrap())
            .unwrap()
            .to_owned();
        let renderer = Arc::new(PreviewRenderer::default());
        let threads: Vec<_> = (0_u8..4)
            .map(|_| {
                let renderer = Arc::clone(&renderer);
                let source = source.clone();
                std::thread::spawn(move || {
                    (0_u8..3)
                        .map(|frame| {
                            renderer
                                .render(&source, at(f32::from(frame)), DEFAULT_SIZE)
                                .map(|preview| preview.size)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for thread in threads {
            for outcome in thread.join().expect("render thread panicked") {
                assert_eq!(outcome.as_ref().ok(), Some(&DEFAULT_SIZE), "{outcome:?}");
            }
        }
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn reads_back_a_width_whose_rows_need_padding() {
        // 300 px is 1200 bytes a row, which the GPU pads out to 1280
        let size = (300, 200);
        let project = Project::new();
        let source = project.source(project.output().unwrap()).unwrap();
        let preview = PreviewRenderer::default()
            .render(source, at(0.0), size)
            .unwrap();
        let bytes = preview.image.as_bytes(0).unwrap();
        assert_eq!(preview.size, size);
        assert_eq!(bytes.len(), 300 * 200 * 4, "padding should be stripped");
        assert_eq!(preview.readback_bytes, 1280 * 200);
        // the gradient starts blue on the left and ends amber on the right
        let last = bytes.len() - 4;
        assert!(bytes[0] > bytes[2], "left edge should be blue");
        assert!(bytes[last + 2] > bytes[last], "right edge should be amber");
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
        let first = renderer.render(source, at(0.0), DEFAULT_SIZE).unwrap();
        assert!(first.animated);
        let later = renderer.render(source, at(1.5), DEFAULT_SIZE).unwrap();
        assert_ne!(
            first.image.as_bytes(0).unwrap(),
            later.image.as_bytes(0).unwrap(),
            "advancing the clock should change the frame"
        );
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn the_bundled_preset_renders_against_its_own_params() {
        let project =
            Project::parse(include_str!("../../assets/presets/01_animated_plasma.json")).unwrap();
        let shader = project.output().unwrap();
        let params = project.params_for(shader);
        assert_eq!(params.len(), 2, "the preset ships a Uniform node");
        let uniforms = Uniforms { time: 0.4, params };
        let preview = PreviewRenderer::default()
            .render(project.source(shader).unwrap(), uniforms, DEFAULT_SIZE)
            .unwrap();
        assert!(preview.animated, "the preset binds Globals");
    }

    #[test]
    fn a_params_block_carries_one_value_a_slot_and_zeroes_the_rest() {
        let bytes = params(&[param("warp", 0.25), param("gain", -2.0)]);
        assert_eq!(bytes[..4], 0.25_f32.to_ne_bytes());
        assert_eq!(bytes[4..8], (-2.0_f32).to_ne_bytes());
        assert!(bytes[8..].iter().all(|byte| *byte == 0));

        let overfull: Vec<_> = (0..=PARAMS_MAX)
            .map(|slot| param("p", 1.0 + f32::from(u8::try_from(slot).unwrap_or(0))))
            .collect();
        let bytes = params(&overfull);
        assert_eq!(bytes.len(), PARAMS_BYTES, "the block has a fixed size");
        assert_eq!(bytes[PARAMS_BYTES - 4..], 16.0_f32.to_ne_bytes());
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_shader_reads_the_params_it_was_given() {
        let declaration = params_declaration(&[param("red", 1.0), param("green", 0.0)]).unwrap();
        let source = format!(
            "{declaration}
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
    return vec4<f32>(params.red, params.green, 0.0, 1.0);
}}
"
        );
        let renderer = PreviewRenderer::default();
        let frame = |red: f32| {
            let params = [param("red", red), param("green", 1.0 - red)];
            let uniforms = Uniforms {
                time: 0.0,
                params: &params,
            };
            let preview = renderer.render(&source, uniforms, DEFAULT_SIZE).unwrap();
            assert!(!preview.animated, "binding 1 alone does not run the clock");
            preview.image.as_bytes(0).unwrap().to_vec()
        };
        let red = frame(1.0);
        let green = frame(0.0);
        // gpui reads these bytes in bgra order
        assert_eq!(red[..4], [0, 0, 255, 255], "params.red should fill it");
        assert_eq!(green[..4], [0, 255, 0, 255]);
    }
}
