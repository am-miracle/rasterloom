//! compiles wgsl fragments with the built-in full-screen vertex stage

use std::{collections::HashMap, sync::Mutex};

use wgpu::{
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendState,
    BufferBindingType, BufferSize, ColorTargetState, ColorWrites, Device, ErrorFilter,
    FragmentState, MultisampleState, PipelineCompilationOptions, PipelineLayout,
    PipelineLayoutDescriptor, PrimitiveState, RenderPipeline, RenderPipelineDescriptor,
    ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat, VertexState,
};

use crate::graph::{PAD_PREFIX, PARAMS_MAX, Param};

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
pub(super) const PARAMS_BYTES: usize = PARAMS_MAX * 4;

#[expect(
    clippy::as_conversions,
    reason = "wgpu measures buffers in u64 and both blocks are a fixed size"
)]
pub(super) const GLOBALS_SIZE: u64 = GLOBALS_BYTES as u64;

#[expect(
    clippy::as_conversions,
    reason = "wgpu measures buffers in u64 and both blocks are a fixed size"
)]
pub(super) const PARAMS_SIZE: u64 = PARAMS_BYTES as u64;

// an animated shader asks for the same pipeline 30 times a second
const CACHE_LIMIT: usize = 32;

#[derive(Clone)]
pub(super) struct Shader {
    pub(super) pipeline: RenderPipeline,
    // a shader that binds Globals gets an advancing clock, see ADR 0006
    pub(super) animated: bool,
}

pub(super) struct Compiler {
    vertex: ShaderModule,
    uniforms: BindGroupLayout,
    layout: PipelineLayout,
    compiled: Mutex<HashMap<String, Shader>>,
}

// a uniform block the fragment stage may read, declared or not, see ADR 0005
fn uniform_entry(binding: u32, size: u64) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: BufferSize::new(size),
        },
        count: None,
    }
}

impl Compiler {
    pub(super) fn new(device: &Device) -> Self {
        let vertex = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Rasterloom full-screen triangle"),
            source: ShaderSource::Wgsl(VERTEX.into()),
        });
        let uniforms = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Rasterloom uniforms"),
            entries: &[
                uniform_entry(0, GLOBALS_SIZE),
                uniform_entry(1, PARAMS_SIZE),
            ],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Rasterloom preview layout"),
            bind_group_layouts: &[Some(&uniforms)],
            immediate_size: 0,
        });
        Self {
            vertex,
            uniforms,
            layout,
            compiled: Mutex::default(),
        }
    }

    pub(super) fn uniforms(&self) -> &BindGroupLayout {
        &self.uniforms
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

/// The declaration a shader needs in order to read these params, for the
/// inspector to show. Members follow slot order, padded out to the 16 byte
/// multiple the uniform address space requires of a struct.
pub(crate) fn params_declaration(params: &[Param]) -> Option<String> {
    let count = params.len().min(PARAMS_MAX);
    if count == 0 {
        return None;
    }
    let members: String = params[..count]
        .iter()
        .map(|param| format!("    {}: f32,\n", param.name))
        .chain(
            (count..count.next_multiple_of(4))
                .map(|slot| format!("    {PAD_PREFIX}{slot}: f32,\n")),
        )
        .collect();
    Some(format!(
        "struct Params {{\n{members}}};\n\n@group(0) @binding(1) var<uniform> params: Params;\n"
    ))
}

// wgpu already accepted this source, so a parse failure is our bug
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

#[cfg(test)]
mod tests {
    use super::*;

    fn declares(names: &[&str]) -> bool {
        let params: Vec<_> = names
            .iter()
            .map(|name| Param {
                name: (*name).to_owned(),
                value: 0.0,
                min: 0.0,
                max: 1.0,
            })
            .collect();
        let Some(declaration) = params_declaration(&params) else {
            return false;
        };
        wgpu::naga::front::wgsl::parse_str(&declaration).is_ok()
    }

    // the model refuses the names this would generate invalid WGSL for, so
    // whatever it accepts has to come back out of naga's own parser
    #[test]
    fn every_block_the_model_accepts_parses() {
        for names in [
            vec!["warp"],
            vec!["speed", "scale"],
            vec!["a", "b", "c", "d"],
            vec!["a", "b", "c", "d", "e"],
            (0..PARAMS_MAX).map(|_| "x").collect(),
        ] {
            let names: Vec<&str> = names;
            let distinct: Vec<String> = names
                .iter()
                .enumerate()
                .map(|(index, name)| format!("{name}{index}"))
                .collect();
            let distinct: Vec<&str> = distinct.iter().map(String::as_str).collect();
            assert!(declares(&distinct), "{distinct:?} should declare");
        }
        assert!(!declares(&[]), "an empty struct does not parse");
    }

    #[test]
    fn the_names_the_model_refuses_are_the_ones_naga_refuses() {
        for name in ["class", "Self", "NULL", "let", "fn", "virtual"] {
            assert!(!declares(&[name]), "naga reserves {name}");
        }
        // a param could otherwise take the name generated padding wants
        assert!(!declares(&["_pad1"]), "one param pads with _pad1");
    }
}
