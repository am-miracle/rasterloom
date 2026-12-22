//! compiles wgsl fragments with the built-in full-screen vertex stage

use wgpu::{
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendState,
    BufferBindingType, BufferSize, ColorTargetState, ColorWrites, Device, ErrorFilter,
    FragmentState, MultisampleState, PipelineCompilationOptions, PipelineLayout,
    PipelineLayoutDescriptor, PrimitiveState, RenderPipeline, RenderPipelineDescriptor,
    ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat, VertexState,
};

// draw one triangle over the preview without a vertex buffer
const VERTEX: &str = r"
struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Vertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Vertex(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}
";

pub(super) const GLOBALS_BYTES: usize = 16;

#[expect(
    clippy::as_conversions,
    reason = "wgpu measures buffers in u64 and the globals block is a fixed 16 bytes"
)]
pub(super) const GLOBALS_SIZE: u64 = GLOBALS_BYTES as u64;

pub(super) struct Shader {
    pub(super) pipeline: RenderPipeline,
    // a shader that binds Globals gets an advancing clock, see ADR 0006
    pub(super) animated: bool,
}

pub(super) struct Compiler {
    vertex: ShaderModule,
    globals: BindGroupLayout,
    layout: PipelineLayout,
}

impl Compiler {
    pub(super) fn new(device: &Device) -> Self {
        let vertex = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Rasterloom full-screen triangle"),
            source: ShaderSource::Wgsl(VERTEX.into()),
        });
        let globals = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Rasterloom globals"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: BufferSize::new(GLOBALS_SIZE),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Rasterloom preview layout"),
            bind_group_layouts: &[Some(&globals)],
            immediate_size: 0,
        });
        Self {
            vertex,
            globals,
            layout,
        }
    }

    pub(super) fn globals(&self) -> &BindGroupLayout {
        &self.globals
    }

    pub(super) fn compile(
        &self,
        device: &Device,
        source: &str,
        format: TextureFormat,
    ) -> Result<Shader, String> {
        // catch shader errors so the editor can show them
        let shader_scope = device.push_error_scope(ErrorFilter::Validation);
        let fragment = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Fragment Shader"),
            source: ShaderSource::Wgsl(source.into()),
        });
        if let Some(error) = pollster::block_on(shader_scope.pop()) {
            return Err(error.to_string());
        }

        let pipeline_scope = device.push_error_scope(ErrorFilter::Validation);
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Rasterloom preview"),
            layout: Some(&self.layout),
            vertex: VertexState {
                module: &self.vertex,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &fragment,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        if let Some(error) = pollster::block_on(pipeline_scope.pop()) {
            return Err(error.to_string());
        }

        Ok(Shader {
            pipeline,
            animated: binds_globals(source),
        })
    }
}

// wgpu has already accepted this source, so a parse failure means the two
// disagree rather than that the user wrote something broken
fn binds_globals(source: &str) -> bool {
    wgpu::naga::front::wgsl::parse_str(source).is_ok_and(|module| {
        module.global_variables.iter().any(|(_, variable)| {
            variable
                .binding
                .as_ref()
                .is_some_and(|binding| binding.group == 0 && binding.binding == 0)
        })
    })
}
