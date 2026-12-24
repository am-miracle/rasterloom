//! executes the connected render pass and reads back the preview image

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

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
    buffer_viz,
    compiler::{
        BUFFER_BINDING, GLOBALS_BYTES, GLOBALS_SIZE, Kernel, PARAMS_BYTES, PARAMS_SIZE,
        SAMPLER_BINDING, Shader,
    },
    context::{Gpu, Targets},
};

pub(super) const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
pub(crate) const PREVIEW_FORMAT: &str = "Bgra8Unorm";
// wgpu requires each copied row to start on a 256 byte boundary
const ROW_ALIGN: u32 = 256;
const SIZE_RANGE: [u32; 2] = [64, 2048];
pub(crate) const DEFAULT_SIZE: (u32, u32) = (512, 320);

/// What one pass of the chain does, and what it reads to do it.
///
/// Every index here points at an earlier entry of the same list, which is what
/// makes the order the graph was sorted into the contract between `graph::topo`
/// and this module.
/// What arrives on one of a pass's texture slots.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Source {
    /// Nothing, so the slot reads a blank frame.
    #[default]
    Blank,
    /// What an earlier pass of this same chain rendered.
    Pass(usize),
    /// An imported image, named by the file it was decoded from.
    Image(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Stage {
    /// Draws a frame. `inputs` holds, a texture slot, what arrives there;
    /// `buffer` the compute pass whose values it reads.
    Render {
        inputs: Vec<Source>,
        buffer: Option<usize>,
    },
    /// Fills a buffer with `elements` values, dispatched to cover them all.
    Compute { elements: u32 },
}

impl Default for Stage {
    fn default() -> Self {
        Self::Render {
            inputs: Vec::new(),
            buffer: None,
        }
    }
}

/// One pass the preview runs, in the order it is run.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pass {
    /// What the diagnostic calls this pass, so an error names a card.
    pub(crate) label: String,
    pub(crate) source: String,
    pub(crate) params: Vec<Param>,
    pub(crate) stage: Stage,
}

impl Pass {
    /// What this pass samples, empty for a compute pass.
    fn inputs(&self) -> &[Source] {
        match &self.stage {
            Stage::Render { inputs, .. } => inputs,
            Stage::Compute { .. } => &[],
        }
    }

    /// The pass whose buffer this one reaches for, if any.
    fn buffer(&self) -> Option<usize> {
        match self.stage {
            Stage::Render { buffer, .. } => buffer,
            Stage::Compute { .. } => None,
        }
    }
}

/// A pass compiled for the stage it runs in.
#[derive(Clone)]
enum Built {
    Render(Shader),
    Compute(Kernel),
}

impl Built {
    fn animated(&self) -> bool {
        match self {
            Self::Render(shader) => shader.animated,
            Self::Compute(kernel) => kernel.animated,
        }
    }
}

/// What went wrong, and where in the chain it went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    /// The failing pass's place in the chain, so the diagnostic can sit under
    /// the source it came from. `None` when nothing pass-specific failed.
    pub(crate) at: Option<usize>,
    /// The message, already carrying that pass's label when it has one.
    pub(crate) message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { at: None, message }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::from(message.to_owned())
    }
}

pub(crate) struct Preview {
    pub image: RenderImage,
    pub animated: bool,
    pub elapsed: Duration,
    pub timings: Option<Vec<Duration>>,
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
    ) -> Result<Preview, Failure> {
        if passes.is_empty() {
            return Err("Nothing is connected to the Output".into());
        }
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(|error| Failure::from(error.clone()))?;
        let started = std::time::Instant::now();
        let mut preview = render(gpu, passes, time, preview_size(size.0, size.1))?;
        preview.elapsed = started.elapsed();
        Ok(preview)
    }

    /// Compile without drawing, so a hidden preview still reports errors.
    pub(crate) fn validate(&self, passes: &[Pass]) -> Result<(), Failure> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(|error| Failure::from(error.clone()))?;
        build(gpu, with_viz(passes).as_ref()).map(|_| ())
    }

    /// Decode an imported image and keep it on the GPU, reporting the size it
    /// came back as. Slow enough to belong on a background thread.
    pub(crate) fn load_image(&self, path: &Path) -> Result<(u32, u32), String> {
        let gpu = self
            .gpu
            .get_or_init(Gpu::new)
            .as_ref()
            .map_err(Clone::clone)?;
        gpu.images.load(gpu, path)
    }

    /// Let go of the frame still on its way back, so the next render shows its
    /// own rather than one drawn for a graph that is no longer on screen.
    pub(crate) fn forget_frame(&self) {
        if let Some(Ok(gpu)) = self.gpu.get() {
            drop(
                gpu.flight
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take(),
            );
        }
    }

    /// Let go of every image but the ones this graph still reads.
    pub(crate) fn forget_images(&self, keep: &BTreeSet<PathBuf>) {
        if let Some(Ok(gpu)) = self.gpu.get() {
            gpu.images.retain(keep);
        }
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

type Mapping = std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>;

fn request(buffer: &wgpu::Buffer) -> Mapping {
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    receiver
}

/// A frame that has been submitted and whose pixels are still on their way
/// back
pub(super) struct InFlight {
    slot: usize,
    buffer: wgpu::Buffer,
    mapped: Mapping,
    submission: Option<wgpu::SubmissionIndex>,
    size: (u32, u32),
    row_bytes: u32,
    padded_row: u32,
    readback_bytes: u32,
    timings: Option<Timings>,
    tick: Option<f32>,
    asked: usize,
    animated: bool,
    held: bool,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        // a buffer left mapped is rejected the next time a frame copies into it
        if self.held {
            self.buffer.unmap();
        }
    }
}

