//! the node graph: draggable cards, their ports and the zoom controls

use std::{rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Div, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, Window, canvas, deferred, div, point, prelude::*, px, rgb,
};

use crate::graph::{NodeId, Position, ShaderId, UniformId};

use super::{
    ACCENT, BORDER, CARD, CONTROL, MUTED, OUTPUT_EDGE, OUTPUT_TINT, PANEL, SHADER_EDGE,
    SHADER_TINT, SMALL_SIZE, TEXT, TITLE_SIZE, UNIFORM_EDGE, UNIFORM_TINT, Workspace, button, icon,
    pane, viewport::Start,
};

pub(super) const NODE_WIDTH: f32 = 172.0;
// a fixed header keeps every port row at the same offset
const HEADER_HEIGHT: f32 = 46.0;
const BODY_PAD: f32 = 8.0;
const ROW_HEIGHT: f32 = 18.0;
// the body is a flex column with `gap_1` between its rows
const ROW_GAP: f32 = 4.0;
const DOT: f32 = 9.0;
const ZOOM_RANGE: [f32; 2] = [0.5, 2.0];
const ZOOM_STEP: f32 = 0.2;

/// A port on a card: which edge of it, and which body row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Port {
    side: Side,
    row: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    In,
    Out,
}

/// Whether a port is part of the connected chain.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wired {
    Live,
    Idle,
}

// every node takes its one connection on its first row
const INPUT: Port = Port {
    side: Side::In,
    row: 0,
};

/// The port a connection leaves this node from: a shader hands on the image it
/// drew, under the params row it reads.
fn output_port(node: NodeId) -> Port {
    Port {
        side: Side::Out,
        row: u8::from(matches!(node, NodeId::Shader(_))),
    }
}

fn ports_of(node: NodeId) -> Vec<Port> {
    match node {
        NodeId::Shader(_) => vec![INPUT, output_port(node)],
        NodeId::Uniform(_) => vec![output_port(node)],
        NodeId::Output => vec![INPUT],
    }
}

fn row_center(row: u8) -> f32 {
    HEADER_HEIGHT + BODY_PAD + f32::from(row) * (ROW_HEIGHT + ROW_GAP) + ROW_HEIGHT / 2.0
}

// must agree with `port_anchor`
fn dot_offset(port: Port, zoom: f32) -> Point<f32> {
    let left = match port.side {
        Side::In => -DOT / 2.0,
        Side::Out => NODE_WIDTH - DOT / 2.0,
    };
    point(left * zoom, (row_center(port.row) - DOT / 2.0) * zoom)
}

