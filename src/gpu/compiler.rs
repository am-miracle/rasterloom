//! compiles wgsl fragments with the built-in full-screen vertex stage

use std::{collections::HashMap, sync::Mutex};

use wgpu::{
    BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingType, BlendState,
    BufferBindingType, BufferSize, ColorTargetState, ColorWrites, ComputePipeline,
    ComputePipelineDescriptor, Device, ErrorFilter, FragmentState, MultisampleState,
    PipelineCompilationOptions, PipelineLayout, PipelineLayoutDescriptor, PrimitiveState,
    RenderPipeline, RenderPipelineDescriptor, SamplerBindingType, ShaderModule,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, TextureFormat, TextureSampleType,
    TextureViewDimension, VertexState,
};

use crate::graph::{PAD_PREFIX, PARAMS_MAX, Param, TEXTURES_MAX};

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

// group 1 holds the frames a pass reads: one sampler, then a texture per slot
pub(super) const SAMPLER_BINDING: u32 = 0;
/// What a shader calls the sampler and the frames it reads, see ADR 0008.
pub(crate) const SAMPLER_NAME: &str = "frame_sampler";
pub(crate) const INPUT_PREFIX: &str = "input";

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

/// What a compute pass's dispatch covers when its WGSL does not say.
const WORKGROUP_DEFAULT: u32 = 64;
/// The entry point a compute pass declares, the counterpart of `fs_main`.
pub(crate) const COMPUTE_ENTRY: &str = "cs_main";

#[derive(Clone)]
pub(super) struct Shader {
    pub(super) pipeline: RenderPipeline,
    // a shader that binds Globals gets an advancing clock, see ADR 0006
    pub(super) animated: bool,
}

/// A compiled compute pass, with the group width its dispatch is counted in.
#[derive(Clone)]
pub(super) struct Kernel {
    pub(super) pipeline: ComputePipeline,
    pub(super) animated: bool,
    pub(super) workgroup: u32,
}

pub(super) struct Compiler {
    vertex: ShaderModule,
    uniforms: BindGroupLayout,
    inputs: BindGroupLayout,
    reads: BindGroupLayout,
    fills: BindGroupLayout,
    layout: PipelineLayout,
    compute_layout: PipelineLayout,
    compiled: Mutex<HashMap<String, Shader>>,
    kernels: Mutex<HashMap<String, Kernel>>,
}

// a uniform block a stage may read, declared or not, see ADR 0005. Compute
// passes read the same two blocks at the same addresses, so the visibility is
// the one thing they do not have to redeclare.
fn uniform_entry(binding: u32, size: u64) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT.union(ShaderStages::COMPUTE),
        ty: BindingType::Buffer {
            ty: BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: BufferSize::new(size),
        },
        count: None,
    }
}

// a frame a pass may sample, bound whether the shader declares it or not: the
// slots a graph leaves empty carry a blank texture so the layout never changes
fn texture_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

