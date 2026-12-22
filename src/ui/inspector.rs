//! controls for the active node: its identity now, its uniforms once a
//! Uniform node can declare them

use gpui::{Div, div, prelude::*, rgb};

use crate::graph::ShaderId;

use super::{BORDER, MUTED};

pub(super) fn active_node(shader: ShaderId) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .text_xs()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(super::icon("file_code", MUTED))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_color(rgb(MUTED))
                .child(format!("fragment-shader-{shader}.wgsl")),
        )
}
