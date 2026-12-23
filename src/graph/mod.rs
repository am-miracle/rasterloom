//! defines the shader graph and its project file format

mod io;
mod model;
mod topo;

pub(crate) use model::{
    NodeId, PAD_PREFIX, PARAMS_MAX, Param, Position, Project, ShaderId, UniformId,
};
