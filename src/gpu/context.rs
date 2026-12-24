//! initializes the gpu device, queue, and shader compiler

use std::sync::{Mutex, MutexGuard, PoisonError};

use wgpu::{
    AddressMode, Buffer, BufferDescriptor, BufferUsages, Device, DeviceDescriptor, Extent3d,
    Features, FilterMode, Instance, QUERY_SET_MAX_QUERIES, QuerySet, QuerySetDescriptor, QueryType,
    Queue, RequestAdapterOptions, Sampler, SamplerDescriptor, Texture, TextureDescriptor,
    TextureDimension, TextureUsages, TextureView, TextureViewDescriptor,
};

use super::{
    compiler::Compiler,
    executor::{FORMAT, InFlight, Timings},
    images::Images,
};

pub(super) struct Gpu {
    pub(super) device: Device,
    pub(super) queue: Queue,
    pub(super) compiler: Compiler,
    pub(super) adapter: String,
    /// What a pass samples its inputs through, shared by every slot.
    pub(super) sampler: Sampler,
    /// What an unconnected texture slot carries, so one bind group layout
    /// serves every shader however many frames it actually reads.
    pub(super) blank: TextureView,
    /// What group 2 carries for a pass no compute pass feeds, so one pipeline
    /// layout serves a graph with no compute pass in it at all.
    pub(super) empty: Buffer,
    /// Nanoseconds one timestamp tick stands for, on a GPU that can time a
    /// pass at all. `None` where the adapter has no timestamp queries.
    pub(super) tick: Option<f32>,
    /// What the graph's Image nodes decoded to, kept between frames.
    pub(super) images: Images,
    /// The frame whose pixels are still on their way back, handed to whichever
    /// render call comes next rather than waited on here
    pub(super) flight: Mutex<Option<InFlight>>,
    /// Query sets and their buffers, kept between frames rather than allocated
    /// for each one
    pub(super) spare: Mutex<Vec<Timings>>,
    pooled: Mutex<Option<(Extent3d, Targets)>>,
}

/// The textures the passes render into and the two buffers the last of them is
/// read back through
#[derive(Clone)]
pub(super) struct Targets {
    pub(super) textures: Vec<Texture>,
    pub(super) buffers: [Buffer; 2],
}

/// Exclusive use of the pooled targets for one render.
///
/// Holds the lock throughout, so two renders never encode into the same pass
/// textures. On drop the targets return to the pool unless discarded.
pub(super) struct Lease<'gpu> {
    slot: MutexGuard<'gpu, Option<(Extent3d, Targets)>>,
    size: Extent3d,
    targets: Option<Targets>,
}

impl Lease<'_> {
    pub(super) fn targets(&self) -> &Targets {
        self.targets
            .as_ref()
            .unwrap_or_else(|| unreachable!("a lease holds its targets until it is dropped"))
    }

    pub(super) fn discard(&mut self) {
        self.targets = None;
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Some(targets) = self.targets.take() {
            *self.slot = Some((self.size, targets));
        }
    }
}

impl Gpu {
    // reallocating these every frame costs more than the draw does
    /// A buffer a compute pass fills, one `f32` per element. Not pooled: its
    /// size follows the pass's element count rather than the pane.
    pub(super) fn storage(&self, index: usize, elements: u32) -> Buffer {
        self.device.create_buffer(&BufferDescriptor {
            label: Some(&format!("Rasterloom pass {index} buffer")),
            size: u64::from(elements.max(1)) * 4,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        })
    }

    /// A set holding one timestamp a slot, or nothing where this GPU cannot
    /// measure a pass and the preview reports no per-pass time.
    pub(super) fn timestamps(&self, count: u32) -> Option<QuerySet> {
        self.tick?;
        (count > 0 && count <= QUERY_SET_MAX_QUERIES).then(|| {
            self.device.create_query_set(&QuerySetDescriptor {
                label: Some("Rasterloom pass timings"),
                ty: QueryType::Timestamp,
                count,
            })
        })
    }

    pub(super) fn lease(&self, size: Extent3d, passes: usize, readback: u64) -> Lease<'_> {
        let mut slot = self.pooled.lock().unwrap_or_else(PoisonError::into_inner);
        let targets = match slot.take() {
            // a graph that grew a pass keeps what it had and adds to it; one
            // that lost a pass keeps the spare for the next time it grows
            Some((pooled_size, mut targets)) if pooled_size == size => {
                let held = targets.textures.len();
                targets
                    .textures
                    .extend((held..passes).map(|index| self.texture(size, index)));
                targets
            }
            _ => self.allocate(size, passes, readback),
        };
        Lease {
            slot,
            size,
            targets: Some(targets),
        }
    }

    fn texture(&self, size: Extent3d, index: usize) -> Texture {
        self.device.create_texture(&TextureDescriptor {
            label: Some(&format!("Rasterloom pass {index} texture")),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            // every pass may be sampled by a later one, and the last is copied
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn allocate(&self, size: Extent3d, passes: usize, readback: u64) -> Targets {
        let textures = (0..passes.max(1))
            .map(|index| self.texture(size, index))
            .collect();
        let buffers = [0, 1].map(|slot| {
            self.device.create_buffer(&BufferDescriptor {
                label: Some(&format!("Rasterloom preview readback {slot}")),
                size: readback,
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Targets { textures, buffers }
    }
}

impl Gpu {
    pub(super) fn new() -> Result<Self, String> {
        let instance = Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&RequestAdapterOptions::default()))
                .map_err(|error| format!("No GPU adapter available: {error}"))?;
        // an adapter without timestamps still renders, it just cannot say how
        // long a pass took, so the feature is asked for only where it exists
        let timed = adapter.features().contains(Features::TIMESTAMP_QUERY);
        let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
            required_features: if timed {
                Features::TIMESTAMP_QUERY
            } else {
                Features::empty()
            },
            ..Default::default()
        }))
        .map_err(|error| format!("Could not start the GPU: {error}"))?;
        let compiler = Compiler::new(&device);
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Rasterloom frame sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let blank = device
            .create_texture(&TextureDescriptor {
                label: Some("Rasterloom blank frame"),
                size: Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: FORMAT,
                usage: TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&TextureViewDescriptor::default());
        let empty = device.create_buffer(&BufferDescriptor {
            label: Some("Rasterloom empty buffer"),
            size: 4,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let info = adapter.get_info();
        let tick = timed.then(|| queue.get_timestamp_period());
        Ok(Self {
            device,
            queue,
            compiler,
            adapter: format!("{} ({:?})", info.name, info.backend),
            sampler,
            blank,
            empty,
            tick,
            images: Images::default(),
            flight: Mutex::default(),
            spare: Mutex::default(),
            pooled: Mutex::default(),
        })
    }
}
