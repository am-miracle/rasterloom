//! initializes the gpu device, queue, and shader compiler

use wgpu::{Device, DeviceDescriptor, Instance, Queue, RequestAdapterOptions};

use super::compiler::Compiler;

pub(super) struct Gpu {
    pub(super) device: Device,
    pub(super) queue: Queue,
    pub(super) compiler: Compiler,
    pub(super) adapter: String,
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
        })
    }
}