/// What to do with a readback buffer once its pixels have been copied out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Unmap,
    Keep,
}

/// What a frame hands back once its pixels have arrived.
struct Shown {
    pixels: Vec<u8>,
    size: (u32, u32),
    readback_bytes: u32,
    animated: bool,
    timings: Option<Vec<Duration>>,
}

impl InFlight {
    /// Collect this frame's pixels and timings.
    fn collect(&mut self, gpu: &Gpu, after: After) -> Result<Shown, String> {
        let device = &gpu.device;
        if let Some(submission) = self.submission.take() {
            device
                .poll(PollType::Wait {
                    submission_index: Some(submission),
                    timeout: Some(Duration::from_secs(5)),
                })
                .map_err(|error| error.to_string())?;
            self.mapped
                .try_recv()
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;
        }
        // gpui reads these bytes in bgra order
        let slice = self.buffer.slice(..);
        let bytes = slice
            .get_mapped_range()
            .map_err(|error| error.to_string())?;
        let pixels = tighten(&bytes, self.row_bytes, self.padded_row, self.size.1);
        drop(bytes);
        if after == After::Unmap {
            self.buffer.unmap();
            self.held = false;
        }
        let timings = match (self.timings.take(), self.tick) {
            (Some(timings), Some(tick)) => Some(folded(timings.finish(gpu, tick), self.asked)),
            // a set exists only where the GPU can time a pass, so this cannot
            // be reached; its map is outstanding, so the set is dropped
            (Some(_), None) => Some(Vec::new()),
            // reported already, by the collect that first read this frame
            (None, _) => None,
        };
        Ok(Shown {
            pixels,
            size: self.size,
            readback_bytes: self.readback_bytes,
            animated: self.animated,
            timings,
        })
    }
}

// a pass names itself in whatever it failed at, so the diagnostic points at a
// card rather than at the graph
fn failed(at: usize, pass: &Pass, error: String) -> Failure {
    Failure {
        at: Some(at),
        message: if pass.label.is_empty() {
            error
        } else {
            format!("{}: {error}", pass.label)
        },
    }
}

fn compile(gpu: &Gpu, pass: &Pass) -> Result<Built, String> {
    match pass.stage {
        Stage::Render { .. } => gpu
            .compiler
            .compile(&gpu.device, &pass.source, FORMAT)
            .map(Built::Render),
        Stage::Compute { .. } => gpu
            .compiler
            .compile_compute(&gpu.device, &pass.source)
            .map(Built::Compute),
    }
}

/// Compile the whole chain, and refuse a dispatch this GPU could not run
/// before anything is encoded.
///
/// A dispatch past the device's own limit is a validation error wgpu raises
/// outside the compiler's error scopes, where the default handler panics, so it
/// has to be caught here rather than reported back.
fn build(gpu: &Gpu, passes: &[Pass]) -> Result<Vec<Built>, Failure> {
    let limit = gpu.device.limits().max_compute_workgroups_per_dimension;
    passes
        .iter()
        .enumerate()
        .map(|(at, pass)| {
            let built = compile(gpu, pass).map_err(|error| failed(at, pass, error))?;
            if let (Built::Compute(kernel), &Stage::Compute { elements }) = (&built, &pass.stage) {
                let groups = elements.div_ceil(kernel.workgroup);
                if groups > limit {
                    return Err(failed(
                        at,
                        pass,
                        format!(
                            "{elements} values in groups of {} needs {groups} workgroups, \
                             more than the {limit} this GPU dispatches at once",
                            kernel.workgroup
                        ),
                    ));
                }
            }
            Ok(built)
        })
        .collect()
}

/// Every file the chain's image slots name, so one lock over the cache serves
/// the whole frame.
fn image_paths(passes: &[Pass]) -> impl Iterator<Item = &Path> {
    passes.iter().flat_map(|pass| {
        pass.inputs().iter().filter_map(|source| match source {
            Source::Image(path) => Some(path.as_path()),
            Source::Blank | Source::Pass(_) => None,
        })
    })
}

/// The chain as it is actually run: an Output a compute pass feeds has no
/// frame to read back, so the built-in colour map is appended to make one.
fn with_viz(passes: &[Pass]) -> std::borrow::Cow<'_, [Pass]> {
    let last = passes.len().wrapping_sub(1);
    match passes.last().map(|pass| &pass.stage) {
        Some(&Stage::Compute { elements }) => {
            let mut chain = passes.to_vec();
            chain.push(buffer_viz::pass(&passes[last].label, last, elements));
            std::borrow::Cow::Owned(chain)
        }
        _ => std::borrow::Cow::Borrowed(passes),
    }
}

