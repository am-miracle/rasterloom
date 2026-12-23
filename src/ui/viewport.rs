//! schedules preview renders and displays the last successful frame

use std::{
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Context, Div, IntoElement, ObjectFit, Pixels, StyledImage, Window, canvas, div, img,
    prelude::*, px, rgb, rgba,
};

use crate::{
    gpu::{Pass, preview_size},
    graph::{NodeId, Tangle},
    state::Scale,
};

use super::{BORDER, ERROR, MONO_FONT, MUTED, PANEL, SMALL_SIZE, Workspace, empty, icon, pane};

/// Whether a preview waits for typing to settle or starts at once.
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

/// The deadline for the next frame and the wait until it. A render that
/// overran its slot gets no wait and sets the next deadline from now.
fn next_frame(deadline: Instant, now: Instant) -> (Instant, Duration) {
    let next = deadline + FRAME;
    if next > now {
        (next, next - now)
    } else {
        (now, Duration::ZERO)
    }
}

/// Frames a second from the gap between publications, and the render cost.
fn frame_rate(gap: Duration, render: Duration) -> (f32, f32) {
    let period = gap.as_secs_f32() * 1000.0;
    (
        1000.0 / period.max(f32::EPSILON),
        render.as_secs_f32() * 1000.0,
    )
}

impl Workspace {
    pub(super) fn clear_preview(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.preview_task = None;
        self.diagnostic = None;
        self.rendering = false;
        self.frame_rate = None;
        self.readback_bytes = 0;
        if let Some(frame) = self.frame.take() {
            cx.drop_image(frame, Some(window));
        }
    }

    /// What the preview renders, in the order it renders them, published where
    /// a running render can pick it up without the task being replaced.
    pub(super) fn publish_passes(&self) -> Result<Vec<Pass>, Tangle> {
        let order = self.project.passes()?;
        let at: BTreeMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(index, shader)| (*shader, index))
            .collect();
        let passes: Vec<Pass> = order
            .iter()
            .map(|shader| Pass {
                label: self.node_title(NodeId::Shader(*shader)),
                source: self.project.source(*shader).unwrap_or_default().to_owned(),
                params: self.project.params_for(*shader).to_vec(),
                inputs: self
                    .project
                    .inputs(*shader)
                    .map(|input| input.and_then(|shader| at.get(&shader).copied()))
                    .collect(),
            })
            .collect();
        self.preview_passes.replace(passes.clone());
        Ok(passes)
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
        let connected = match self.publish_passes() {
            Ok(passes) => passes,
            // the canvas refuses to build one, so this is a file that held one
            Err(tangle) => {
                self.preview_task = None;
                self.rendering = false;
                self.diagnostic = Some(tangle.to_string());
                cx.notify();
                return;
            }
        };
        // hidden: still compile for the diagnostic, but render no frames
        if !self.panel.visible {
            self.frame_rate = None;
            self.rendering = false;
            self.preview_task = (!connected.is_empty()).then(|| {
                let renderer = Arc::clone(&self.renderer);
                cx.spawn_in(window, async move |workspace, cx| {
                    if start == Start::Debounced {
                        cx.background_executor().timer(DEBOUNCE).await;
                    }
                    let result = cx
                        .background_spawn(async move { renderer.validate(&connected) })
                        .await;
                    let _ = workspace.update(cx, |workspace, cx| {
                        workspace.diagnostic = result.err();
                        cx.notify();
                    });
                })
            });
            cx.notify();
            return;
        }
        if connected.is_empty() {
            return;
        }
        self.rendering = true;
        let renderer = Arc::clone(&self.renderer);
        let clock = self.clock;
        let pane = Rc::clone(&self.preview_pane);
        let live = Rc::clone(&self.preview_passes);
        // replacing the task cancels the previous preview update
        self.preview_task = Some(cx.spawn_in(window, async move |workspace, cx| {
            if start == Start::Debounced {
                cx.background_executor().timer(DEBOUNCE).await;
            }
            // deadlines, not sleeps, hold the interval ADR 0006 asks for
            let mut deadline = Instant::now();
            let mut published: Option<Instant> = None;
            loop {
                let passes = live.borrow().clone();
                let drawn = passes.clone();
                let renderer = Arc::clone(&renderer);
                let time = clock.elapsed().as_secs_f32();
                let size = pane.get();
                let result = cx
                    .background_spawn(async move { renderer.render(&passes, time, size) })
                    .await;
                let animated = result.as_ref().is_ok_and(|preview| preview.animated);
                let elapsed = result.as_ref().ok().map(|preview| preview.elapsed);
                // measured frame to frame, not around the render
                let at = Instant::now();
                let gap = published.replace(at).map(|previous| at - previous);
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
                        workspace.frame_rate = elapsed
                            .filter(|_| animated)
                            .zip(gap)
                            .map(|(elapsed, gap)| frame_rate(gap, elapsed));
                        cx.notify();
                    })
                });
                if shown.is_err() {
                    break;
                }
                // a resize or a slider mid-render still owes one frame of what
                // it changed to
                if !animated && pane.get() == size && *live.borrow() == drawn {
                    let _ = workspace.update(cx, |workspace, _| workspace.rendering = false);
                    break;
                }
                let (next, wait) = next_frame(deadline, Instant::now());
                deadline = next;
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
            }
        }));
        cx.notify();
    }

    // the next frame renders at the size this reports
    fn measure_pane(&self, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let pane = Rc::clone(&self.preview_pane);
        let workspace = cx.entity().downgrade();
        canvas(
            move |bounds, window, cx| {
                let scale = window.scale_factor();
                let size = preview_size(
                    px_to_pixels(bounds.size.width, scale),
                    px_to_pixels(bounds.size.height, scale),
                );
                if pane.replace(size) == size {
                    return;
                }
                let _ = workspace.update(cx, |workspace, cx| {
                    // a live render picks up the new size itself
                    if !workspace.rendering {
                        workspace.queue_preview(window, cx);
                    }
                });
            },
            |_, (), _, _| (),
        )
        .absolute()
        .size_full()
    }

    pub(super) fn close_preview(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.panel.visible = false;
        // restart rather than drop: hiding stops frames, not checking
        self.start_preview(Start::Immediate, window, cx);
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
                .on_click(cx.listener(|view, _, window, cx| view.close_preview(window, cx))),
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
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.measure_pane(cx))
                    .child(content),
            )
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

