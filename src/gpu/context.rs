//! initializes the gpu device, queue, and shader compiler

use std::sync::{Mutex, MutexGuard, PoisonError};

use wgpu::{
    Buffer, BufferDescriptor, BufferUsages, Device, DeviceDescriptor, Extent3d, Instance, Queue,
    RequestAdapterOptions, Texture, TextureDescriptor, TextureDimension, TextureUsages,
};

use super::{compiler::Compiler, executor::FORMAT};

pub(super) struct Gpu {
    pub(super) device: Device,
    pub(super) queue: Queue,
    pub(super) compiler: Compiler,
    pub(super) adapter: String,
    pooled: Mutex<Option<(Extent3d, Targets)>>,
}

/// The texture a frame renders into and the buffer it is read back through.
#[derive(Clone)]
pub(super) struct Targets {
    pub(super) texture: Texture,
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
    pub(super) fn lease(&self, size: Extent3d, readback: u64) -> Lease<'_> {
        let mut slot = self.pooled.lock().unwrap_or_else(PoisonError::into_inner);
        let targets = match slot.take() {
            Some((pooled_size, targets)) if pooled_size == size => targets,
            _ => self.allocate(size, readback),
        };
        Lease {
            slot,
            size,
            targets: Some(targets),
        }
    }

    fn allocate(&self, size: Extent3d, readback: u64) -> Targets {
        let texture = self.device.create_texture(&TextureDescriptor {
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
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: Some("Rasterloom preview readback"),
            size: readback,
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Targets { texture, buffer }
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
        let info = adapter.get_info();
        Ok(Self {
            device,
            queue,
            compiler,
            adapter: format!("{} ({:?})", info.name, info.backend),
            pooled: Mutex::default(),
        })
    }
}
