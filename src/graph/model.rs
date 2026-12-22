//! stores shader drafts and the connection to the single output

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub(super) const VERSION: u32 = 1;
const GRADIENT: &str = r"@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let blue = vec3<f32>(0.18, 0.40, 0.95);
    let amber = vec3<f32>(1.0, 0.64, 0.22);
    let color = mix(blue, amber, uv.x);
    return vec4<f32>(color * (1.0 - 0.45 * uv.y), 1.0);
}
";

pub(crate) type ShaderId = u64;

pub(crate) type Position = [f32; 2];

const OUTPUT_AT: Position = [360.0, 150.0];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Project {
    pub(super) version: u32,
    shaders: BTreeMap<ShaderId, String>,
    // the shader connected to the graph's single output
    output: Option<ShaderId>,
    // absent in projects saved before nodes could be dragged
    #[serde(default)]
    positions: BTreeMap<ShaderId, Position>,
    #[serde(default)]
    output_at: Option<Position>,
}

impl Project {
    pub(crate) fn new() -> Self {
        Self {
            version: VERSION,
            shaders: BTreeMap::from([(1, GRADIENT.to_owned())]),
            output: Some(1),
            positions: BTreeMap::new(),
            output_at: None,
        }
    }

    pub(crate) fn position(&self, shader: ShaderId) -> Position {
        self.positions
            .get(&shader)
            .copied()
            .unwrap_or_else(|| default_position(shader))
    }

    pub(crate) fn set_position(&mut self, shader: ShaderId, at: Position) {
        if self.shaders.contains_key(&shader) {
            self.positions.insert(shader, at);
        }
    }

    pub(crate) fn clear_positions(&mut self) {
        self.positions.clear();
        self.output_at = None;
    }

    pub(crate) fn output_position(&self) -> Position {
        self.output_at.unwrap_or(OUTPUT_AT)
    }

    pub(crate) fn set_output_position(&mut self, at: Position) {
        self.output_at = Some(at);
    }

    pub(crate) fn shaders(&self) -> impl Iterator<Item = ShaderId> + '_ {
        self.shaders.keys().copied()
    }

    pub(crate) fn source(&self, id: ShaderId) -> Option<&str> {
        self.shaders.get(&id).map(String::as_str)
    }

    pub(crate) fn set_source(&mut self, id: ShaderId, source: String) -> bool {
        let Some(current) = self.shaders.get_mut(&id) else {
            return false;
        };
        if *current == source {
            return false;
        }
        *current = source;
        true
    }

    pub(crate) fn add_shader(&mut self) -> Option<ShaderId> {
        let id = self
            .shaders
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)?;
        self.shaders.insert(id, GRADIENT.to_owned());
        Some(id)
    }

    pub(crate) fn remove_shader(&mut self, id: ShaderId) {
        self.shaders.remove(&id);
        self.positions.remove(&id);
        if self.output == Some(id) {
            self.output = None;
        }
    }

    pub(crate) fn output(&self) -> Option<ShaderId> {
        self.output
    }

    pub(crate) fn connect(&mut self, shader: Option<ShaderId>) {
        self.output = shader.filter(|id| self.shaders.contains_key(id));
    }
}

// stagger new nodes down the canvas until the user drags them
fn default_position(shader: ShaderId) -> Position {
    let step = f32::from(u8::try_from(shader.saturating_sub(1) % 6).unwrap_or(0));
    [40.0 + 14.0 * step, 40.0 + 104.0 * step]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_the_connected_shader_leaves_output_disconnected() {
        let mut project = Project::new();
        let output = project.output().unwrap();
        project.remove_shader(output);
        assert!(project.output().is_none());
        assert!(project.source(output).is_none());
    }
}
