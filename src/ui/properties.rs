//! the Node Properties panel under the preview: target, format and scaling

use gpui::{Context, Div, SharedString, deferred, div, prelude::*, px, rgb};

use crate::{gpu::PREVIEW_FORMAT, graph::NodeId, state::Scale};

use super::{ACCENT, BORDER, CONTROL, LABEL_SIZE, MUTED, PANEL, TEXT, Workspace};

impl Workspace {
    // choosing a target here is the same rewire as the canvas port dots
    fn target_select(&self, label: String, cx: &mut Context<'_, Self>) -> Div {
        let open = self.panel.target_menu;
        let connected = self.project.output_node();
        // a compute pass may feed the Output too, and is shown colour-mapped
        let mut choices: Vec<(String, Option<NodeId>)> = self
            .project
            .shaders()
            .map(NodeId::Shader)
            .chain(self.project.computes().map(NodeId::Compute))
            .map(|node| (self.node_title(node), Some(node)))
            .collect();
        choices.push(("None".to_owned(), None));

        div()
            .relative()
            .min_w_0()
            .child(
                div()
                    .id("target-select")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .bg(rgb(CONTROL))
                    .hover(|style| style.bg(rgb(BORDER)))
                    .text_color(rgb(if connected.is_some() { TEXT } else { MUTED }))
                    // the target name is what gives way when the pane narrows
                    .child(div().min_w_0().truncate().child(label))
                    .child(super::icon("chevron_down", MUTED))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.panel.target_menu = !view.panel.target_menu;
                        cx.notify();
                    })),
            )
            .when(open, |wrapper| {
                wrapper.child(deferred(
                    div()
                        .absolute()
                        .bottom(px(28.0))
                        .left_0()
                        .w(px(190.0))
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .bg(rgb(PANEL))
                        .shadow_lg()
                        .p_1()
                        .children(choices.into_iter().map(|(name, node)| {
                            // GPUI tracks a pending click by id, and two cards
                            // may carry the same title
                            let id = node.map_or_else(
                                || "target-none".to_owned(),
                                |node| format!("target-{node}"),
                            );
                            div()
                                .id(SharedString::from(id))
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .rounded_sm()
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(BORDER)))
                                .when(node == connected, |row| row.text_color(rgb(ACCENT)))
                                .child(name)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.panel.target_menu = false;
                                    view.wire_output(node, window, cx);
                                    cx.notify();
                                }))
                        })),
                ))
            })
    }

    pub(super) fn node_properties(&self, cx: &mut Context<'_, Self>) -> Div {
        let target = self
            .project
            .output_node()
            .map_or_else(|| "None".to_owned(), |node| self.node_title(node));
        let chip = |label: String, active: bool| {
            div()
                .rounded_md()
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(CONTROL))
                .px_2()
                .py_1()
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .child(label)
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .m_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .text_size(px(LABEL_SIZE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child("Node Properties"))
                    .child(
                        div()
                            .id("close-properties")
                            .flex_none()
                            .rounded_sm()
                            .p_0p5()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(BORDER)))
                            .child(super::icon("close", MUTED))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.panel.properties = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(div().flex_none().text_color(rgb(MUTED)).child("Target:"))
                            .child(self.target_select(target, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1p5()
                            .child(chip(PREVIEW_FORMAT.to_owned(), false))
                            .child(
                                div()
                                    .id("fit-actual")
                                    .cursor_pointer()
                                    .child(chip(
                                        "100%".to_owned(),
                                        self.panel.scale == Scale::Actual,
                                    ))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.panel.scale = Scale::Actual;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("fit-contain")
                                    .cursor_pointer()
                                    .child(chip("Fit".to_owned(), self.panel.scale == Scale::Fit))
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.panel.scale = Scale::Fit;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    // the pane reports its own size so the next frame is rendered to fit it
}
