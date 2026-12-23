//! executes the connected render pass and reads back the preview image

use std::{sync::OnceLock, time::Duration};

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindingResource, BufferDescriptor, BufferUsages, Color,
    CommandEncoderDescriptor, Extent3d, LoadOp, MapMode, Operations, PollType,
    RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TextureFormat, TextureView, TextureViewDescriptor,
};

use crate::graph::{PARAMS_MAX, Param, TEXTURES_MAX};

use super::{
    compiler::{GLOBALS_BYTES, GLOBALS_SIZE, PARAMS_BYTES, PARAMS_SIZE, SAMPLER_BINDING},
    context::{Gpu, Targets},
};

pub(super) const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
pub(crate) const PREVIEW_FORMAT: &str = "Bgra8Unorm";
// wgpu requires each copied row to start on a 256 byte boundary
const ROW_ALIGN: u32 = 256;
const SIZE_RANGE: [u32; 2] = [64, 2048];
pub(crate) const DEFAULT_SIZE: (u32, u32) = (512, 320);

/// One shader the preview renders, in the order it is rendered.
///
/// `inputs` holds, a texture slot, the pass whose frame arrives there. Those
/// index earlier entries of the same list, which is what makes the order the
/// graph was sorted into the contract between `graph::topo` and this module.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pass {
    /// What the diagnostic calls this pass, so an error names a card.
    pub(crate) label: String,
    pub(crate) source: String,
    pub(crate) params: Vec<Param>,
    pub(crate) inputs: Vec<Option<usize>>,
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
        passes: &[Pass],
        time: f32,
        size: (u32, u32),
    ) -> Result<Preview, String> {
        if passes.is_empty() {
            return Err("Nothing is connected to the Output".to_owned());
        }
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        let started = std::time::Instant::now();
        let mut preview = render(gpu, passes, time, preview_size(size.0, size.1))?;
        preview.elapsed = started.elapsed();
        Ok(preview)
    }

    /// Compile without drawing, so a hidden preview still reports errors.
    pub(crate) fn validate(&self, passes: &[Pass]) -> Result<(), String> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        for pass in passes {
            compile(gpu, pass)?;
        }
        Ok(())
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

// a pass names itself in whatever it failed at, so the diagnostic points at a
// card rather than at the graph
fn compile(gpu: &Gpu, pass: &Pass) -> Result<super::compiler::Shader, String> {
    gpu.compiler
        .compile(&gpu.device, &pass.source, FORMAT)
        .map_err(|error| {
            if pass.label.is_empty() {
                error
            } else {
                format!("{}: {error}", pass.label)
            }
        })
}

/// The frames one pass samples, with a blank texture on every slot the graph
/// left empty, so each pass binds the same layout as every other.
fn input_bindings<'frames>(
    gpu: &'frames Gpu,
    pass: &Pass,
    rendered: &'frames [TextureView],
) -> Vec<BindGroupEntry<'frames>> {
    let slots = usize::from(TEXTURES_MAX);
    let mut entries = Vec::with_capacity(slots + 1);
    entries.push(BindGroupEntry {
        binding: SAMPLER_BINDING,
        resource: BindingResource::Sampler(&gpu.sampler),
    });
    for slot in 0..slots {
        let frame = pass
            .inputs
            .get(slot)
            .copied()
            .flatten()
            .and_then(|index| rendered.get(index))
            .unwrap_or(&gpu.blank);
        entries.push(BindGroupEntry {
            // slot 0 is the Params block, so the frames start at binding 1
            binding: u32::try_from(slot + 1).unwrap_or(1),
            resource: BindingResource::TextureView(frame),
        });
    }
    entries
}

/// What one pass of the chain draws with: its two uniform blocks, the frames
/// already rendered, and the texture it renders into.
#[derive(Clone, Copy)]
struct Written<'frame> {
    globals: &'frame wgpu::Buffer,
    params: &'frame wgpu::Buffer,
    read: &'frame [TextureView],
    into: &'frame TextureView,
}

