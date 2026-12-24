//! defines the shader graph and its project file format

mod io;
mod model;
mod topo;

pub(crate) use model::{
    BUFFER_SLOT, ComputeId, ELEMENTS_MAX, Frame, NodeId, PAD_PREFIX, PARAMS_MAX, Param, Position,
    Project, ShaderId, TEXTURES_MAX, TextureId, UniformId,
};
pub(crate) use topo::Tangle;
