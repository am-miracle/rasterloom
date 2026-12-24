//! colour-maps a storage buffer into a preview frame

use crate::graph::Param;

use super::{
    compiler::{Access, buffer_declaration},
    executor::{Pass, Stage},
};

/// What the colour map calls the element count it was handed.
const COUNT: &str = "count";

// the buffer is laid out row-major over as square a grid as its count allows,
// so every element is on screen rather than smeared along one axis
const BODY: &str = r"
struct Params {
    count: f32,
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
};

@group(0) @binding(1) var<uniform> params: Params;

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let total = max(1u, u32(params.count));
    let columns = max(1u, u32(ceil(sqrt(max(1.0, params.count)))));
    let rows = (total + columns - 1u) / columns;
    let column = min(columns - 1u, u32(uv.x * f32(columns)));
    let row = min(rows - 1u, u32(uv.y * f32(rows)));
    let index = row * columns + column;
    if (index >= total) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let value = clamp(values[index], 0.0, 1.0);
    let cold = vec3<f32>(0.05, 0.25, 0.60);
    let warm = vec3<f32>(0.95, 0.65, 0.15);
    let hot = vec3<f32>(1.00, 1.00, 0.95);
    let colour = select(
        mix(cold, warm, value * 2.0),
        mix(warm, hot, value * 2.0 - 1.0),
        value > 0.5,
    );
    return vec4<f32>(colour, 1.0);
}
";

/// The built-in pass that shows a compute pass's buffer, for an Output a
/// compute pass feeds: there is no frame to read back without it.
pub(super) fn pass(label: &str, buffer: usize, elements: u32) -> Pass {
    Pass {
        label: label.to_owned(),
        source: format!("{}{BODY}", buffer_declaration(Access::Reads)),
        params: vec![Param {
            name: COUNT.to_owned(),
            value: count(elements),
            min: 0.0,
            max: count(elements),
        }],
        stage: Stage::Render {
            inputs: Vec::new(),
            buffer: Some(buffer),
        },
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an element count is clamped to 2^20, exact in f32"
)]
fn count(elements: u32) -> f32 {
    elements as f32
}