/// The frames one pass samples, with a blank texture on every slot the graph
/// left empty, so each pass binds the same layout as every other.
fn input_bindings<'frames>(
    gpu: &'frames Gpu,
    pass: &Pass,
    rendered: &'frames [TextureView],
    imported: &'frames BTreeMap<PathBuf, TextureView>,
) -> Vec<BindGroupEntry<'frames>> {
    let slots = usize::from(TEXTURES_MAX);
    let mut entries = Vec::with_capacity(slots + 1);
    entries.push(BindGroupEntry {
        binding: SAMPLER_BINDING,
        resource: BindingResource::Sampler(&gpu.sampler),
    });
    for slot in 0..slots {
        // a slot whose image failed to decode reads blank, with the error
        // already on the card that named the file
        let frame = match pass.inputs().get(slot) {
            Some(Source::Pass(index)) => rendered.get(*index),
            Some(Source::Image(path)) => imported.get(path),
            Some(Source::Blank) | None => None,
        }
        .unwrap_or(&gpu.blank);
        entries.push(BindGroupEntry {
            // slot 0 is the Params block, so the frames start at binding 1
            binding: u32::try_from(slot + 1).unwrap_or(1),
            resource: BindingResource::TextureView(frame),
        });
    }
    entries
}

/// What one pass of the chain runs against: its two uniform blocks, the frames
/// and buffers the passes before it produced, and the texture it renders into.
#[derive(Clone, Copy)]
struct Written<'frame> {
    globals: &'frame wgpu::Buffer,
    params: &'frame wgpu::Buffer,
    read: &'frame [TextureView],
    filled: &'frame [Option<wgpu::Buffer>],
    imported: &'frame BTreeMap<PathBuf, TextureView>,
    into: &'frame TextureView,
    /// The set this pass stamps, and the slot its begin stamp goes in, where
    /// the GPU is timing the chain at all.
    stamps: Option<(&'frame wgpu::QuerySet, u32)>,
}

/// Everything the chain was given to run against, held by pass index.
struct Resources<'frame> {
    globals: &'frame wgpu::Buffer,
    params: &'frame [wgpu::Buffer],
    views: &'frame [TextureView],
    filled: &'frame [Option<wgpu::Buffer>],
    imported: &'frame BTreeMap<PathBuf, TextureView>,
    stamps: Option<&'frame wgpu::QuerySet>,
}

/// The query set a frame times its passes with, and the buffers the results
/// come back through.
///
/// Timing is best effort throughout: a GPU that cannot measure a pass, or an
/// adapter that hands back nothing usable, leaves the preview without timings
/// rather than failing the frame.
pub(super) struct Timings {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    count: u32,
    mapped: Option<Mapping>,
}

/// At most two frames hold a set at once: the one in flight and the one being
/// submitted. Anything past that would never be reached for.
const SPARE_TIMINGS: usize = 2;

impl Timings {
    fn new(gpu: &Gpu, passes: usize) -> Option<Self> {
        // a begin and an end stamp a pass
        let count = u32::try_from(passes).ok()?.checked_mul(2)?;
        let mut spare = gpu
            .spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = spare.iter().position(|held| held.count == count) {
            return Some(spare.swap_remove(at));
        }
        // a graph that changed shape will not reach for the old size again
        spare.clear();
        drop(spare);
        Self::allocate(gpu, count)
    }

    /// Hand a set back for the next frame to stamp. Only `finish` may call
    /// this, and only where the map resolved, so the buffer is known unmapped.
    fn recycle(self, gpu: &Gpu) {
        let mut spare = gpu
            .spare
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if spare.len() < SPARE_TIMINGS {
            spare.push(self);
        }
    }

    fn allocate(gpu: &Gpu, count: u32) -> Option<Self> {
        let set = gpu.timestamps(count)?;
        let size = u64::from(count) * u64::from(wgpu::QUERY_SIZE);
        let buffer = |label: &str, usage| {
            gpu.device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            set,
            resolved: buffer(
                "Rasterloom timings resolved",
                BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
            ),
            read: buffer(
                "Rasterloom timings readback",
                BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            ),
            count,
            mapped: None,
        })
    }

    fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.resolve_query_set(&self.set, 0..self.count, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.read, 0, self.read.size());
    }

    fn request(&mut self) {
        self.mapped = Some(request(&self.read));
    }

    fn finish(mut self, gpu: &Gpu, tick: f32) -> Vec<Duration> {
        let spans = match self.mapped.take().map(|mapped| mapped.try_recv()) {
            Some(Ok(Ok(()))) => {
                let spans = self.spans(tick);
                self.read.unmap();
                spans
            }
            // the map was refused, so nothing is mapped and the set is clean
            Some(Ok(Err(_))) | None => Vec::new(),
            Some(Err(_)) => return Vec::new(),
        };
        self.recycle(gpu);
        spans
    }

    #[expect(
        clippy::as_conversions,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        clippy::cast_possible_truncation,
        reason = "a tick count over a frame is far inside what f64 holds exactly"
    )]
    fn spans(&self, tick: f32) -> Vec<Duration> {
        let Ok(bytes) = self.read.slice(..).get_mapped_range() else {
            return Vec::new();
        };
        let stamp = |at: usize| {
            bytes
                .get(at * 8..at * 8 + 8)
                .and_then(|eight| <[u8; 8]>::try_from(eight).ok())
                .map_or(0, u64::from_ne_bytes)
        };
        // an unwritten or wrapped pair reads as no time rather than a wild one
        (0..bytes.len() / 16)
            .map(|pass| {
                let ticks = stamp(pass * 2 + 1).saturating_sub(stamp(pass * 2));
                Duration::from_nanos((ticks as f64 * f64::from(tick)) as u64)
            })
            .collect()
    }
}

