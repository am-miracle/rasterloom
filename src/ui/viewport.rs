//! schedules preview renders and displays the last successful frame

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui::{
    Context, Div, IntoElement, ObjectFit, Pixels, StyledImage, Window, canvas, div, img,
    prelude::*, px, rgb, rgba,
};

use crate::{gpu::preview_size, state::Scale};

use super::{BORDER, ERROR, MONO_FONT, MUTED, PANEL, SMALL_SIZE, Workspace, empty, icon, pane};

/// Whether a preview waits for typing to settle or starts at once, so Run
/// feels immediate while keystrokes still coalesce.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    Debounced,
    Immediate,
}

// settle after a burst of keystrokes before recompiling
const DEBOUNCE: Duration = Duration::from_millis(160);
const FRAME: Duration = Duration::from_millis(33);

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a pane measured in device pixels is a small positive number"
)]
fn px_to_pixels(value: Pixels, scale: f32) -> u32 {
    (f32::from(value) * scale).max(0.0) as u32
}

impl Workspace {
    pub(super) fn clear_preview(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.preview_task = None;
        self.diagnostic = None;
        if let Some(frame) = self.frame.take() {
            cx.drop_image(frame, Some(window));
        }
    }

    pub(super) fn queue_preview(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.start_preview(Start::Debounced, window, cx);
    }

    pub(super) fn start_preview(
        &mut self,
        start: Start,
        window: &Window,
        cx: &mut Context<'_, Self>,
    ) {
        // a hidden pane has nothing to show, so stop paying for frames
        if !self.panel.visible {
            self.preview_task = None;
            self.frame_rate = None;
            cx.notify();
            return;
        }
        let Some(source) = self.project.output().and_then(|id| self.project.source(id)) else {
            return;
        };
        let source = source.to_owned();
        let renderer = Arc::clone(&self.renderer);
        let clock = self.clock;
        let pane = Rc::clone(&self.preview_pane);
        // replacing the task cancels the previous preview update
        self.preview_task = Some(cx.spawn_in(window, async move |workspace, cx| {
            if start == Start::Debounced {
                cx.background_executor().timer(DEBOUNCE).await;
            }
            loop {
                let source = source.clone();
                let renderer = Arc::clone(&renderer);
                let time = clock.elapsed().as_secs_f32();
                let size = pane.get();
                let result = cx
                    .background_spawn(async move { renderer.render(&source, time, size) })
                    .await;
                let animated = result.as_ref().is_ok_and(|preview| preview.animated);
                let elapsed = result.as_ref().ok().map(|preview| preview.elapsed);
                let shown = cx.update(|window, cx| {
                    workspace.update(cx, |workspace, cx| {
                        match result {
                            Ok(preview) => {
                                workspace.preview_size = preview.size;
                                workspace.readback_bytes = preview.readback_bytes;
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

    fn measure_pane(&self) -> impl IntoElement {
        let pane = Rc::clone(&self.preview_pane);
        canvas(
            move |bounds, window, _| {
                let scale = window.scale_factor();
                pane.set(preview_size(
                    px_to_pixels(bounds.size.width, scale),
                    px_to_pixels(bounds.size.height, scale),
                ));
            },
            |_, (), _, _| (),
        )
        .absolute()
        .size_full()
    }

    pub(super) fn close_preview(&mut self, cx: &mut Context<'_, Self>) {
        self.panel.visible = false;
        self.preview_task = None;
        self.frame_rate = None;
        cx.notify();
    }

    pub(super) fn open_preview(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.panel.visible = true;
        self.start_preview(Start::Immediate, window, cx);
    }

    pub(super) fn preview(&self, cx: &mut Context<'_, Self>) -> Div {
        let output = self.project.output();
        let preview = pane(
            "Live Preview",
            "eye",
            div()
                .id("close-preview")
                .rounded_sm()
                .p_0p5()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(BORDER)))
                .child(icon("close", MUTED))
                .on_click(cx.listener(|view, _, _, cx| view.close_preview(cx))),
        );
        let content = match &self.frame {
            Some(frame) => {
                let stale = self.diagnostic.is_some();
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_center()
                    .overflow_hidden()
                    .p_3()
                    .child(self.measure_pane())
                    // the image box hugs the frame so the badge sits on the pixels
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .overflow_hidden()
                            .rounded_md()
                            .child(img(Arc::clone(frame)).w_full().object_fit(
                                match self.panel.scale {
                                    Scale::Fit => ObjectFit::Contain,
                                    Scale::Actual => ObjectFit::None,
                                },
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .bottom_2()
                                    .right_2()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgba(0x0d11_17cc))
                                    .font_family(MONO_FONT)
                                    .text_size(px(SMALL_SIZE))
                                    .text_color(rgb(if stale { ERROR } else { MUTED }))
                                    .child(if stale {
                                        "Output (Texture2D) · last good frame".to_owned()
                                    } else {
                                        format!(
                                            "Output (Texture2D) · {}×{}",
                                            self.preview_size.0, self.preview_size.1
                                        )
                                    }),
                            ),
                    )
            }
            None if output.is_none() => empty("Connect a fragment shader to Output"),
            None if self.diagnostic.is_some() => empty("The connected shader could not render"),
            None => empty("Rendering preview…"),
        };
        let preview = preview
            .child(content)
            .when(self.panel.properties, |preview| {
                preview.child(self.node_properties(cx))
            });
        preview.when_some(output, |preview, shader| {
            preview.when(
                self.editor.as_ref().map(|editor| editor.shader) != Some(shader),
                |preview| {
                    preview.children(self.diagnostic.as_ref().map(|error| {
                        div()
                            .id("preview-diagnostic")
                            .max_h(px(145.0))
                            .overflow_y_scroll()
                            .p_3()
                            .bg(rgb(PANEL))
                            .font_family(MONO_FONT)
                            .text_color(rgb(ERROR))
                            .child(error.clone())
                    }))
                },
            )
        })
    }
}
