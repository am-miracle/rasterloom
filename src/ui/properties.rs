//! the Node Properties panel under the preview: target, format and scaling

use gpui::{Context, Div, SharedString, deferred, div, prelude::*, px, rgb};

use crate::{gpu::PREVIEW_FORMAT, graph::ShaderId, state::Scale};

use super::{ACCENT, BORDER, MUTED, PANEL, TEXT, Workspace, shader_name};

impl Workspace {
    // choosing a target here is the same rewire as the canvas port dots
    fn target_select(&self, label: String, cx: &mut Context<'_, Self>) -> Div {
        let open = self.panel.target_menu;
        let connected = self.project.output();
        let mut choices: Vec<(String, Option<ShaderId>)> = self
            .project
            .shaders()
            .map(|shader| (shader_name(shader), Some(shader)))
            .collect();
        choices.push(("None".to_owned(), None));

        div()
            .relative()
            .child(
                div()
                    .id("target-select")
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(BORDER)))
                    .text_color(rgb(if connected.is_some() { TEXT } else { MUTED }))
                    .child(label)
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
                        .children(choices.into_iter().map(|(name, shader)| {
                            div()
                                .id(SharedString::from(name.clone()))
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .rounded_sm()
                                .px_2()
                                .py_1()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(BORDER)))
                                .when(shader == connected, |row| row.text_color(rgb(ACCENT)))
                                .child(name)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.panel.target_menu = false;
                                    view.wire_output(shader, window, cx);
                                    cx.notify();
                                }))
                        })),
                ))
            })
    }

    pub(super) fn node_properties(&self, cx: &mut Context<'_, Self>) -> Div {
        let target = self
            .project
            .output()
            .map_or_else(|| "None".to_owned(), shader_name);
        let chip = |label: String, active: bool| {
            div()
                .rounded_md()
                .border_1()
                .border_color(rgb(BORDER))
                .px_2()
                .py_1()
                .text_color(rgb(if active { TEXT } else { MUTED }))
                .child(label)
        };
        div()
            .m_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_3()
                    .py_2()
                    .child(div().flex_1().child("Node Properties"))
                    .child(
                        div()
                            .id("close-properties")
                            .cursor_pointer()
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
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pb_3()
                    .child(div().text_color(rgb(MUTED)).child("Target:"))
                    .child(self.target_select(target, cx))
                    .child(chip(PREVIEW_FORMAT.to_owned(), false))
                    .child(
                        div()
                            .id("fit-actual")
                            .cursor_pointer()
                            .child(chip("100%".to_owned(), self.panel.scale == Scale::Actual))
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
            )
    }

    // the pane reports its own size so the next frame is rendered to fit it
}
