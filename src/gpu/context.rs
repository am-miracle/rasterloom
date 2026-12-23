//! initializes the gpu device, queue, and shader compiler

use std::sync::{Mutex, MutexGuard, PoisonError};

use wgpu::{
    AddressMode, Buffer, BufferDescriptor, BufferUsages, Device, DeviceDescriptor, Extent3d,
    FilterMode, Instance, Queue, RequestAdapterOptions, Sampler, SamplerDescriptor, Texture,
    TextureDescriptor, TextureDimension, TextureUsages, TextureView, TextureViewDescriptor,
};

use super::{compiler::Compiler, executor::FORMAT};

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
    pooled: Mutex<Option<(Extent3d, Targets)>>,
}

/// The textures the passes render into and the buffer the last of them is read
/// back through.
#[derive(Clone)]
pub(super) struct Targets {
    pub(super) textures: Vec<Texture>,
    pub(super) buffer: Buffer,
}

/// Exclusive use of the pooled targets for one render.
///
/// Holds the lock throughout, because wgpu rejects work against a buffer that
/// is still mapped. On drop the targets return to the pool unless discarded.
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
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: Some("Rasterloom preview readback"),
            size: readback,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Targets { textures, buffer }
    }
}

impl Gpu {
    pub(super) fn new() -> Result<Self, String> {
        let instance = Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&RequestAdapterOptions::default()))
                .map_err(|error| format!("No GPU adapter available: {error}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default()))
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
        let info = adapter.get_info();
        Ok(Self {
            device,
            queue,
            compiler,
            adapter: format!("{} ({:?})", info.name, info.backend),
            sampler,
            blank,
            pooled: Mutex::default(),
        })
    }
}