fn draw(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pass: &Pass,
    shader: &super::compiler::Shader,
    written: Written<'_>,
) {
    let device = &gpu.device;
    let uniforms = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom uniforms"),
        layout: gpu.compiler.uniforms(),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: written.globals.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: written.params.as_entire_binding(),
            },
        ],
    });
    let inputs = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom inputs"),
        layout: gpu.compiler.inputs(),
        entries: &input_bindings(gpu, pass, written.read),
    });
    let mut drawing = encoder.begin_render_pass(&RenderPassDescriptor {
        color_attachments: &[Some(RenderPassColorAttachment {
            view: written.into,
            depth_slice: None,
            resolve_target: None,
            ops: Operations {
                load: LoadOp::Clear(Color::BLACK),
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    drawing.set_pipeline(&shader.pipeline);
    drawing.set_bind_group(0, &uniforms, &[]);
    drawing.set_bind_group(1, &inputs, &[]);
    drawing.draw(0..3, 0..1);
}

fn render(
    gpu: &Gpu,
    passes: &[Pass],
    time: f32,
    (width, height): (u32, u32),
) -> Result<Preview, String> {
    let device = &gpu.device;
    let last = passes.len() - 1;
    let shaders = passes
        .iter()
        .map(|pass| compile(gpu, pass))
        .collect::<Result<Vec<_>, _>>()?;
    let row_bytes = width * 4;
    let padded_row = row_bytes.div_ceil(ROW_ALIGN) * ROW_ALIGN;
    let readback_bytes = padded_row * height;

    let block = |label: &str, size| {
        device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    // one clock for the whole graph, a Params block a pass
    let globals_block = block("Rasterloom globals", GLOBALS_SIZE);
    gpu.queue
        .write_buffer(&globals_block, 0, &globals(time, (width, height)));
    let params_blocks: Vec<_> = passes
        .iter()
        .enumerate()
        .map(|(index, pass)| {
            let buffer = block(&format!("Rasterloom pass {index} params"), PARAMS_SIZE);
            gpu.queue.write_buffer(&buffer, 0, &params(&pass.params));
            buffer
        })
        .collect();

    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // the same pane size comes back every frame, so keep the targets around
    let mut lease = gpu.lease(size, passes.len(), u64::from(readback_bytes));
    let Targets { textures, buffer } = lease.targets().clone();
    let views: Vec<TextureView> = textures
        .iter()
        .take(passes.len())
        .map(|texture| texture.create_view(&TextureViewDescriptor::default()))
        .collect();
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    for (index, (pass, shader)) in passes.iter().zip(&shaders).enumerate() {
        draw(
            gpu,
            &mut encoder,
            pass,
            shader,
            Written {
                globals: &globals_block,
                params: &params_blocks[index],
                // a pass only ever samples the frames before it, so nothing
                // this encoder writes is read while it is being written
                read: &views[..index],
                into: &views[index],
            },
        );
    }
    encoder.copy_texture_to_buffer(
        textures[last].as_image_copy(),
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
        // one pass reading the clock animates the whole chain, see ADR 0006
        animated: shaders.iter().any(|shader| shader.animated),
        elapsed: Duration::ZERO,
        size: (width, height),
        readback_bytes,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        gpu::compiler::{INPUT_PREFIX, SAMPLER_NAME, inputs_declaration, params_declaration},
        graph::Project,
    };

    /// One pass that reads nothing, which is every graph before multipass.
    fn only(source: &str) -> Vec<Pass> {
        vec![Pass {
            label: "Fragment Shader 1".to_owned(),
            source: source.to_owned(),
            ..Pass::default()
        }]
    }

    fn with_params(source: &str, params: &[Param]) -> Vec<Pass> {
        vec![Pass {
            params: params.to_vec(),
            ..only(source).remove(0)
        }]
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
        let preview = renderer.render(&only(source), 0.0, DEFAULT_SIZE).unwrap();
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

        let broken = renderer
            .render(&only("@fragment fn"), 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(broken.starts_with("Fragment Shader 1: "), "{broken}");
        assert!(renderer.render(&only(source), 0.0, DEFAULT_SIZE).is_ok());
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
                                .render(&only(&source), f32::from(frame), DEFAULT_SIZE)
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
            .render(&only(source), 0.0, size)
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
        let first = renderer.render(&only(source), 0.0, DEFAULT_SIZE).unwrap();
        assert!(first.animated);
        let later = renderer.render(&only(source), 1.5, DEFAULT_SIZE).unwrap();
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
        let passes = with_params(project.source(shader).unwrap(), params);
        let preview = PreviewRenderer::default()
            .render(&passes, 0.4, DEFAULT_SIZE)
            .unwrap();
        assert!(preview.animated, "the preset binds Globals");
    }

    /// A pass that samples slot 1 and inverts it.
    fn inverting() -> Pass {
        let declaration = inputs_declaration(&[1]).unwrap();
        Pass {
            label: "Invert".to_owned(),
            source: format!(
                "{declaration}
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
    let read = textureSample({INPUT_PREFIX}1, {SAMPLER_NAME}, uv);
    return vec4<f32>(1.0 - read.rgb, 1.0);
}}
"
            ),
            params: Vec::new(),
            inputs: vec![Some(0)],
        }
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_pass_reads_the_frame_the_pass_before_it_rendered() {
        let project = Project::new();
        let gradient = project.source(project.output().unwrap()).unwrap();
        let renderer = PreviewRenderer::default();
        let direct = renderer
            .render(&only(gradient), 0.0, DEFAULT_SIZE)
            .unwrap()
            .image
            .as_bytes(0)
            .unwrap()
            .to_vec();

        let mut chain = only(gradient);
        chain.push(inverting());
        let inverted = renderer.render(&chain, 0.0, DEFAULT_SIZE).unwrap();
        assert_eq!(inverted.size, DEFAULT_SIZE, "the chain is read back once");
        let bytes = inverted.image.as_bytes(0).unwrap();
        // gpui reads these bytes in bgra order, and the alpha is written opaque
        for channel in 0..3 {
            let before = i16::from(direct[channel]);
            let after = i16::from(bytes[channel]);
            assert!(
                (before + after - 255).abs() <= 2,
                "channel {channel}: {before} was not inverted to {after}"
            );
        }
        assert_eq!(bytes[3], 255);
    }

    // every slot is bound, so a shader can sample one the graph left empty
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn an_unconnected_slot_reads_as_a_blank_frame() {
        let mut lone = inverting();
        lone.inputs = vec![None];
        let preview = PreviewRenderer::default()
            .render(&[lone], 0.0, DEFAULT_SIZE)
            .unwrap();
        let bytes = preview.image.as_bytes(0).unwrap();
        // inverting a blank frame is white
        assert_eq!(bytes[..4], [255, 255, 255, 255]);
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_later_pass_that_fails_names_itself_and_keeps_the_frame() {
        let project = Project::new();
        let gradient = project.source(project.output().unwrap()).unwrap();
        let mut chain = only(gradient);
        chain.push(Pass {
            label: "Blur".to_owned(),
            source: "@fragment fn".to_owned(),
            ..Pass::default()
        });
        let error = PreviewRenderer::default()
            .render(&chain, 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(error.starts_with("Blur: "), "{error}");
    }

    // the preset declares the group 1 bindings by hand, so it is what proves
    // the contract the card copies matches the layout the executor binds
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn the_blur_preset_renders_its_chain() {
        let project =
            Project::parse(include_str!("../../assets/presets/02_blur_chain.json")).unwrap();
        let order = project.passes().unwrap();
        assert_eq!(order.len(), 2);
        let passes: Vec<Pass> = order
            .iter()
            .enumerate()
            .map(|(index, shader)| Pass {
                label: format!("pass {index}"),
                source: project.source(*shader).unwrap().to_owned(),
                params: project.params_for(*shader).to_vec(),
                // the second pass reads the first on slot 1
                inputs: vec![index.checked_sub(1)],
            })
            .collect();
        let renderer = PreviewRenderer::default();
        let preview = renderer.render(&passes, 0.6, DEFAULT_SIZE).unwrap();
        assert!(preview.animated, "the rings read the clock");

        // the blur spreads the rings, so it is not the frame the rings drew
        let alone = renderer
            .render(&passes[..1], 0.6, DEFAULT_SIZE)
            .unwrap()
            .image
            .as_bytes(0)
            .unwrap()
            .to_vec();
        assert_ne!(preview.image.as_bytes(0).unwrap(), &alone[..]);
    }

    #[test]
    fn a_graph_with_no_passes_is_not_a_render() {
        let error = PreviewRenderer::default()
            .render(&[], 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(error.contains("Output"), "{error}");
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
            let passes = with_params(&source, &params);
            let preview = renderer.render(&passes, 0.0, DEFAULT_SIZE).unwrap();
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