fn slot_for(flight: &mut Option<InFlight>, size: (u32, u32)) -> usize {
    if flight.as_ref().is_some_and(|frame| frame.size != size) {
        drop(flight.take());
    }
    flight.as_ref().map_or(0, |frame| 1 - frame.slot)
}

/// Hand back the frame submitted before this one, which is already on its way.
fn show(
    gpu: &Gpu,
    flight: &mut Option<InFlight>,
    mut submitted: InFlight,
) -> Result<Shown, String> {
    // a still graph is drawn once an edit, so there is no later call to collect
    // this frame on: handing back the one before it would leave the preview an
    // edit behind for as long as the graph stands still
    if !submitted.animated {
        drop(flight.take());
        return submitted.collect(gpu, After::Unmap);
    }
    let mut earlier = flight.replace(submitted);
    match earlier.as_mut() {
        Some(frame) => frame.collect(gpu, After::Unmap),
        None => flight.as_mut().map_or_else(
            || Err("no frame in flight".to_owned()),
            |frame| frame.collect(gpu, After::Keep),
        ),
    }
}

fn finish(shown: Shown) -> Result<Preview, Failure> {
    let pixels = RgbaImage::from_raw(shown.size.0, shown.size.1, shown.pixels)
        .ok_or_else(|| Failure::from("GPU returned a preview with an unexpected size"))?;
    Ok(Preview {
        image: RenderImage::new([Frame::new(pixels)]),
        animated: shown.animated,
        elapsed: Duration::ZERO,
        timings: shown.timings,
        size: shown.size,
        readback_bytes: shown.readback_bytes,
    })
}

/// The time each pass the caller named took, with the colour map the executor
/// appended folded into the compute pass it was showing.
fn folded(mut spans: Vec<Duration>, passes: usize) -> Vec<Duration> {
    while spans.len() > passes {
        let extra = spans.pop().unwrap_or(Duration::ZERO);
        if let Some(last) = spans.last_mut() {
            *last += extra;
        }
    }
    spans
}

fn uniform_group(gpu: &Gpu, written: Written<'_>) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&BindGroupDescriptor {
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
    })
}

fn storage_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    values: &wgpu::Buffer,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom buffer"),
        layout,
        entries: &[BindGroupEntry {
            binding: BUFFER_BINDING,
            resource: values.as_entire_binding(),
        }],
    })
}

fn draw(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pass: &Pass,
    shader: &Shader,
    written: Written<'_>,
) {
    let device = &gpu.device;
    let uniforms = uniform_group(gpu, written);
    let inputs = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom inputs"),
        layout: gpu.compiler.inputs(),
        entries: &input_bindings(gpu, pass, written.read, written.imported),
    });
    let values = pass
        .buffer()
        .and_then(|index| written.filled.get(index))
        .and_then(Option::as_ref)
        .unwrap_or(&gpu.empty);
    let storage = storage_group(gpu, gpu.compiler.reads(), values);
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
        timestamp_writes: written
            .stamps
            .map(|(set, at)| wgpu::RenderPassTimestampWrites {
                query_set: set,
                beginning_of_pass_write_index: Some(at),
                end_of_pass_write_index: Some(at + 1),
            }),
        ..Default::default()
    });
    drawing.set_pipeline(&shader.pipeline);
    drawing.set_bind_group(0, &uniforms, &[]);
    drawing.set_bind_group(1, &inputs, &[]);
    drawing.set_bind_group(2, &storage, &[]);
    drawing.draw(0..3, 0..1);
}

/// Fill one pass's buffer. The dispatch covers every element the pass asked
/// for, so a kernel that guards its own bounds writes each of them once.
fn dispatch(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pass: &Pass,
    kernel: &Kernel,
    written: Written<'_>,
    values: &wgpu::Buffer,
    elements: u32,
) {
    let device = &gpu.device;
    let uniforms = uniform_group(gpu, written);
    let inputs = device.create_bind_group(&BindGroupDescriptor {
        label: Some("Rasterloom inputs"),
        layout: gpu.compiler.inputs(),
        entries: &input_bindings(gpu, pass, written.read, written.imported),
    });
    let storage = storage_group(gpu, gpu.compiler.fills(), values);
    let mut filling = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        timestamp_writes: written
            .stamps
            .map(|(set, at)| wgpu::ComputePassTimestampWrites {
                query_set: set,
                beginning_of_pass_write_index: Some(at),
                end_of_pass_write_index: Some(at + 1),
            }),
        ..Default::default()
    });
    filling.set_pipeline(&kernel.pipeline);
    filling.set_bind_group(0, &uniforms, &[]);
    filling.set_bind_group(1, &inputs, &[]);
    filling.set_bind_group(2, &storage, &[]);
    filling.dispatch_workgroups(elements.div_ceil(kernel.workgroup), 1, 1);
}

fn encode(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    passes: &[Pass],
    built: &[Built],
    held: &Resources<'_>,
) {
    for (index, (pass, built)) in passes.iter().zip(built).enumerate() {
        let written = Written {
            globals: held.globals,
            params: &held.params[index],
            // a pass only ever reads what came before it, so nothing this
            // encoder writes is read while it is being written
            read: &held.views[..index],
            filled: held.filled,
            imported: held.imported,
            into: &held.views[index],
            stamps: held.stamps.zip(u32::try_from(index * 2).ok()),
        };
        match (built, &pass.stage) {
            (Built::Render(shader), _) => draw(gpu, encoder, pass, shader, written),
            (Built::Compute(kernel), &Stage::Compute { elements }) => {
                let values = held
                    .filled
                    .get(index)
                    .and_then(Option::as_ref)
                    .unwrap_or(&gpu.empty);
                dispatch(gpu, encoder, pass, kernel, written, values, elements);
            }
            (Built::Compute(_), Stage::Render { .. }) => {}
        }
    }
}

