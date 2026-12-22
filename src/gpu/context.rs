//! initializes the gpu device, queue, and shader compiler

use std::sync::Mutex;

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

impl Gpu {
    // reallocating these every frame costs more than the draw does
    pub(super) fn targets(&self, size: Extent3d, readback: u64) -> Targets {
        if let Ok(mut pooled) = self.pooled.lock() {
            if let Some((pooled_size, targets)) = pooled.as_ref()
                && *pooled_size == size
            {
                return targets.clone();
            }
            let targets = self.allocate(size, readback);
            *pooled = Some((size, targets.clone()));
            return targets;
        }
        self.allocate(size, readback)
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