/// Where a wire meets a card: the centre of the dot `Workspace::port_dot`
/// paints.
pub(super) fn port_anchor(at: Position, port: Port, zoom: f32) -> Point<f32> {
    let x = match port.side {
        Side::In => at[0],
        Side::Out => at[0] + NODE_WIDTH,
    };
    point(x * zoom, (at[1] + row_center(port.row)) * zoom)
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

    pub(super) fn wire_uniform(
        &mut self,
        shader: ShaderId,
        uniform: Option<UniformId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy || self.project.attached(shader) == uniform {
            return;
        }
        self.project.attach(shader, uniform);
        self.rebuild_sliders(window, cx);
        // the params a connected shader reads have just changed, whether it is
        // this shader or the one the uniform was taken off
        if self.project.output().is_some() {
            self.start_preview(Start::Immediate, window, cx);
        }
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

    pub(super) fn add_uniform(&mut self, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if self.project.add_uniform().is_none() {
            self.file_error = Some("This graph has exhausted its uniform IDs.".into());
        }
        cx.notify();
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

    pub(super) fn remove_uniform(
        &mut self,
        uniform: UniformId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        let fed = self.project.uniform_target(uniform);
        self.project.remove_uniform(uniform);
        self.rebuild_sliders(window, cx);
        if fed.is_some() && self.project.output().is_some() {
            self.start_preview(Start::Immediate, window, cx);
        }
        cx.notify();
    }

    /// Clicking either end of a port — its dot or its label — wires it.
    fn wire_port(
        &mut self,
        node: NodeId,
        side: Side,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match (node, side) {
            (NodeId::Shader(shader), Side::In) => self.wire_uniform(shader, None, window, cx),
            (NodeId::Shader(shader), Side::Out) => self.wire_output(Some(shader), window, cx),
            // a uniform feeds the shader the editor is on
            (NodeId::Uniform(uniform), _) => {
                if let Some(shader) = self.selected() {
                    self.wire_uniform(shader, Some(uniform), window, cx);
                }
            }
            (NodeId::Output, _) => self.wire_output(None, window, cx),
        }
    }

    fn port_state(&self, node: NodeId, port: Port) -> Wired {
        let live = match (node, port.side) {
            (NodeId::Shader(shader), Side::In) => self.project.attached(shader).is_some(),
            (NodeId::Shader(shader), Side::Out) => self.project.output() == Some(shader),
            (NodeId::Uniform(uniform), _) => self.project.uniform_target(uniform).is_some(),
            (NodeId::Output, _) => self.project.output().is_some(),
        };
        if live { Wired::Live } else { Wired::Idle }
    }

    fn start_drag(&mut self, node: NodeId, mouse: Point<Pixels>, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        let origin = self.canvas_origin.get();
        let at = self.project.position(node);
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
        self.project.set_position(node, to);
        cx.notify();
    }

    pub(super) fn set_zoom(&mut self, zoom: f32, cx: &mut Context<'_, Self>) {
        self.zoom = zoom.clamp(ZOOM_RANGE[0], ZOOM_RANGE[1]);
        cx.notify();
    }

    /// The shader whose card is highlighted, and whose params the inspector
    /// edits.
    pub(super) fn selected(&self) -> Option<ShaderId> {
        self.editor.as_ref().map(|editor| editor.shader)
    }

    fn is_selected(&self, node: NodeId) -> bool {
        match node {
            NodeId::Shader(shader) => self.selected() == Some(shader),
            // a uniform reads as selected while it feeds the selected shader
            NodeId::Uniform(uniform) => {
                self.project.uniform_target(uniform).is_some()
                    && self.project.uniform_target(uniform) == self.selected()
            }
            NodeId::Output => false,
        }
    }

    fn node_card(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let at = self.project.position(node);
        let (tint, edge) = match node {
            NodeId::Shader(_) => (SHADER_TINT, SHADER_EDGE),
            NodeId::Uniform(_) => (UNIFORM_TINT, UNIFORM_EDGE),
            NodeId::Output => (OUTPUT_TINT, OUTPUT_EDGE),
        };
        let kind = match node {
            NodeId::Shader(_) => "Fragment Shader Node",
            NodeId::Uniform(_) => "Uniform Node",
            NodeId::Output => "Output Node",
        };
        let title = self.node_title(node);
        div()
            .absolute()
            .left(px(at[0] * zoom))
            .top(px(at[1] * zoom))
            .w(px(NODE_WIDTH * zoom))
            .text_size(px(SMALL_SIZE * zoom))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if self.is_selected(node) { edge } else { BORDER }))
            .bg(rgb(CARD))
            .shadow_md()
            // the dots sit in the card's own space, over the header and body
            .children(
                ports_of(node)
                    .into_iter()
                    .map(|port| self.port_dot(node, port, cx)),
            )
            .child(
                div()
                    .id(SharedString::from(format!("node-header-{node}")))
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
                            if let NodeId::Shader(shader) = node {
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
                                    .child(title),
                            )
                            .child(div().truncate().text_color(rgb(MUTED)).child(kind)),
                    )
                    .when(!matches!(node, NodeId::Output), |header| {
                        header.child(
                            div()
                                .id(SharedString::from(format!("remove-{node}")))
                                .cursor_pointer()
                                .child(icon("close", MUTED))
                                .on_click(cx.listener(move |view, _, window, cx| match node {
                                    NodeId::Shader(shader) => {
                                        view.remove_shader(shader, window, cx);
                                    }
                                    NodeId::Uniform(uniform) => {
                                        view.remove_uniform(uniform, window, cx);
                                    }
                                    NodeId::Output => {}
                                })),
                        )
                    }),
            )
            .child(self.node_body(node, cx))
    }

    fn port_dot(
        &self,
        node: NodeId,
        port: Port,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = self.port_state(node, port) == Wired::Live;
        let offset = dot_offset(port, self.zoom);
        div()
            .id(SharedString::from(format!("dot-{node}-{}", port.row)))
            .absolute()
            .left(px(offset.x))
            .top(px(offset.y))
            .size(px(DOT * self.zoom))
            .rounded_full()
            .border_1()
            .border_color(rgb(if live { ACCENT } else { BORDER }))
            .bg(rgb(if live { ACCENT } else { PANEL }))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, window, cx| {
                view.wire_port(node, port.side, window, cx);
            }))
    }

    fn port_row(
        &self,
        node: NodeId,
        port: Port,
        label: String,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = self.port_state(node, port) == Wired::Live;
        div()
            .id(SharedString::from(format!(
                "port-{node}-{}",
                u8::from(port.side == Side::Out)
            )))
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT * self.zoom))
            .truncate()
            .cursor_pointer()
            .when(port.side == Side::Out, gpui::Styled::justify_end)
            .text_color(rgb(if live { TEXT } else { MUTED }))
            .child(label)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.wire_port(node, port.side, window, cx);
            }))
    }

    fn node_body(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let body = div()
            .flex()
            .flex_col()
            .gap_1()
            .px(px(12.0 * zoom))
            .py(px(BODY_PAD * zoom));
        match node {
            NodeId::Shader(shader) => body
                .child(self.port_row(node, INPUT, self.params_label(shader), cx))
                .child(self.port_row(node, output_port(node), "color (Texture2D)".to_owned(), cx)),
            NodeId::Uniform(uniform) => body
                .child(self.port_row(node, output_port(node), "params (Uniform)".to_owned(), cx))
                .children(self.project.params(uniform).iter().map(|param| {
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(ROW_HEIGHT * zoom))
                        .text_color(rgb(MUTED))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(param.name.clone()),
                        )
                        .child(format!("{:.2}", param.value))
                })),
            NodeId::Output => body
                .child(self.port_row(node, INPUT, "image".to_owned(), cx))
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
                })),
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

    fn params_label(&self, shader: ShaderId) -> String {
        self.project.attached(shader).map_or_else(
            || "params (Uniform)".to_owned(),
            |uniform| format!("params ← {}", self.node_title(NodeId::Uniform(uniform))),
        )
    }

    // one button, as when a graph held one kind of node, now that it picks
    fn add_node(&self, cx: &mut Context<'_, Self>) -> Div {
        let open = self.add_menu;
        let choices: [(&'static str, bool); 2] =
            [("Fragment Shader", true), ("Uniform Node", false)];
        div()
            .relative()
            .child(
                button("add-node", "+ Add Node", self.control())
                    .when(open, |button| button.bg(rgb(BORDER)))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.add_menu = !view.add_menu;
                        cx.notify();
                    })),
            )
            .when(open, |wrapper| {
                wrapper
                    .on_mouse_down_out(cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                        view.add_menu = false;
                        cx.notify();
                    }))
                    .child(deferred(
                        div()
                            .absolute()
                            .top(px(28.0))
                            .right_0()
                            .w(px(170.0))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(BORDER))
                            .bg(rgb(PANEL))
                            .shadow_lg()
                            .p_1()
                            .children(choices.map(|(label, shader)| {
                                div()
                                    .id(label)
                                    .rounded_sm()
                                    .px_2()
                                    .py_1()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(rgb(BORDER)))
                                    .child(label)
                                    // mouse down, so dismissal cannot beat the
                                    // click, as in the toolbar menus
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |view, _, window, cx| {
                                            view.add_menu = false;
                                            if shader {
                                                view.add_shader(window, cx);
                                            } else {
                                                view.add_uniform(cx);
                                            }
                                        }),
                                    )
                            })),
                    ))
            })
    }

    pub(super) fn graph(&self, cx: &mut Context<'_, Self>) -> Div {
        let wires: Vec<(Point<f32>, Point<f32>)> = self
            .project
            .connections()
            .map(|(from, to)| {
                (
                    port_anchor(self.project.position(from), output_port(from), self.zoom),
                    port_anchor(self.project.position(to), INPUT, self.zoom),
                )
            })
            .collect();
        let origin = Rc::clone(&self.canvas_origin);
        let nodes: Vec<_> = self
            .project
            .shaders()
            .map(NodeId::Shader)
            .chain(self.project.uniforms().map(NodeId::Uniform))
            .collect();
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
                .children(nodes.into_iter().map(|node| self.node_card(node, cx)))
                .child(self.node_card(NodeId::Output, cx))
                .child(div().absolute().top_3().right_3().child(self.add_node(cx)))
                .child(self.zoom_controls(cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // the wire used to be aimed with its own constants, and drifted
    #[test]
    fn a_wire_anchors_on_the_centre_of_the_painted_dot() {
        let at: Position = [120.0, 64.0];
        for zoom in [0.5, 1.0, 1.7, 2.0] {
            for node in [NodeId::Shader(1), NodeId::Uniform(1), NodeId::Output] {
                for port in [INPUT, output_port(node)] {
                    let offset = dot_offset(port, zoom);
                    let centre = point(
                        at[0] * zoom + offset.x + DOT * zoom / 2.0,
                        at[1] * zoom + offset.y + DOT * zoom / 2.0,
                    );
                    let anchor = port_anchor(at, port, zoom);
                    assert!(
                        (anchor.x - centre.x).abs() < 0.001 && (anchor.y - centre.y).abs() < 0.001,
                        "anchor {anchor:?} missed the dot centre {centre:?} at zoom {zoom}"
                    );
                }
            }
        }
    }
}
