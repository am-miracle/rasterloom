//! the node graph: draggable cards, their ports and the zoom controls

use std::{rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Div, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Window, canvas, div, point, prelude::*, px, rgb,
};

use crate::graph::{Position, ShaderId};

use super::{
    ACCENT, BORDER, CARD, CONTROL, MUTED, OUTPUT_EDGE, OUTPUT_TINT, PANEL, SHADER_EDGE,
    SHADER_TINT, SMALL_SIZE, TEXT, TITLE_SIZE, Workspace, button, icon, pane, shader_name,
};

pub(super) const NODE_WIDTH: f32 = 172.0;
// a fixed header keeps every card's port row at the same offset, which is what
// lets the wire anchor be computed instead of measured
const HEADER_HEIGHT: f32 = 46.0;
const BODY_PAD: f32 = 8.0;
const ROW_HEIGHT: f32 = 18.0;
const PORT_CENTER: f32 = HEADER_HEIGHT + BODY_PAD + ROW_HEIGHT / 2.0;
const DOT: f32 = 9.0;
const ZOOM_RANGE: [f32; 2] = [0.5, 2.0];
const ZOOM_STEP: f32 = 0.2;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Node {
    Shader(ShaderId),
    Output,
}

/// Whether a port is part of the connected chain, which decides its tint.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Port {
    Live,
    Idle,
}

// the dot's top-left within its card, which `port_anchor` has to agree with
fn dot_offset(node: Node, zoom: f32) -> Point<f32> {
    let left = match node {
        Node::Shader(_) => NODE_WIDTH - DOT / 2.0,
        Node::Output => -DOT / 2.0,
    };
    point(left * zoom, (PORT_CENTER - DOT / 2.0) * zoom)
}

fn port_dot(node: Node, zoom: f32, port: Port) -> Div {
    let live = port == Port::Live;
    let offset = dot_offset(node, zoom);
    div()
        .absolute()
        .left(px(offset.x))
        .top(px(offset.y))
        .size(px(DOT * zoom))
        .rounded_full()
        .border_1()
        .border_color(rgb(if live { ACCENT } else { BORDER }))
        .bg(rgb(if live { ACCENT } else { PANEL }))
}

/// Where a wire meets this node, in canvas space: the exact centre of the dot
/// painted by `port_dot`, so the two can never drift apart.
pub(super) fn port_anchor(node: Node, at: Position, zoom: f32) -> Point<f32> {
    let x = match node {
        Node::Shader(_) => at[0] + NODE_WIDTH,
        Node::Output => at[0],
    };
    point(x * zoom, (at[1] + PORT_CENTER) * zoom)
}

impl Workspace {
    pub(super) fn wire_output(
        &mut self,
        shader: Option<ShaderId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy || self.project.output() == shader {
            return;
        }
        self.project.connect(shader);
        self.clear_preview(window, cx);
        self.queue_preview(window, cx);
        cx.notify();
    }

    pub(super) fn add_shader(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if let Some(shader) = self.project.add_shader() {
            self.select_shader(Some(shader), window, cx);
        } else {
            self.file_error = Some("This graph has exhausted its shader IDs.".into());
            cx.notify();
        }
    }

