//! renders shader previews through wgpu

mod buffer_viz;
mod compiler;
mod context;
mod executor;
mod images;

pub(crate) use compiler::{
    Access, INPUT_PREFIX, buffer_declaration, inputs_declaration, params_declaration,
};
pub(crate) use executor::{
    DEFAULT_SIZE, Failure, PREVIEW_FORMAT, Pass, PreviewRenderer, Source, Stage, preview_size,
};