// the buffer a compute pass fills, bound to every pass whether it reaches for
// one or not, so a pass's own group 2 is there at the address it declares.
// Each layout names only the stage that uses it: a writable buffer visible to
// the fragment stage asks for FRAGMENT_WRITABLE_STORAGE, which an adapter can
// run compute perfectly well without
fn storage_entry(access: Access) -> BindGroupLayoutEntry {
    let (visibility, read_only) = match access {
        Access::Fills => (ShaderStages::COMPUTE, false),
        Access::Reads => (ShaderStages::FRAGMENT, true),
    };
    BindGroupLayoutEntry {
        binding: BUFFER_BINDING,
        visibility,
        ty: BindingType::Buffer {
            ty: BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: BufferSize::new(4),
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
        let entries: Vec<BindGroupLayoutEntry> = std::iter::once(BindGroupLayoutEntry {
            binding: SAMPLER_BINDING,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Sampler(SamplerBindingType::Filtering),
            count: None,
        })
        .chain((1..=TEXTURES_MAX).map(|slot| texture_entry(u32::from(slot))))
        .collect();
        let inputs = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Rasterloom inputs"),
            entries: &entries,
        });
        let reads = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Rasterloom buffer read"),
            entries: &[storage_entry(Access::Reads)],
        });
        let fills = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Rasterloom buffer fill"),
            entries: &[storage_entry(Access::Fills)],
        });
        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Rasterloom preview layout"),
            bind_group_layouts: &[Some(&uniforms), Some(&inputs), Some(&reads)],
            immediate_size: 0,
        });
        // the frames at group 1 go unread by a compute pass, but a bind group
        // cannot be skipped to reach the buffer at group 2
        let compute_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Rasterloom compute layout"),
            bind_group_layouts: &[Some(&uniforms), Some(&inputs), Some(&fills)],
            immediate_size: 0,
        });
        Self {
            vertex,
            uniforms,
            inputs,
            reads,
            fills,
            layout,
            compute_layout,
            compiled: Mutex::default(),
            kernels: Mutex::default(),
        }
    }

    pub(super) fn uniforms(&self) -> &BindGroupLayout {
        &self.uniforms
    }

    pub(super) fn inputs(&self) -> &BindGroupLayout {
        &self.inputs
    }

    pub(super) fn reads(&self) -> &BindGroupLayout {
        &self.reads
    }

    pub(super) fn fills(&self) -> &BindGroupLayout {
        &self.fills
    }

    pub(super) fn compile_compute(&self, device: &Device, source: &str) -> Result<Kernel, String> {
        if let Some(kernel) = self
            .kernels
            .lock()
            .ok()
            .and_then(|cache| cache.get(source).cloned())
        {
            return Ok(kernel);
        }

        let shader_scope = device.push_error_scope(ErrorFilter::Validation);
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Compute Pass"),
            source: ShaderSource::Wgsl(source.into()),
        });
        if let Some(error) = pollster::block_on(shader_scope.pop()) {
            return Err(error.to_string());
        }

        let pipeline_scope = device.push_error_scope(ErrorFilter::Validation);
        let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Rasterloom compute"),
            layout: Some(&self.compute_layout),
            module: &module,
            entry_point: Some(COMPUTE_ENTRY),
            compilation_options: PipelineCompilationOptions::default(),
            cache: None,
        });
        if let Some(error) = pollster::block_on(pipeline_scope.pop()) {
            return Err(error.to_string());
        }

        let kernel = Kernel {
            pipeline,
            animated: binds_globals(source),
            workgroup: workgroup_size(source)?,
        };
        if let Ok(mut cache) = self.kernels.lock() {
            if cache.len() >= CACHE_LIMIT {
                cache.clear();
            }
            cache.insert(source.to_owned(), kernel.clone());
        }
        Ok(kernel)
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

/// The declaration a shader needs in order to sample the frames arriving on
/// these slots, for the card to copy. The sampler comes with them, because a
/// texture is of no use without one.
pub(crate) fn inputs_declaration(slots: &[u8]) -> Option<String> {
    let mut wanted: Vec<u8> = slots
        .iter()
        .copied()
        .filter(|slot| (1..=TEXTURES_MAX).contains(slot))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    if wanted.is_empty() {
        return None;
    }
    let textures: Vec<String> = wanted
        .iter()
        .map(|slot| {
            format!("@group(1) @binding({slot}) var {INPUT_PREFIX}{slot}: texture_2d<f32>;\n")
        })
        .collect();
    Some(format!(
        "@group(1) @binding({SAMPLER_BINDING}) var {SAMPLER_NAME}: sampler;\n{}",
        textures.join("")
    ))
}

/// The group a compute pass's storage buffer is bound in, kept clear of the
/// params at group 0 and the frames at group 1.
pub(super) const BUFFER_GROUP: u32 = 2;
pub(super) const BUFFER_BINDING: u32 = 0;
/// What the buffer is called in the WGSL on both sides of the connection.
pub(crate) const BUFFER_NAME: &str = "values";

/// How a pass reaches the storage buffer: a compute pass fills it, a shader
/// reading it never writes back.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Fills,
    Reads,
}

/// The declaration a pass needs in order to reach the storage buffer, for the
/// card to copy.
pub(crate) fn buffer_declaration(access: Access) -> String {
    let access = match access {
        Access::Fills => "read_write",
        Access::Reads => "read",
    };
    format!(
        "@group({BUFFER_GROUP}) @binding({BUFFER_BINDING})          var<storage, {access}> {BUFFER_NAME}: array<f32>;\n"
    )
}