/// One clock for the whole graph, and a Params block a pass.
fn blocks(
    gpu: &Gpu,
    passes: &[Pass],
    time: f32,
    size: (u32, u32),
) -> (wgpu::Buffer, Vec<wgpu::Buffer>) {
    let block = |label: &str, size| {
        gpu.device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    };
    let globals_block = block("Rasterloom globals", GLOBALS_SIZE);
    gpu.queue
        .write_buffer(&globals_block, 0, &globals(time, size));
    let params_blocks = passes
        .iter()
        .enumerate()
        .map(|(index, pass)| {
            let buffer = block(&format!("Rasterloom pass {index} params"), PARAMS_SIZE);
            gpu.queue.write_buffer(&buffer, 0, &params(&pass.params));
            buffer
        })
        .collect();
    (globals_block, params_blocks)
}

fn render(
    gpu: &Gpu,
    passes: &[Pass],
    time: f32,
    (width, height): (u32, u32),
) -> Result<Preview, Failure> {
    let asked = passes.len();
    let chain = with_viz(passes);
    let passes = chain.as_ref();
    let device = &gpu.device;
    let last = passes.len() - 1;
    let built = build(gpu, passes)?;
    let row_bytes = width * 4;
    let padded_row = row_bytes.div_ceil(ROW_ALIGN) * ROW_ALIGN;
    let readback_bytes = padded_row * height;

    let (globals_block, params_blocks) = blocks(gpu, passes, time, (width, height));
    // a buffer sits at the index of the pass that fills it, which is what a
    // later pass reaching for one names
    let filled: Vec<Option<wgpu::Buffer>> = passes
        .iter()
        .enumerate()
        .map(|(index, pass)| match pass.stage {
            Stage::Compute { elements } => Some(gpu.storage(index, elements)),
            Stage::Render { .. } => None,
        })
        .collect();

    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // the same pane size comes back every frame, so keep the targets around
    let mut lease = gpu.lease(size, passes.len(), u64::from(readback_bytes));
    let Targets { textures, buffers } = lease.targets().clone();
    let views: Vec<TextureView> = textures
        .iter()
        .take(passes.len())
        .map(|texture| texture.create_view(&TextureViewDescriptor::default()))
        .collect();
    let imported = gpu.images.views(image_paths(passes));
    let mut flight = gpu
        .flight
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let slot = slot_for(&mut flight, (width, height));
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
    let mut timings = Timings::new(gpu, passes.len());
    encode(
        gpu,
        &mut encoder,
        passes,
        &built,
        &Resources {
            globals: &globals_block,
            params: &params_blocks,
            views: &views,
            filled: &filled,
            imported: &imported,
            stamps: timings.as_ref().map(|timings| &timings.set),
        },
    );
    encoder.copy_texture_to_buffer(
        textures[last].as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &buffers[slot],
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row),
                rows_per_image: Some(height),
            },
        },
        size,
    );
    if let Some(timings) = &timings {
        timings.resolve(&mut encoder);
    }
    let submission = gpu
        .queue
        .submit([encoder.finish()])
        .ok_or_else(|| Failure::from("GPU rejected the preview commands"))?;
    if let Some(timings) = &mut timings {
        timings.request();
    }
    let submitted = InFlight {
        slot,
        mapped: request(&buffers[slot]),
        buffer: buffers[slot].clone(),
        submission: Some(submission),
        size: (width, height),
        row_bytes,
        padded_row,
        readback_bytes,
        timings,
        tick: gpu.tick,
        asked,
        // one pass reading the clock animates the whole chain, see ADR 0006
        animated: built.iter().any(Built::animated),
        held: true,
    };

    match show(gpu, &mut flight, submitted) {
        Ok(shown) => finish(shown),
        // a failure can leave a buffer mapped, so drop the pool rather than
        // unmap it
        Err(error) => {
            drop(flight.take());
            lease.discard();
            Err(error.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        gpu::compiler::{
            Access, INPUT_PREFIX, SAMPLER_NAME, buffer_declaration, inputs_declaration,
            params_declaration,
        },
        graph::{ELEMENTS_MAX, NodeId, Project},
    };

    /// One pass that reads nothing, which is every graph before multipass.
    fn only(source: &str) -> Vec<Pass> {
        vec![Pass {
            label: "Fragment Shader 1".to_owned(),
            source: source.to_owned(),
            ..Pass::default()
        }]
    }

    /// The frame drawn at `time`, rather than the one the preview hands back.
    fn settled(
        renderer: &PreviewRenderer,
        passes: &[Pass],
        time: f32,
        size: (u32, u32),
    ) -> Result<Preview, Failure> {
        renderer.render(passes, time, size)?;
        renderer.render(passes, time, size)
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
        assert!(
            broken.message.starts_with("Fragment Shader 1: "),
            "{broken}"
        );
        assert_eq!(broken.at, Some(0), "the only pass named itself");
        assert!(renderer.render(&only(source), 0.0, DEFAULT_SIZE).is_ok());
    }

    fn overlapping(source: &str) {
        let source = source.to_owned();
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

    // overlapping renders used to share one pooled buffer
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn overlapping_still_renders_do_not_share_a_readback_buffer() {
        let project = Project::new();
        overlapping(project.source(project.output().unwrap()).unwrap());
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn overlapping_animated_renders_do_not_share_a_readback_buffer() {
        overlapping(
            r"
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv, fract(globals.time), 1.0);
}
",
        );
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
        let first = settled(&renderer, &only(source), 0.0, DEFAULT_SIZE).unwrap();
        assert!(first.animated);
        let later = settled(&renderer, &only(source), 1.5, DEFAULT_SIZE).unwrap();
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
        let params = project.params_for(NodeId::Shader(shader));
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
            stage: Stage::Render {
                inputs: vec![Source::Pass(0)],
                buffer: None,
            },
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
        lone.stage = Stage::Render {
            inputs: vec![Source::Blank],
            buffer: None,
        };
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
        assert!(error.message.starts_with("Blur: "), "{error}");
        assert_eq!(error.at, Some(1), "the second pass is the one that failed");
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
            .map(|(index, pass)| Pass {
                label: format!("pass {index}"),
                source: project.pass_source(*pass).unwrap().to_owned(),
                params: project.params_for(*pass).to_vec(),
                stage: Stage::Render {
                    // the second pass reads the first on slot 1
                    inputs: index
                        .checked_sub(1)
                        .map_or_else(Vec::new, |from| vec![Source::Pass(from)]),
                    buffer: None,
                },
            })
            .collect();
        let renderer = PreviewRenderer::default();
        let preview = settled(&renderer, &passes, 0.6, DEFAULT_SIZE).unwrap();
        assert!(preview.animated, "the rings read the clock");

        // the blur spreads the rings, so it is not the frame the rings drew
        let alone = settled(&renderer, &passes[..1], 0.6, DEFAULT_SIZE)
            .unwrap()
            .image
            .as_bytes(0)
            .unwrap()
            .to_vec();
        assert_ne!(preview.image.as_bytes(0).unwrap(), &alone[..]);
    }

    /// The starter compute pass the model hands a new card, which is what any
    /// author's first kernel is a edit away from.
    fn filling(elements: u32) -> Pass {
        let mut project = Project::new();
        let compute = project.add_compute().unwrap();
        Pass {
            label: "Compute Pass 1".to_owned(),
            source: project.compute_source(compute).unwrap().to_owned(),
            params: Vec::new(),
            stage: Stage::Compute { elements },
        }
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_shader_reads_the_buffer_a_compute_pass_filled() {
        // spelled out as an author would write it, see ADR 0010: the executor
        // has to bind what the docs promise, not only what it generates
        let reading = Pass {
            label: "Read".to_owned(),
            source: "@group(2) @binding(0) var<storage, read> values: array<f32>;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(values[0]), 1.0);
}
"
            .to_owned(),
            params: Vec::new(),
            stage: Stage::Render {
                inputs: Vec::new(),
                buffer: Some(0),
            },
        };
        let preview = PreviewRenderer::default()
            .render(&[filling(64), reading], 0.0, DEFAULT_SIZE)
            .unwrap();
        let bytes = preview.image.as_bytes(0).unwrap();
        // the kernel writes fract(sin(0)) = 0 at index 0, so the frame is black
        assert_eq!(bytes[..4], [0, 0, 0, 255], "the buffer was not read");
    }

    // an Output a compute pass feeds has no frame of its own, so the built-in
    // colour map is what makes one
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_compute_pass_at_the_output_is_coloured_in() {
        let renderer = PreviewRenderer::default();
        let preview = renderer
            .render(&[filling(4096)], 0.0, DEFAULT_SIZE)
            .unwrap();
        let bytes = preview.image.as_bytes(0).unwrap();
        assert_eq!(
            bytes.len(),
            usize::try_from(DEFAULT_SIZE.0 * DEFAULT_SIZE.1 * 4).unwrap_or(0)
        );
        assert!(
            bytes.chunks(4).any(|pixel| pixel[..3] != [0, 0, 0]),
            "the colour map left every cell black"
        );
        assert!(bytes.chunks(4).all(|pixel| pixel[3] == 255));

        // the values are a function of the element count, so a smaller buffer
        // is a different picture rather than the same one scaled
        let fewer = renderer.render(&[filling(64)], 0.0, DEFAULT_SIZE).unwrap();
        assert_ne!(bytes, fewer.image.as_bytes(0).unwrap());
    }

    // the preset declares group 2 and the Params block by hand, so it is what
    // proves the contract the cards copy matches the layouts the executor binds
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn the_compute_preset_renders_its_kernel_into_a_frame() {
        let project =
            Project::parse(include_str!("../../assets/presets/03_compute_noise.json")).unwrap();
        let order = project.passes().unwrap();
        assert_eq!(order, vec![NodeId::Compute(1)]);
        let passes: Vec<Pass> = order
            .iter()
            .enumerate()
            .map(|(index, pass)| Pass {
                label: format!("pass {index}"),
                source: project.pass_source(*pass).unwrap().to_owned(),
                params: project.params_for(*pass).to_vec(),
                stage: match *pass {
                    NodeId::Compute(compute) => Stage::Compute {
                        elements: project.elements(compute),
                    },
                    _ => Stage::Render {
                        inputs: Vec::new(),
                        buffer: Some(0),
                    },
                },
            })
            .collect();
        let renderer = PreviewRenderer::default();
        let preview = settled(&renderer, &passes, 0.0, DEFAULT_SIZE).unwrap();
        assert!(preview.animated, "the kernel reads the clock");
        assert_ne!(
            preview.image.as_bytes(0).unwrap(),
            settled(&renderer, &passes, 2.5, DEFAULT_SIZE)
                .unwrap()
                .image
                .as_bytes(0)
                .unwrap(),
            "advancing the clock should refill the buffer"
        );
    }

    // the model accepts an element count this wide, and a narrow workgroup
    // turns it into a dispatch wgpu would reject outside any error scope
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_dispatch_wider_than_the_gpu_allows_is_refused_rather_than_run() {
        let mut lone = filling(ELEMENTS_MAX);
        lone.source = format!(
            "{}@compute @workgroup_size(1)\nfn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {{\n    if (id.x < arrayLength(&values)) {{ values[id.x] = 1.0; }}\n}}\n",
            buffer_declaration(Access::Fills)
        );
        let renderer = PreviewRenderer::default();
        let error = renderer
            .render(&[lone.clone()], 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(error.message.starts_with("Compute Pass 1: "), "{error}");
        assert!(error.message.contains("workgroups"), "{error}");
        assert_eq!(error.at, Some(0));
        // a hidden preview compiles for the diagnostic, so it says the same
        assert_eq!(renderer.validate(&[lone]).err(), Some(error));

        // the same count in the groups the starter declares still runs
        assert!(
            renderer
                .render(&[filling(ELEMENTS_MAX)], 0.0, DEFAULT_SIZE)
                .is_ok()
        );
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_compute_pass_that_fails_names_itself() {
        let mut broken = filling(64);
        broken.source = "@compute fn".to_owned();
        let error = PreviewRenderer::default()
            .render(&[broken], 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(error.message.starts_with("Compute Pass 1: "), "{error}");
        assert_eq!(error.at, Some(0));
    }

    // timing is reported a pass the caller named, so a chain the executor
    // lengthened still lines up with the cards the graph drew
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn each_pass_is_timed_on_a_gpu_that_can_measure_one() {
        let project = Project::new();
        let gradient = project.source(project.output().unwrap()).unwrap();
        let mut chain = only(gradient);
        chain.push(inverting());
        let renderer = PreviewRenderer::default();
        let preview = renderer.render(&chain, 0.0, DEFAULT_SIZE).unwrap();
        let spans = preview
            .timings
            .expect("a frame of its own reports its spans");
        if spans.is_empty() {
            return; // this adapter has no timestamp queries
        }
        assert_eq!(spans.len(), 2, "one span a pass");
        assert!(
            spans.iter().any(|span| *span > Duration::ZERO),
            "every pass measured as instant: {spans:?}"
        );

        // the colour map appended past a compute Output is not a card of its
        // own, so its time folds into the pass whose buffer it showed
        let coloured = renderer
            .render(&[filling(4096)], 0.0, DEFAULT_SIZE)
            .unwrap();
        assert_eq!(coloured.timings.as_deref().map(<[_]>::len), Some(1));
    }

    #[test]
    fn the_appended_colour_map_folds_into_the_pass_it_showed() {
        let spans = vec![
            Duration::from_micros(10),
            Duration::from_micros(4),
            Duration::from_micros(6),
        ];
        assert_eq!(
            folded(spans.clone(), 2),
            vec![Duration::from_micros(10), Duration::from_micros(10)]
        );
        assert_eq!(folded(spans.clone(), 3), spans, "nothing was appended");
        assert!(folded(Vec::new(), 2).is_empty(), "nothing was measured");
    }

    /// A shader that paints whatever arrives on slot 1, so the frame it draws
    /// is the image that was imported.
    fn sampling() -> Pass {
        let declaration = inputs_declaration(&[1]).unwrap();
        Pass {
            label: "Sample".to_owned(),
            source: format!(
                "{declaration}
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{
    return textureSample({INPUT_PREFIX}1, {SAMPLER_NAME}, uv);
}}
"
            ),
            params: Vec::new(),
            stage: Stage::Render {
                inputs: Vec::new(),
                buffer: None,
            },
        }
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_shader_samples_an_imported_image() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("red.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let renderer = PreviewRenderer::default();
        assert_eq!(renderer.load_image(&path).unwrap(), (4, 4));

        let mut pass = sampling();
        pass.stage = Stage::Render {
            inputs: vec![Source::Image(path)],
            buffer: None,
        };
        let preview = renderer.render(&[pass], 0.0, DEFAULT_SIZE).unwrap();
        let bytes = preview.image.as_bytes(0).unwrap();
        // gpui reads these bytes in bgra order, so red arrives last
        assert_eq!(bytes[..4], [0, 0, 255, 255], "the image was not sampled");

        // and a file nothing has read reads blank, so a slot whose image
        // failed to decode still renders rather than failing the frame
        let mut missing = sampling();
        missing.stage = Stage::Render {
            inputs: vec![Source::Image(directory.path().join("absent.png"))],
            buffer: None,
        };
        let blank = renderer.render(&[missing], 0.0, DEFAULT_SIZE).unwrap();
        assert_eq!(blank.image.as_bytes(0).unwrap()[..3], [0, 0, 0]);
    }

    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn a_file_that_is_no_image_is_refused_by_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.png");
        std::fs::write(&path, b"this is not a png").unwrap();
        let error = PreviewRenderer::default().load_image(&path).unwrap_err();
        assert!(error.contains("notes.png"), "{error}");
    }

    /// A pass that inverts whatever the pass before it drew.
    fn inverting_from(index: usize) -> Pass {
        Pass {
            stage: Stage::Render {
                inputs: vec![Source::Pass(index)],
                buffer: None,
            },
            ..inverting()
        }
    }

    fn millis(span: Duration) -> f64 {
        span.as_secs_f64() * 1000.0
    }

    /// Where a frame's time goes, measured rather than guessed.
    ///
    /// The gap between the wall clock around a render and the GPU's own pass
    /// times is everything else: allocating the frame's uniform buffers and
    /// bind groups, encoding, submitting, waiting, and copying the image back.
    /// Those scale with different things, so varying one at a time tells them
    /// apart — pixels move the readback, passes move the setup.
    #[test]
    #[ignore = "a measurement, not a check: run with --nocapture to read it"]
    fn where_a_frame_spends_its_time() {
        let renderer = PreviewRenderer::default();
        // animated, which is the preview that is pipelined and so the one whose
        // cost the frame budget is spent against, see ADR 0014
        let gradient = r"
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv, fract(globals.time), 1.0);
}
";
        let chain = |passes: usize| {
            let mut chain = only(gradient);
            while chain.len() < passes {
                chain.push(inverting_from(chain.len() - 1));
            }
            chain
        };
        // the median of a run, after the pipelines and the pooled targets for
        // this size are in hand, so neither compiling nor allocating is timed
        let measure = |passes: &[Pass], size: (u32, u32)| {
            for _ in 0_u8..3 {
                renderer.render(passes, 0.0, size).unwrap();
            }
            let mut samples: Vec<(Duration, Duration)> = (0_u8..31)
                .map(|frame| {
                    let preview = renderer.render(passes, f32::from(frame), size).unwrap();
                    let spans = preview
                        .timings
                        .expect("a collected frame reports its spans");
                    assert!(!spans.is_empty(), "this GPU cannot time a pass");
                    (preview.elapsed, spans.iter().sum())
                })
                .collect();
            samples.sort_unstable();
            let (elapsed, gpu) = samples[samples.len() / 2];
            // the passes pipeline, so their spans can add up past the wall
            // clock around all of them
            (
                millis(elapsed),
                millis(gpu),
                millis(elapsed.saturating_sub(gpu)),
            )
        };

        println!("\n  pixels move the readback, passes do not");
        println!(
            "  {:>11}  {:>6}  {:>8}  {:>8}  {:>8}",
            "size", "MB", "frame", "passes", "gap"
        );
        for size in [
            (64, 64),
            (512, 320),
            (1024, 1024),
            (2048, 1400),
            (2048, 2048),
        ] {
            let one = chain(1);
            let (elapsed, gpu, gap) = measure(&one, size);
            let bytes = renderer.render(&one, 0.0, size).unwrap().readback_bytes;
            println!(
                "  {:>5}x{:<5}  {:>6.2}  {elapsed:>7.3}m  {gpu:>7.3}m  {gap:>7.3}m",
                size.0,
                size.1,
                f64::from(bytes) / (1024.0 * 1024.0),
            );
        }

        println!("\n  passes move the setup, pixels do not (1024x1024)");
        println!(
            "  {:>11}  {:>8}  {:>8}  {:>8}",
            "passes", "frame", "passes", "gap"
        );
        for passes in [1, 2, 4, 8] {
            let (elapsed, gpu, gap) = measure(&chain(passes), (1024, 1024));
            println!("  {passes:>11}  {elapsed:>7.3}m  {gpu:>7.3}m  {gap:>7.3}m");
        }
        println!();
    }

    #[test]
    fn a_graph_with_no_passes_is_not_a_render() {
        let error = PreviewRenderer::default()
            .render(&[], 0.0, DEFAULT_SIZE)
            .err()
            .unwrap();
        assert!(error.message.contains("Output"), "{error}");
        assert_eq!(error.at, None, "no pass failed; there were none");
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

    /// The pipelining of ADR 0014. That a still graph is *not* a frame behind
    /// is what `a_shader_reads_the_params_it_was_given` already asserts, since
    /// it reads exact colours back one param change at a time.
    #[test]
    #[ignore = "requires a native GPU adapter"]
    fn an_animated_preview_hands_back_the_frame_before_it() {
        let source = r"
struct Globals {
    time: f32,
    _pad: f32,
    resolution: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(fract(globals.time)), 1.0);
}
";
        let renderer = PreviewRenderer::default();
        let passes = only(source);
        let frame = |time: f32| {
            renderer
                .render(&passes, time, DEFAULT_SIZE)
                .unwrap()
                .image
                .as_bytes(0)
                .unwrap()
                .to_vec()
        };
        // nothing was in flight, so the first call waits for its own frame
        let cold = frame(0.25);
        assert_eq!(
            cold,
            frame(0.75),
            "the second call collects the first frame"
        );
        assert_ne!(cold, frame(0.75), "the third collects the second's");
    }
}