#[cfg(test)]
mod tests {
    use super::*;

    // drives the scheduler over synthetic time, returning the gaps between
    // successive frames and the rate reported for the last of them
    fn cadence(render: Duration, frames: usize) -> (Vec<Duration>, (f32, f32)) {
        let mut now = Instant::now();
        let mut deadline = now;
        let mut published: Option<Instant> = None;
        let mut gaps = Vec::new();
        let mut rate = (0.0, 0.0);
        for _ in 0..frames {
            now += render;
            if let Some(previous) = published.replace(now) {
                let gap = now - previous;
                gaps.push(gap);
                rate = frame_rate(gap, render);
            }
            let (next, wait) = next_frame(deadline, now);
            deadline = next;
            now += wait;
        }
        (gaps, rate)
    }

    // waiting a fixed FRAME after each render instead would stretch every gap
    // to render + FRAME, and these would fail
    #[test]
    fn a_render_inside_its_slot_holds_the_fixed_interval() {
        let (gaps, (fps, ms)) = cadence(Duration::from_millis(20), 5);
        assert!(gaps.iter().all(|gap| *gap == FRAME), "{gaps:?}");
        assert!((ms - 20.0).abs() < 0.001, "render time should be reported");
        assert!(
            (fps - 30.3).abs() < 0.1,
            "33 ms apart is ~30 fps, got {fps}"
        );
    }

    #[test]
    fn a_render_that_overruns_its_slot_sets_its_own_pace() {
        let render = Duration::from_millis(100);
        let (gaps, (fps, _)) = cadence(render, 5);
        assert!(gaps.iter().all(|gap| *gap == render), "{gaps:?}");
        assert!((fps - 10.0).abs() < 0.01, "got {fps}");
    }
}
