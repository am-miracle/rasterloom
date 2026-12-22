//! compiles wgsl fragments with the built-in full-screen vertex stage

use std::{collections::HashMap, sync::Mutex};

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

// an animated shader asks for the same pipeline 30 times a second, so hold on
// to compiled ones until the draft changes
const CACHE_LIMIT: usize = 32;

#[derive(Clone)]
pub(super) struct Shader {
    pub(super) pipeline: RenderPipeline,
    // a shader that binds Globals gets an advancing clock, see ADR 0006
    pub(super) animated: bool,
}

pub(super) struct Compiler {
    vertex: ShaderModule,
    globals: BindGroupLayout,
    layout: PipelineLayout,
    compiled: Mutex<HashMap<String, Shader>>,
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
            compiled: Mutex::default(),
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
        if let Some(shader) = self
            .compiled
            .lock()
            .ok()
            .and_then(|cache| cache.get(source).cloned())
        {
            return Ok(shader);
        }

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

        let shader = Shader {
            pipeline,
            animated: binds_globals(source),
        };
        if let Ok(mut cache) = self.compiled.lock() {
            // drafts accumulate a pipeline per keystroke; start over rather than
            // track which of them the user is still editing
            if cache.len() >= CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(source.to_owned(), shader.clone());
        }
        Ok(shader)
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
