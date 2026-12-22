//! shows the selected shader and controls its connection to output

use gpui::{Context, Div, div, prelude::*, rgb};

use crate::graph::ShaderId;

use super::{BORDER, MUTED, Workspace};

impl Workspace {
    pub(super) fn inspector(&self, shader: ShaderId, cx: &mut Context<'_, Self>) -> Div {
        let connected = self.project.output() == Some(shader);

        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .text_xs()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(super::icon("file", MUTED))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "fragment-shader-{shader}.wgsl{}",
                        if connected { " · connected" } else { "" }
                    )),
            )
            .child(
                super::icon_button(
                    "inspector-run",
                    "play",
                    "Run",
                    if connected {
                        self.control()
                    } else {
                        super::Control::Disabled
                    },
                )
                .flex_none()
                .border_1()
                .border_color(rgb(BORDER))
                .on_click(cx.listener(move |workspace, _, window, cx| {
                    workspace.rerun(window, cx);
                })),
            )
    }
}
