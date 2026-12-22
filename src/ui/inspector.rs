//! controls for the active node: its identity now, its uniforms once a
//! Uniform node can declare them

use gpui::{Div, div, prelude::*, px, rgb};

use crate::graph::ShaderId;

use super::{BORDER, MONO_FONT, MUTED, SMALL_SIZE};

pub(super) fn active_node(shader: ShaderId) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .font_family(MONO_FONT)
        .text_size(px(SMALL_SIZE))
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
