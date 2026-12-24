//! schedules preview renders and displays the last successful frame

use std::{
    collections::BTreeMap,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    Context, Div, IntoElement, ObjectFit, Pixels, StyledImage, Window, canvas, div, img,
    prelude::*, px, rgb, rgba,
};

use crate::{
    gpu::{Failure, Pass, Source, Stage, preview_size},
    graph::{Frame, NodeId, Tangle},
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
        self.blamed = None;
        self.rendering = false;
        self.frame_rate = None;
        self.readback_bytes = 0;
        self.timings.clear();
        self.renderer.forget_frame();
        if let Some(frame) = self.frame.take() {
            cx.drop_image(frame, Some(window));
        }
    }

    /// What the preview renders, in the order it renders them, published where
    /// a running render can pick it up without the task being replaced.
    pub(super) fn publish_passes(&mut self) -> Result<Vec<Pass>, Tangle> {
        let order = self.project.passes()?;
        let at: BTreeMap<_, _> = order
            .iter()
            .enumerate()
            .map(|(index, pass)| (*pass, index))
            .collect();
        let passes: Vec<Pass> = order
            .iter()
            .map(|pass| Pass {
                label: self.node_title(*pass),
                source: self
                    .project
                    .pass_source(*pass)
                    .unwrap_or_default()
                    .to_owned(),
                params: self.project.params_for(*pass).to_vec(),
                stage: self.stage(*pass, &at),
            })
            .collect();
        self.preview_passes.replace(passes.clone());
        self.preview_order = order;
        Ok(passes)
    }

    /// What one pass does, with every pass it reads named by its place in the
    /// order rather than by its node id.
    fn stage(&self, pass: NodeId, at: &BTreeMap<NodeId, usize>) -> Stage {
        match pass {
            NodeId::Compute(compute) => Stage::Compute {
                elements: self.project.elements(compute),
            },
            NodeId::Shader(shader) => Stage::Render {
                inputs: self
                    .project
                    .inputs(shader)
                    .map(|input| self.source(input, at))
                    .collect(),
                buffer: self
                    .project
                    .buffer(shader)
                    .and_then(|from| at.get(&NodeId::Compute(from)).copied()),
            },
            NodeId::Uniform(_) | NodeId::Texture(_) | NodeId::Output => Stage::default(),
        }
    }

    /// What one texture slot samples: an earlier pass by its place in the
    /// order, or an imported file by the path it was decoded from.
    fn source(&self, input: Option<Frame>, at: &BTreeMap<NodeId, usize>) -> Source {
        match input {
            Some(Frame::Pass(from)) => at
                .get(&NodeId::Shader(from))
                .copied()
                .map_or(Source::Blank, Source::Pass),
            Some(Frame::Image(texture)) => self
                .project
                .texture_path(texture)
                .map_or(Source::Blank, |path| Source::Image(PathBuf::from(path))),
            None => Source::Blank,
        }
    }

    pub(super) fn queue_preview(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        self.start_preview(Start::Debounced, window, cx);
    }

    /// Whether the diagnostic in hand is the one to show under this pass.
    ///
    /// A failure names the pass it came from, so the error sits under that
    /// source wherever in the chain it is. One that names no pass — a tangle
    /// with no cycle to point at, or a GPU that never started — belongs to the
    /// pass the Output reads, since that is the render that did not happen.
    pub(super) fn shows_error(&self, pass: NodeId) -> bool {
        if self.diagnostic.is_none() {
            return false;
        }
        match self.blamed {
            Some(blamed) => blamed == pass,
            None => self.project.output_node() == Some(pass),
        }
    }

    fn report(&mut self, failure: Option<Failure>) {
        self.blamed = failure
            .as_ref()
            .and_then(|failure| blamed_at(&self.preview_order, failure.at));
        self.diagnostic = failure.map(|failure| failure.message);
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
                self.blamed = tangle.at();
                cx.notify();
                return;
            }
        };
        // hidden: still compile for the diagnostic, but render no frames
        if !self.panel.visible {
            self.frame_rate = None;
            // nothing is being drawn, so the cards have nothing left to report
            self.timings.clear();
            self.renderer.forget_frame();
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
                        workspace.report(result.err());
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

                                // a frame already reported on says nothing
                                if let Some(spans) = &preview.timings {
                                    workspace.timings = timed(&workspace.preview_order, spans);
                                }
                                if let Some(old) = workspace.frame.replace(Arc::new(preview.image))
                                {
                                    cx.drop_image(old, Some(window));
                                }
                                workspace.report(None);
                            }
                            // keep the last successful frame when an edit fails
                            Err(error) => workspace.report(Some(error)),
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
        let output = self.project.output_node();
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
            None if output.is_none() => empty("Connect a shader or compute pass to Output"),
            None if self.diagnostic.is_some() => empty("The connected pass could not render"),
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
        // the editor shows the error under the source that failed; this is
        // for when that source is not the one open
        let shown = self
            .editor
            .as_ref()
            .is_some_and(|editor| self.shows_error(editor.pass));
        preview.when(output.is_some() && !shown, |preview| {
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
        })
    }
}

/// The pass a failure came from, resolved against the order the chain was
/// published in.
///
/// The built-in colour map is appended past the end of that order and belongs
/// to the pass whose buffer it was showing.
fn blamed_at(order: &[NodeId], at: Option<usize>) -> Option<NodeId> {
    let at = at?;
    order.get(at).or_else(|| order.last()).copied()
}

/// What each pass spent, resolved from the order the chain was published in to
/// the cards that chain was built from.
fn timed(order: &[NodeId], spans: &[Duration]) -> BTreeMap<NodeId, Duration> {
    order.iter().copied().zip(spans.iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // an upstream pass's error used to land under whichever source the editor
    // had open, because only the Output's own pass showed a diagnostic
    #[test]
    fn a_failure_is_resolved_to_the_pass_it_came_from() {
        let order = [NodeId::Compute(1), NodeId::Shader(2), NodeId::Shader(1)];
        assert_eq!(blamed_at(&order, Some(0)), Some(NodeId::Compute(1)));
        assert_eq!(blamed_at(&order, Some(2)), Some(NodeId::Shader(1)));
        assert_eq!(blamed_at(&order, None), None, "no pass failed");
        // the colour map is appended past the chain and stands for the pass
        // whose buffer it shows
        assert_eq!(blamed_at(&order, Some(3)), Some(NodeId::Shader(1)));
        assert_eq!(blamed_at(&[], Some(0)), None);
    }

    #[test]
    fn each_pass_is_timed_under_the_card_it_ran_for() {
        let order = [NodeId::Compute(1), NodeId::Shader(1)];
        let spans = [Duration::from_micros(40), Duration::from_micros(900)];
        let cards = timed(&order, &spans);
        assert_eq!(cards.get(&NodeId::Compute(1)), Some(&spans[0]));
        assert_eq!(cards.get(&NodeId::Shader(1)), Some(&spans[1]));
        // an adapter that cannot measure a pass leaves every card bare
        assert!(timed(&order, &[]).is_empty());
    }

    // two cards may carry the same title, and a title may hold a colon, so the
    // routing cannot be read back out of the message
    #[test]
    fn a_tangle_names_the_pass_it_was_found_at() {
        assert_eq!(
            Tangle::Cycle(NodeId::Shader(2)).at(),
            Some(NodeId::Shader(2))
        );
        assert_eq!(
            Tangle::TooDeep.at(),
            None,
            "a long chain blames no one pass"
        );
    }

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
