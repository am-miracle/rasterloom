//! schedules preview renders and displays the last successful frame

use std::{sync::Arc, time::Duration};

use gpui::{Context, Div, ObjectFit, StyledImage, Window, div, img, prelude::*, px, rgb};

use crate::gpu::{PREVIEW_FORMAT, PREVIEW_SIZE};

use super::{BORDER, ERROR, MUTED, PANEL, TEXT, Workspace, empty, pane, shader_name};

// settle after a burst of keystrokes before recompiling
const DEBOUNCE: Duration = Duration::from_millis(160);
const FRAME: Duration = Duration::from_millis(33);

impl Workspace {
    pub(super) fn clear_preview(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.preview_task = None;
        self.diagnostic = None;
        if let Some(frame) = self.frame.take() {
            cx.drop_image(frame, Some(window));
        }
    }

    pub(super) fn queue_preview(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        let Some(source) = self.project.output().and_then(|id| self.project.source(id)) else {
            return;
        };
        let source = source.to_owned();
        let renderer = Arc::clone(&self.renderer);
        let clock = self.clock;
        // replacing the task cancels the previous preview update
        self.preview_task = Some(cx.spawn_in(window, async move |workspace, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            loop {
                let source = source.clone();
                let renderer = Arc::clone(&renderer);
                let time = clock.elapsed().as_secs_f32();
                let result = cx
                    .background_spawn(async move { renderer.render(&source, time) })
                    .await;
                let animated = result.as_ref().is_ok_and(|preview| preview.animated);
                let elapsed = result.as_ref().ok().map(|preview| preview.elapsed);
                let shown = cx.update(|window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        match result {
                            Ok(preview) => {
                                if let Some(old) = workspace.frame.replace(Arc::new(preview.image))
                                {
                                    cx.drop_image(old, Some(window));
                                }
                                workspace.diagnostic = None;
                            }
                            // keep the last successful frame when an edit fails
                            Err(error) => workspace.diagnostic = Some(error),
                        }
                        workspace.frame_rate = elapsed.filter(|_| animated).map(|elapsed| {
                            let ms = elapsed.as_secs_f32() * 1000.0;
                            let budget = ms.max(FRAME.as_secs_f32() * 1000.0);
                            (1000.0 / budget, ms)
                        });
                        cx.notify();
                    })
                });
                if !animated || shown.is_err() {
                    break;
                }
                cx.background_executor().timer(FRAME).await;
            }
        }));
        cx.notify();
    }

    fn node_properties(&self, cx: &mut Context<'_, Self>) -> Div {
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
                                view.properties = false;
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
                    .child(chip(target, self.project.output().is_some()))
                    .child(chip(PREVIEW_FORMAT.to_owned(), false))
                    .child(
                        div()
                            .id("fit-actual")
                            .cursor_pointer()
                            .child(chip("100%".to_owned(), !self.fit))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.fit = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("fit-contain")
                            .cursor_pointer()
                            .child(chip("Fit".to_owned(), self.fit))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.fit = true;
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn preview(&self, cx: &mut Context<'_, Self>) -> Div {
        let output = self.project.output();
        let preview = pane("Live Preview", "eye");
        let content = match &self.frame {
            Some(frame) => div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .p_3()
                .child(img(Arc::clone(frame)).size_full().object_fit(if self.fit {
                    ObjectFit::Contain
                } else {
                    ObjectFit::None
                }))
                .child(
                    div()
                        .absolute()
                        .bottom_5()
                        .right_5()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(PANEL))
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!(
                            "Output (Texture2D) · {}×{}",
                            PREVIEW_SIZE.0, PREVIEW_SIZE.1
                        )),
                ),
            None if output.is_none() => empty("Connect a fragment shader to Output"),
            None if self.diagnostic.is_some() => empty("The connected shader could not render"),
            None => empty("Rendering preview…"),
        };
        let preview = preview.child(content).when(self.properties, |preview| {
            preview.child(self.node_properties(cx))
        });
        preview.when_some(output, |preview, shader| {
            let stale = self.frame.is_some() && self.diagnostic.is_some();
            let label = if stale {
                format!("{} · Last successful frame", shader_name(shader))
            } else {
                shader_name(shader)
            };
            preview
                .child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(label),
                )
                .when(
                    self.editor.as_ref().map(|editor| editor.shader) != Some(shader),
                    |preview| {
                        preview.children(self.diagnostic.as_ref().map(|error| {
                            div()
                                .id("preview-diagnostic")
                                .max_h(px(145.0))
                                .overflow_y_scroll()
                                .p_3()
                                .bg(rgb(PANEL))
                                .text_sm()
                                .text_color(rgb(ERROR))
                                .child(error.clone())
                        }))
                    },
                )
        })
    }
}