    pub(super) fn remove_shader(
        &mut self,
        shader: ShaderId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        if self.project.output() == Some(shader) {
            self.wire_output(None, window, cx);
        }
        self.project.remove_shader(shader);
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.shader == shader)
        {
            let next = self
                .project
                .output()
                .or_else(|| self.project.shaders().next());
            self.select_shader(next, window, cx);
        }
        cx.notify();
    }

    fn port_state(&self, node: Node) -> Port {
        let live = match node {
            Node::Shader(shader) => self.project.output() == Some(shader),
            Node::Output => self.project.output().is_some(),
        };
        if live { Port::Live } else { Port::Idle }
    }

    fn node_position(&self, node: Node) -> Position {
        match node {
            Node::Shader(shader) => self.project.position(shader),
            Node::Output => self.project.output_position(),
        }
    }

    fn move_node(&mut self, node: Node, to: Position) {
        match node {
            Node::Shader(shader) => self.project.set_position(shader, to),
            Node::Output => self.project.set_output_position(to),
        }
    }

    fn start_drag(&mut self, node: Node, mouse: Point<Pixels>, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        let origin = self.canvas_origin.get();
        let at = self.node_position(node);
        self.dragged = Some((
            node,
            point(
                mouse.x - origin.x - px(at[0] * self.zoom),
                mouse.y - origin.y - px(at[1] * self.zoom),
            ),
        ));
        cx.notify();
    }

    fn drag_node(&mut self, event: &MouseMoveEvent, cx: &mut Context<'_, Self>) {
        let Some((node, grab)) = self.dragged else {
            return;
        };
        if !event.dragging() {
            self.dragged = None;
            return;
        }
        let origin = self.canvas_origin.get();
        let to = [
            (f32::from(event.position.x - origin.x - grab.x) / self.zoom).max(0.0),
            (f32::from(event.position.y - origin.y - grab.y) / self.zoom).max(0.0),
        ];
        self.move_node(node, to);
        cx.notify();
    }

    pub(super) fn set_zoom(&mut self, zoom: f32, cx: &mut Context<'_, Self>) {
        self.zoom = zoom.clamp(ZOOM_RANGE[0], ZOOM_RANGE[1]);
        cx.notify();
    }

    fn node_card(&self, node: Node, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let at = self.node_position(node);
        let selected = match node {
            Node::Shader(shader) => {
                self.editor.as_ref().map(|editor| editor.shader) == Some(shader)
            }
            Node::Output => false,
        };
        let (tint, edge) = match node {
            Node::Shader(_) => (SHADER_TINT, SHADER_EDGE),
            Node::Output => (OUTPUT_TINT, OUTPUT_EDGE),
        };
        div()
            .absolute()
            .left(px(at[0] * zoom))
            .top(px(at[1] * zoom))
            .w(px(NODE_WIDTH * zoom))
            .text_size(px(SMALL_SIZE * zoom))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if selected { edge } else { BORDER }))
            .bg(rgb(CARD))
            .shadow_md()
            .child(port_dot(node, zoom, self.port_state(node)))
            .child(
                div()
                    .id(match node {
                        Node::Shader(shader) => {
                            ("node-header", usize::try_from(shader).unwrap_or(0))
                        }
                        Node::Output => ("node-header", usize::MAX),
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .h(px(HEADER_HEIGHT * zoom))
                    .px(px(12.0 * zoom))
                    .rounded_t_lg()
                    .bg(rgb(tint))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                            if let Node::Shader(shader) = node {
                                view.select_shader(Some(shader), window, cx);
                            }
                            view.start_drag(node, event.position, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(TITLE_SIZE * zoom))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(match node {
                                        Node::Shader(shader) => shader_name(shader),
                                        Node::Output => "Viewport Output".into(),
                                    }),
                            )
                            .child(div().truncate().text_color(rgb(MUTED)).child(match node {
                                Node::Shader(_) => "Fragment Shader Node",
                                Node::Output => "Output Node",
                            })),
                    )
                    .when_some(
                        match node {
                            Node::Shader(shader) => Some(shader),
                            Node::Output => None,
                        },
                        |header, shader| {
                            header.child(
                                div()
                                    .id(("remove", shader))
                                    .cursor_pointer()
                                    .child(icon("close", MUTED))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.remove_shader(shader, window, cx);
                                    })),
                            )
                        },
                    ),
            )
            .child(self.node_body(node, cx))
    }

    fn port(
        &self,
        node: Node,
        label: &'static str,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = self.port_state(node) == Port::Live;
        let row = div()
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT * self.zoom))
            .truncate()
            .text_color(rgb(if live { TEXT } else { MUTED }));
        match node {
            Node::Shader(shader) => row
                .id(("port", shader))
                .cursor_pointer()
                .justify_end()
                .child(label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.wire_output(Some(shader), window, cx);
                })),
            Node::Output => row
                .id("port-output")
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(|view, _, window, cx| view.wire_output(None, window, cx))),
        }
    }

    fn node_body(&self, node: Node, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let body = div()
            .flex()
            .flex_col()
            .gap_1()
            .px(px(12.0 * zoom))
            .py(px(BODY_PAD * zoom));
        match node {
            Node::Shader(_) => body.child(self.port(node, "color (Texture2D)", cx)),
            Node::Output => {
                body.child(self.port(node, "image", cx))
                    .children(self.frame.as_ref().map(|frame| {
                        div()
                            .mt_1()
                            .rounded_md()
                            .overflow_hidden()
                            .h(px(48.0 * zoom))
                            .child(
                                gpui::img(Arc::clone(frame))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Cover),
                            )
                    }))
            }
        }
    }

    fn zoom_controls(&self, cx: &mut Context<'_, Self>) -> Div {
        let step = |label: &'static str, glyph: &'static str, to: f32| {
            div()
                .id(label)
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded_md()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(CONTROL)))
                .child(icon(glyph, MUTED))
                .on_click(cx.listener(move |view, _, _, cx| view.set_zoom(to, cx)))
        };
        div()
            .absolute()
            .bottom_3()
            .right_3()
            .flex()
            .items_center()
            .gap_1()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .px_1()
            .py_1()
            .text_size(px(SMALL_SIZE))
            .child(step("zoom-out", "dash", self.zoom - ZOOM_STEP))
            .child(step("zoom-reset", "crosshair", 1.0))
            .child(step("zoom-in", "plus", self.zoom + ZOOM_STEP))
            .child(
                div()
                    .px_1()
                    .text_size(px(SMALL_SIZE))
                    .text_color(rgb(MUTED))
                    .child(format!("{:.0}%", self.zoom * 100.0)),
            )
    }

    pub(super) fn graph(&self, cx: &mut Context<'_, Self>) -> Div {
        let wires: Vec<(Point<f32>, Point<f32>)> = self
            .project
            .output()
            .map(|shader| {
                (
                    port_anchor(
                        Node::Shader(shader),
                        self.project.position(shader),
                        self.zoom,
                    ),
                    port_anchor(Node::Output, self.project.output_position(), self.zoom),
                )
            })
            .into_iter()
            .collect();
        let origin = Rc::clone(&self.canvas_origin);
        let shaders: Vec<_> = self.project.shaders().collect();
        let zoom = self.zoom;

        pane("Graph Canvas", "git_graph", super::pane_menu()).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                    view.drag_node(event, cx);
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|view, _: &MouseUpEvent, _, cx| {
                        if view.dragged.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            origin.set(bounds.origin);
                            bounds
                        },
                        move |_, bounds: Bounds<Pixels>, window, _| {
                            super::wires::paint_grid(bounds, zoom, window);
                            for (from, to) in &wires {
                                super::wires::paint_wire(bounds.origin, *from, *to, zoom, window);
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .children(
                    shaders
                        .into_iter()
                        .map(|shader| self.node_card(Node::Shader(shader), cx)),
                )
                .child(self.node_card(Node::Output, cx))
                .child(
                    div().absolute().top_3().right_3().child(
                        button("add-shader", "+ Add Node", self.control()).on_click(
                            cx.listener(|view, _, window, cx| view.add_shader(window, cx)),
                        ),
                    ),
                )
                .child(self.zoom_controls(cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // the wire used to be aimed with its own constants, which drifted from the
    // dot whenever a card's layout changed
    #[test]
    fn a_wire_anchors_on_the_centre_of_the_painted_dot() {
        let at: Position = [120.0, 64.0];
        for zoom in [0.5, 1.0, 1.7, 2.0] {
            for node in [Node::Shader(1), Node::Output] {
                let offset = dot_offset(node, zoom);
                let centre = point(
                    at[0] * zoom + offset.x + DOT * zoom / 2.0,
                    at[1] * zoom + offset.y + DOT * zoom / 2.0,
                );
                let anchor = port_anchor(node, at, zoom);
                assert!(
                    (anchor.x - centre.x).abs() < 0.001 && (anchor.y - centre.y).abs() < 0.001,
                    "anchor {anchor:?} missed the dot centre {centre:?} at zoom {zoom}"
                );
            }
        }
    }
}
