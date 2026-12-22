//! the node graph: draggable cards, their ports and the zoom controls

use std::{rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Div, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, canvas,
    div, point, prelude::*, px, rgb,
};

use crate::graph::{Position, ShaderId};

use super::{ACCENT, BORDER, MUTED, PANEL, TEXT, Workspace, button, icon, pane, shader_name};

pub(super) const NODE_WIDTH: f32 = 172.0;
// the port dot sits on the card edge, centred on its label row
pub(super) const PORT_ROW: f32 = 61.0;
const ZOOM_RANGE: [f32; 2] = [0.5, 2.0];
const ZOOM_STEP: f32 = 0.2;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Node {
    Shader(ShaderId),
    Output,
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
        let tint = match node {
            Node::Shader(_) => 0x1d_3b44,
            Node::Output => 0x33_244a,
        };
        div()
            .absolute()
            .left(px(at[0] * zoom))
            .top(px(at[1] * zoom))
            .w(px(NODE_WIDTH * zoom))
            .text_size(px(11.0 * zoom))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if selected { ACCENT } else { BORDER }))
            .bg(rgb(PANEL))
            .shadow_md()
            .child(
                div()
                    .id(match node {
                        Node::Shader(shader) => {
                            ("node-header", usize::try_from(shader).unwrap_or(0))
                        }
                        Node::Output => ("node-header", usize::MAX),
                    })
                    .flex()
                    .items_start()
                    .gap_2()
                    .cursor_pointer()
                    .px_3()
                    .py_2()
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
                            .child(div().text_xs().truncate().child(match node {
                                Node::Shader(shader) => shader_name(shader),
                                Node::Output => "Viewport Output".into(),
                            }))
                            .child(div().text_xs().text_color(rgb(MUTED)).child(match node {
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

    // the dot a wire meets, sitting on the card edge
    fn port(
        &self,
        node: Node,
        label: &'static str,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = match node {
            Node::Shader(shader) => self.project.output() == Some(shader),
            Node::Output => self.project.output().is_some(),
        };
        let dot = div()
            .absolute()
            .top(px(5.0))
            .size(px(9.0))
            .rounded_full()
            .border_1()
            .border_color(rgb(if live { ACCENT } else { BORDER }))
            .bg(rgb(if live { ACCENT } else { PANEL }));
        let row = div()
            .relative()
            .flex()
            .items_center()
            .text_xs()
            .text_color(rgb(if live { TEXT } else { MUTED }));
        match node {
            Node::Shader(shader) => row
                .id(("port", shader))
                .cursor_pointer()
                .justify_end()
                .child(label)
                .child(dot.right(px(-17.0)))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.wire_output(Some(shader), window, cx);
                })),
            Node::Output => row
                .id("port-output")
                .cursor_pointer()
                .child(label)
                .child(dot.left(px(-17.0)))
                .on_click(cx.listener(|view, _, window, cx| view.wire_output(None, window, cx))),
        }
    }

    fn node_body(&self, node: Node, cx: &mut Context<'_, Self>) -> Div {
        let body = div().flex().flex_col().gap_1().px_3().py_2();
        match node {
            Node::Shader(_) => body.child(self.port(node, "color (Texture2D)", cx)),
            Node::Output => {
                body.child(self.port(node, "image", cx))
                    .children(self.frame.as_ref().map(|frame| {
                        div()
                            .mt_1()
                            .rounded_md()
                            .overflow_hidden()
                            .h(px(48.0))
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
                .hover(|style| style.bg(rgb(BORDER)))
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
            .child(step("zoom-out", "dash", self.zoom - ZOOM_STEP))
            .child(step("zoom-reset", "crosshair", 1.0))
            .child(step("zoom-in", "plus", self.zoom + ZOOM_STEP))
            .child(
                div()
                    .px_1()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("{:.0}%", self.zoom * 100.0)),
            )
    }

    pub(super) fn graph(&self, cx: &mut Context<'_, Self>) -> Div {
        let wires: Vec<(Position, Position)> = self
            .project
            .output()
            .map(|shader| {
                (
                    self.project.position(shader),
                    self.project.output_position(),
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
