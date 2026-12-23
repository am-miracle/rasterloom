//! renders shader previews through wgpu

mod buffer_viz;
mod compiler;
mod context;
mod executor;

pub(crate) use compiler::{INPUT_PREFIX, inputs_declaration, params_declaration};
pub(crate) use executor::{DEFAULT_SIZE, PREVIEW_FORMAT, Pass, PreviewRenderer, preview_size};