/// How many invocations one workgroup covers, which is what the element count
/// is divided by to dispatch.
///
/// Read off the entry point the pipeline was built against rather than the
/// first compute stage in the module, since a kernel may declare several. A
/// width an `override` decides is not known here at all, and dispatching the
/// declared one would either leave values unwritten or run groups that are not
/// there, so it is refused instead.
fn workgroup_size(source: &str) -> Result<u32, String> {
    let Ok(module) = wgpu::naga::front::wgsl::parse_str(source) else {
        // wgpu already accepted this source, so a parse failure is our bug
        return Ok(WORKGROUP_DEFAULT);
    };
    let Some(entry) = module.entry_points.iter().find(|entry| {
        entry.stage == wgpu::naga::ShaderStage::Compute && entry.name == COMPUTE_ENTRY
    }) else {
        return Ok(WORKGROUP_DEFAULT);
    };
    if entry
        .workgroup_size_overrides
        .is_some_and(|axes| axes[0].is_some())
    {
        return Err(format!(
            "@workgroup_size must be a literal on x, not an override, \
             so {COMPUTE_ENTRY} can be dispatched over its elements"
        ));
    }
    Ok(entry.workgroup_size[0].max(1))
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

    // the layout binds a frame a slot whether the shader declares it or not,
    // so what the card offers to paste has to parse and match that layout
    #[test]
    fn every_frame_declaration_parses_at_the_binding_it_is_bound_to() {
        assert_eq!(inputs_declaration(&[]), None, "no slot, nothing to declare");
        assert_eq!(
            inputs_declaration(&[0, TEXTURES_MAX + 1]),
            None,
            "those are not texture slots"
        );
        for slots in [vec![1], vec![2], vec![1, 2], (1..=TEXTURES_MAX).collect()] {
            let declaration = inputs_declaration(&slots).unwrap();
            let module = wgpu::naga::front::wgsl::parse_str(&declaration)
                .unwrap_or_else(|error| panic!("{slots:?}: {error}\n{declaration}"));
            let bound: Vec<u32> = module
                .global_variables
                .iter()
                .filter_map(|(_, variable)| variable.binding.as_ref())
                .filter(|binding| binding.group == 1)
                .map(|binding| binding.binding)
                .collect();
            for slot in &slots {
                assert!(bound.contains(&u32::from(*slot)), "{slots:?}: {bound:?}");
            }
            assert!(
                bound.contains(&SAMPLER_BINDING),
                "a frame is of no use without the sampler"
            );
            assert!(declaration.contains(SAMPLER_NAME) && declaration.contains(INPUT_PREFIX));
        }
        // a slot asked for twice is declared once, since WGSL would refuse it
        assert_eq!(inputs_declaration(&[1, 1]), inputs_declaration(&[1]));
    }

    // group 2 is bound to every pass, so the declaration the card copies has
    // to land at the address the layout holds the buffer at
    #[test]
    fn the_buffer_declaration_parses_at_the_binding_it_is_bound_to() {
        for access in [Access::Fills, Access::Reads] {
            let declaration = buffer_declaration(access);
            let module = wgpu::naga::front::wgsl::parse_str(&declaration)
                .unwrap_or_else(|error| panic!("{error}\n{declaration}"));
            let bound: Vec<(u32, u32)> = module
                .global_variables
                .iter()
                .filter_map(|(_, variable)| variable.binding.as_ref())
                .map(|binding| (binding.group, binding.binding))
                .collect();
            assert_eq!(bound, vec![(BUFFER_GROUP, BUFFER_BINDING)], "{declaration}");
            assert!(declaration.contains(BUFFER_NAME), "{declaration}");
        }
        assert_ne!(
            buffer_declaration(Access::Fills),
            buffer_declaration(Access::Reads),
            "a shader reading a buffer never writes back to it"
        );
    }

    // the dispatch count is derived from this, so a kernel that declares a
    // width other than the default has to be read rather than assumed
    #[test]
    fn a_kernel_dispatches_in_the_groups_it_declares() {
        let kernel = |width: &str, entry: &str| {
            format!(
                "{}@compute @workgroup_size({width})\nfn {entry}() {{ values[0] = 1.0; }}\n",
                buffer_declaration(Access::Fills)
            )
        };
        assert_eq!(workgroup_size(&kernel("32", COMPUTE_ENTRY)), Ok(32));
        assert_eq!(workgroup_size(&kernel("256", COMPUTE_ENTRY)), Ok(256));
        assert_eq!(
            workgroup_size("@fragment fn fs_main() {}"),
            Ok(WORKGROUP_DEFAULT),
            "a pass with no compute stage falls back"
        );

        // the pipeline runs cs_main, so another stage's width is not the one
        // the dispatch is counted in
        let several = format!(
            "{}\n{}",
            kernel("8", "helper"),
            "@compute @workgroup_size(128)\nfn cs_main() { values[1] = 1.0; }\n"
        );
        assert_eq!(workgroup_size(&several), Ok(128), "{several}");

        // an override is not known until the pipeline is built, so dispatching
        // the declared width would be a guess
        let overridden = format!(
            "override width: u32 = 64u;\n{}",
            kernel("width", COMPUTE_ENTRY)
        );
        assert!(workgroup_size(&overridden).is_err(), "{overridden}");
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
