//! renders shader previews through wgpu

mod buffer_viz;
mod compiler;
mod context;
mod executor;

pub(crate) use compiler::params_declaration;
pub(crate) use executor::{DEFAULT_SIZE, PREVIEW_FORMAT, PreviewRenderer, Uniforms, preview_size};
