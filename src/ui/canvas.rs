//! the node graph: draggable cards, their ports and the zoom controls

use std::{ops::RangeInclusive, rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Div, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, Window, canvas, deferred, div, point, prelude::*, px, rgb,
};

use gpui::ClipboardItem;
use gpui_component::{input::Input, slider::Slider};

use crate::{
    gpu::{INPUT_PREFIX, inputs_declaration, params_declaration},
    graph::{NodeId, PARAMS_MAX, Position, ShaderId, TEXTURES_MAX, UniformId},
    state::Rename,
};

use super::{
    ACCENT, BORDER, CARD, CONTROL, ERROR, MONO_FONT, MUTED, OUTPUT_EDGE, OUTPUT_TINT, PANEL,
    SHADER_EDGE, SHADER_TINT, SMALL_SIZE, TEXT, TITLE_SIZE, UNIFORM_EDGE, UNIFORM_TINT, Workspace,
    button, icon, pane, viewport::Start,
};

pub(super) const NODE_WIDTH: f32 = 164.0;
// a fixed header keeps every port row at the same offset
const HEADER_HEIGHT: f32 = 44.0;
const BODY_PAD: f32 = 8.0;
const ROW_HEIGHT: f32 = 18.0;
// the body lays its rows out in a flex column with `gap_1` between them
const ROW_GAP: f32 = 4.0;
// a Uniform card carries a slider under each of its param rows
const SLIDER_HEIGHT: f32 = 16.0;
// the Output card shows the frame beside its port, so that row is taller
const THUMB: [f32; 2] = [58.0, 40.0];
const DOT: f32 = 9.0;
// room to drop a card past the furthest one already placed
const MARGIN: f32 = 180.0;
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

/// What a port connects, which is what a click on it acts on. A card's rows
/// move as its params come and go, so a port's meaning travels with it rather
/// than being read back off its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// The `Params` block a shader reads, and the port a Uniform sends it from.
    Params,
    /// A frame arriving on one of a shader's texture slots.
    Texture(u8),
    /// A rendered frame leaving a shader, or arriving at the Output.
    Image,
}

impl Port {
    /// An element id that no other port on the card shares: GPUI tracks a
    /// pending click by id, and a sibling's mouse-up would clear it.
    fn id(self, prefix: &str, node: NodeId) -> String {
        let side = match self.side {
            Side::In => "in",
            Side::Out => "out",
        };
        format!("{prefix}-{node}-{side}-{}", self.row)
    }

    fn at(side: Side, row: usize) -> Self {
        Self {
            side,
            row: u8::try_from(row).unwrap_or(0),
        }
    }
}

// a shader hands its image on from the first row, beside the first param it
// reads, so the two columns line up as the card is read across
const IMAGE_OUT: Port = Port {
    side: Side::Out,
    row: 0,
};
const IMAGE_IN: Port = Port {
    side: Side::In,
    row: 0,
};

/// The texture slots a shader's card shows, given the highest one already
/// carrying a frame: the ones in use, and the next free one to drop another
/// into, so a card grows a row at a time rather than always showing four.
fn offered_slots(taken: u8) -> RangeInclusive<u8> {
    1..=taken.saturating_add(1).min(TEXTURES_MAX)
}

/// A row count as a length, for cards that hold at most `PARAMS_MAX` of them.
fn rows(count: usize) -> f32 {
    f32::from(u8::try_from(count).unwrap_or(u8::MAX))
}

/// How tall a card is laid out, unscaled, so the canvas can be scrolled as far
/// as the cards on it reach. Must agree with `row_center`.
fn card_height(node: NodeId, count: usize) -> f32 {
    let body = match node {
        NodeId::Output => THUMB[1],
        NodeId::Uniform(_) => match count {
            // an empty card still carries the row its block leaves by
            0 => ROW_HEIGHT,
            count => rows(count) * (ROW_HEIGHT + SLIDER_HEIGHT + 2.0 * ROW_GAP) - ROW_GAP,
        },
        NodeId::Shader(_) => rows(count.max(1)) * (ROW_HEIGHT + ROW_GAP) - ROW_GAP,
    };
    HEADER_HEIGHT + 2.0 * BODY_PAD + body
}

fn row_center(node: NodeId, row: u8) -> f32 {
    let row = f32::from(row);
    HEADER_HEIGHT
        + BODY_PAD
        + match node {
            NodeId::Output => THUMB[1] / 2.0,
            NodeId::Uniform(_) => {
                row * (ROW_HEIGHT + SLIDER_HEIGHT + 2.0 * ROW_GAP) + ROW_HEIGHT / 2.0
            }
            NodeId::Shader(_) => row * (ROW_HEIGHT + ROW_GAP) + ROW_HEIGHT / 2.0,
        }
}

// must agree with `port_anchor`
fn dot_offset(node: NodeId, port: Port, zoom: f32) -> Point<f32> {
    let left = match port.side {
        Side::In => -DOT / 2.0,
        Side::Out => NODE_WIDTH - DOT / 2.0,
    };
    point(left * zoom, (row_center(node, port.row) - DOT / 2.0) * zoom)
}

/// Where a wire meets a card: the centre of the dot `Workspace::port_dot`
/// paints.
pub(super) fn port_anchor(node: NodeId, at: Position, port: Port, zoom: f32) -> Point<f32> {
    let x = match port.side {
        Side::In => at[0],
        Side::Out => at[0] + NODE_WIDTH,
    };
    point(x * zoom, (at[1] + row_center(node, port.row)) * zoom)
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
        self.rebuild_controls(window, cx);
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

    pub(super) fn add_uniform(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if self.project.add_uniform().is_none() {
            self.file_error = Some("This graph has exhausted its uniform IDs.".into());
        }
        self.rebuild_controls(window, cx);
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
        self.forget_selection(NodeId::Shader(shader));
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
        self.forget_selection(NodeId::Uniform(uniform));
        self.rebuild_controls(window, cx);
        if fed.is_some() && self.project.output().is_some() {
            self.start_preview(Start::Immediate, window, cx);
        }
        cx.notify();
    }

    /// Drop the field held for a node that has just gone, so the title typed
    /// into it cannot come back on whatever node next takes its id.
    fn forget_selection(&mut self, node: NodeId) {
        if self
            .selection
            .as_ref()
            .is_some_and(|held| held.node == node)
        {
            self.selection = None;
            self.renaming = None;
        }
        if self.armed.is_some_and(|(held, _)| held == node) {
            self.armed = None;
        }
    }

    /// Clicking either end of a port — its dot or its label — wires it.
    ///
    /// A shader can read several frames, so which port a wire arrives on has
    /// to be said rather than assumed: the first click arms a port, the second
    /// connects the two. Clicking a connected port with nothing armed takes
    /// that connection away instead, which is how a wire is removed.
    fn click_port(
        &mut self,
        node: NodeId,
        link: Link,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        self.file_error = None;
        match self.armed.take() {
            Some(armed) if armed == (node, link) => {}
            Some((held, from)) => {
                if !self.wire(held, from, node, link, window, cx) {
                    // nothing joins those two, so take the click as a new start
                    self.armed = Some((node, link));
                }
            }
            None => match self.connected(node, link) {
                Some(_) => self.unwire(node, link, window, cx),
                None => self.armed = Some((node, link)),
            },
        }
        cx.notify();
    }

    /// Connect two ports, whichever order they were clicked in. Returns
    /// whether the pair is one the graph can hold at all.
    fn wire(
        &mut self,
        one: NodeId,
        from: Link,
        other: NodeId,
        to: Link,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        // the frame leaves a shader, so that end is the source either way
        let ends = [(one, from, other, to), (other, to, one, from)];
        for (source, out, sink, into) in ends {
            match (source, out, sink, into) {
                (NodeId::Shader(shader), Link::Image, NodeId::Output, _) => {
                    self.wire_output(Some(shader), window, cx);
                    return true;
                }
                (
                    NodeId::Shader(shader),
                    Link::Image,
                    NodeId::Shader(sink),
                    Link::Texture(slot),
                ) => {
                    if self.project.set_input(sink, slot, Some(shader)) {
                        self.graph_changed(window, cx);
                    } else {
                        self.file_error =
                            Some("That would leave a shader reading its own frame back.".into());
                    }
                    return true;
                }
                (NodeId::Uniform(uniform), _, NodeId::Shader(shader), Link::Params) => {
                    self.wire_uniform(shader, Some(uniform), window, cx);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn unwire(
        &mut self,
        node: NodeId,
        link: Link,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match (node, link) {
            (NodeId::Shader(shader), Link::Params) => self.wire_uniform(shader, None, window, cx),
            (NodeId::Shader(shader), Link::Texture(slot)) => {
                if self.project.set_input(shader, slot, None) {
                    self.graph_changed(window, cx);
                }
            }
            (NodeId::Shader(_) | NodeId::Output, _) => self.wire_output(None, window, cx),
            (NodeId::Uniform(uniform), _) => {
                if let Some(shader) = self.project.uniform_target(uniform) {
                    self.wire_uniform(shader, None, window, cx);
                }
            }
        }
    }

    /// A rewired graph renders a different chain, so the preview starts over.
    fn graph_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.clear_preview(window, cx);
        self.queue_preview(window, cx);
        cx.notify();
    }

    /// The names a Uniform node's block carries, which is what both it and the
    /// shader it feeds label their ports with: the block arrives as one
    /// connection, and these are what it holds.
    fn block_names(&self, uniform: Option<UniformId>) -> Vec<String> {
        let names: Vec<String> = uniform
            .map(|uniform| {
                self.project
                    .params(uniform)
                    .iter()
                    .map(|param| param.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            vec!["params".to_owned()]
        } else {
            names
        }
    }

    /// The texture slots a shader's card offers: the ones carrying a frame,
    /// and the next free one to drop another into.
    fn open_slots(&self, shader: ShaderId) -> RangeInclusive<u8> {
        offered_slots(
            (1..=TEXTURES_MAX)
                .rfind(|slot| self.project.input(shader, *slot).is_some())
                .unwrap_or(0),
        )
    }

    /// Every port on a card: where it sits, what it connects, and the name
    /// beside it.
    fn ports(&self, node: NodeId) -> Vec<(Port, Link, String)> {
        match node {
            NodeId::Shader(shader) => {
                let params = self.block_names(self.project.attached(shader));
                let taken = params.len();
                params
                    .into_iter()
                    .enumerate()
                    .map(|(row, name)| (Port::at(Side::In, row), Link::Params, name))
                    .chain(self.open_slots(shader).enumerate().map(|(index, slot)| {
                        (
                            Port::at(Side::In, taken + index),
                            Link::Texture(slot),
                            format!("{INPUT_PREFIX}{slot}"),
                        )
                    }))
                    .chain([(IMAGE_OUT, Link::Image, "color (Texture2D)".to_owned())])
                    .collect()
            }
            NodeId::Uniform(uniform) => self
                .block_names(Some(uniform))
                .into_iter()
                .enumerate()
                .map(|(row, name)| (Port::at(Side::Out, row), Link::Params, name))
                .collect(),
            NodeId::Output => vec![(IMAGE_IN, Link::Image, "image".to_owned())],
        }
    }

    /// Where a card shows what a link connects, so a wire can be aimed at the
    /// row the author sees it arrive on.
    fn port_of(&self, node: NodeId, link: Link) -> Option<Port> {
        self.ports(node)
            .into_iter()
            .find(|(_, at, _)| *at == link)
            .map(|(port, _, _)| port)
    }

    /// What a port is already connected to, which is what a click on it can
    /// take away.
    fn connected(&self, node: NodeId, link: Link) -> Option<NodeId> {
        match (node, link) {
            (NodeId::Shader(shader), Link::Params) => {
                self.project.attached(shader).map(NodeId::Uniform)
            }
            (NodeId::Shader(shader), Link::Texture(slot)) => {
                self.project.input(shader, slot).map(NodeId::Shader)
            }
            (NodeId::Shader(shader), Link::Image) => self
                .project
                .output()
                .filter(|output| *output == shader)
                .map(|_| NodeId::Output),
            (NodeId::Uniform(uniform), _) => {
                self.project.uniform_target(uniform).map(NodeId::Shader)
            }
            (NodeId::Output, _) => self.project.output().map(NodeId::Shader),
        }
    }

    fn port_state(&self, node: NodeId, link: Link) -> Wired {
        if self.connected(node, link).is_some() {
            Wired::Live
        } else {
            Wired::Idle
        }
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

    /// The highlighted card's shader, if a shader is what is highlighted. The
    /// menu commands that act on a selection read it here, so they cannot act
    /// on a card the author has clicked away from.
    pub(super) fn selected(&self) -> Option<ShaderId> {
        match self.selection.as_ref()?.node {
            NodeId::Shader(shader) => Some(shader),
            NodeId::Uniform(_) | NodeId::Output => None,
        }
    }

    fn is_selected(&self, node: NodeId) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|selection| selection.node == node)
    }

    /// How many body rows a card lays out.
    fn body_rows(&self, node: NodeId) -> usize {
        match node {
            NodeId::Output => 1,
            NodeId::Uniform(uniform) => self.project.params(uniform).len(),
            NodeId::Shader(shader) => {
                let params = self
                    .project
                    .attached(shader)
                    .map_or(0, |uniform| self.project.params(uniform).len())
                    .max(1);
                params + self.open_slots(shader).count()
            }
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
                self.ports(node)
                    .into_iter()
                    .map(|(port, link, _)| self.port_dot(node, port, link, cx)),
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
                            } else {
                                view.select_node(node, window, cx);
                            }
                            view.start_drag(node, event.position, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.card_title(node, title, cx))
                            .child(div().truncate().text_color(rgb(MUTED)).child(kind)),
                    )
                    .child(self.card_actions(node, cx)),
            )
            .child(self.node_body(node, cx))
            .children(self.card_menu(node, cx))
    }

    /// A card's name, read as text until it is clicked and typed into.
    fn card_title(&self, node: NodeId, title: String, cx: &mut Context<'_, Self>) -> Div {
        let heading = div()
            .text_size(px(TITLE_SIZE * self.zoom))
            .font_weight(FontWeight::SEMIBOLD);
        let Some(field) = self
            .selection
            .as_ref()
            .filter(|_| self.renaming == Some(Rename::Title(node)))
            .map(|held| held.title.clone())
        else {
            return heading.child(
                div()
                    .id(SharedString::from(format!("rename-{node}")))
                    .truncate()
                    .cursor_pointer()
                    .child(title)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_rename(Rename::Title(node), window, cx);
                    })),
            );
        };
        heading
            // typing in the field must not drag the card out from under it
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .child(
                Input::new(&field)
                    .appearance(false)
                    .disabled(self.file_busy),
            )
    }

    /// What a card header offers beyond its name: a param, its own menu, and
    /// the way to be rid of the node.
    fn card_actions(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Div {
        let action = |glyph: &'static str, id: String, tint: u32| {
            div()
                .id(SharedString::from(id))
                .flex_none()
                .rounded_sm()
                .cursor_pointer()
                .child(icon(glyph, tint))
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .children(match node {
                NodeId::Uniform(uniform) => {
                    let full = self.file_busy || self.project.params(uniform).len() >= PARAMS_MAX;
                    Some(
                        action(
                            "plus",
                            format!("add-param-{uniform}"),
                            if full { BORDER } else { MUTED },
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.add_param(uniform, window, cx);
                            },
                        )),
                    )
                }
                NodeId::Shader(_) | NodeId::Output => None,
            })
            .children(match node {
                NodeId::Uniform(_) | NodeId::Shader(_) => Some(
                    action("ellipsis", format!("menu-{node}"), MUTED).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.card_menu = (view.card_menu != Some(node)).then_some(node);
                            cx.notify();
                        },
                    )),
                ),
                NodeId::Output => None,
            })
            .children(match node {
                NodeId::Output => None,
                _ => Some(
                    action("close", format!("remove-{node}"), MUTED).on_click(cx.listener(
                        move |view, _, window, cx| match node {
                            NodeId::Shader(shader) => view.remove_shader(shader, window, cx),
                            NodeId::Uniform(uniform) => view.remove_uniform(uniform, window, cx),
                            NodeId::Output => {}
                        },
                    )),
                ),
            })
    }

    /// What a card's menu offers: the declaration the shader needs in order to
    /// read what arrives on this card's connections, since it is pasted into
    /// WGSL rather than read off the card.
    fn card_copies(&self, node: NodeId) -> (&'static str, Option<String>) {
        match node {
            NodeId::Uniform(uniform) => (
                "Copy params block",
                params_declaration(self.project.params(uniform)),
            ),
            NodeId::Shader(shader) => {
                let slots: Vec<u8> = (1..=TEXTURES_MAX)
                    .filter(|slot| self.project.input(shader, *slot).is_some())
                    .collect();
                ("Copy frame bindings", inputs_declaration(&slots))
            }
            NodeId::Output => ("", None),
        }
    }

    fn card_menu(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Option<gpui::AnyElement> {
        if self.card_menu != Some(node) {
            return None;
        }
        let (label, declaration) = self.card_copies(node);
        Some(
            div()
                .on_mouse_down_out(cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                    view.card_menu = None;
                    cx.notify();
                }))
                .child(deferred(
                    div()
                        .absolute()
                        .top(px(HEADER_HEIGHT * self.zoom))
                        .right_0()
                        .w(px(170.0))
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .bg(rgb(PANEL))
                        .shadow_lg()
                        .p_1()
                        .text_size(px(SMALL_SIZE))
                        .child(match declaration {
                            Some(wgsl) => div()
                                .id("copy-declaration")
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
                                    cx.listener(move |view, _, _, cx| {
                                        view.card_menu = None;
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            wgsl.clone(),
                                        ));
                                        cx.notify();
                                    }),
                                )
                                .into_any_element(),
                            None => div()
                                .px_2()
                                .py_1()
                                .text_color(rgb(MUTED))
                                .child("Nothing to copy yet")
                                .into_any_element(),
                        }),
                ))
                .into_any_element(),
        )
    }

    fn port_dot(
        &self,
        node: NodeId,
        port: Port,
        link: Link,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = self.port_state(node, link) == Wired::Live;
        let armed = self.armed == Some((node, link));
        let offset = dot_offset(node, port, self.zoom);
        div()
            .id(SharedString::from(port.id("dot", node)))
            .absolute()
            .left(px(offset.x))
            .top(px(offset.y))
            .size(px(DOT * self.zoom))
            .rounded_full()
            .border_1()
            // an armed port is the one a second click wires to
            .border_color(rgb(if live || armed { ACCENT } else { BORDER }))
            .bg(rgb(if live {
                ACCENT
            } else if armed {
                TEXT
            } else {
                PANEL
            }))
            .cursor_pointer()
            // the canvas puts an armed port down on mouse down, so a port has
            // to keep that click to itself for the second one to connect
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.click_port(node, link, window, cx);
            }))
    }

    fn port_row(
        &self,
        node: NodeId,
        port: Port,
        link: Link,
        label: String,
        cx: &mut Context<'_, Self>,
    ) -> gpui::Stateful<Div> {
        let live = self.port_state(node, link) == Wired::Live;
        let armed = self.armed == Some((node, link));
        div()
            .id(SharedString::from(port.id("port", node)))
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT * self.zoom))
            .truncate()
            .cursor_pointer()
            .when(port.side == Side::Out, gpui::Styled::justify_end)
            .text_color(rgb(if live || armed { TEXT } else { MUTED }))
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &gpui::MouseDownEvent, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                view.click_port(node, link, window, cx);
            }))
    }

    fn node_body(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let body = div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * zoom))
            .px(px(10.0 * zoom))
            .py(px(BODY_PAD * zoom));
        let ports = self.ports(node);
        match node {
            // inputs down the left, the image leaving from the right of the
            // first row, as the mock-up lays them out
            NodeId::Shader(_) => body.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(ROW_GAP * zoom))
                            .flex_1()
                            .min_w_0()
                            .children(
                                ports
                                    .iter()
                                    .filter(|(port, _, _)| port.side == Side::In)
                                    .map(|(port, link, name)| {
                                        self.port_row(node, *port, *link, name.clone(), cx)
                                    }),
                            ),
                    )
                    .child(
                        div().flex().flex_col().gap(px(ROW_GAP * zoom)).children(
                            ports
                                .iter()
                                .filter(|(port, _, _)| port.side == Side::Out)
                                .map(|(port, link, name)| {
                                    self.port_row(node, *port, *link, name.clone(), cx)
                                }),
                        ),
                    ),
            ),
            // a card with no params still has the port the block leaves by,
            // so the label stays to say what the dot beside it is
            NodeId::Uniform(uniform) if self.project.params(uniform).is_empty() => body.children(
                ports
                    .into_iter()
                    .map(|(port, link, name)| self.port_row(node, port, link, name, cx)),
            ),
            NodeId::Uniform(uniform) => body.children(
                (0..self.project.params(uniform).len())
                    .map(|slot| self.param_block(uniform, slot, cx)),
            ),
            NodeId::Output => body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(THUMB[1] * zoom))
                    .child(div().flex_1().min_w_0().child(self.port_row(
                        node,
                        IMAGE_IN,
                        Link::Image,
                        "image".to_owned(),
                        cx,
                    )))
                    .child(
                        div()
                            .flex_none()
                            .w(px(THUMB[0] * zoom))
                            .h(px(THUMB[1] * zoom))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(PANEL))
                            .children(self.frame.as_ref().map(|frame| {
                                gpui::img(Arc::clone(frame))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Cover)
                            })),
                    ),
            ),
        }
    }

    /// One param on a Uniform card: its name, its value, the way to drop it,
    /// and the slider that drives what the next frame renders with.
    fn param_block(&self, uniform: UniformId, slot: usize, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let row = self
            .controls
            .get(&uniform)
            .and_then(|controls| controls.rows.get(slot));
        let param = self.project.params(uniform).get(slot);
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP * zoom))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(ROW_HEIGHT * zoom))
                    .font_family(MONO_FONT)
                    .child(self.param_name(uniform, slot, cx))
                    .child(div().flex_none().text_color(rgb(MUTED)).child(
                        param.map_or_else(String::new, |param| format!("{:.2}", param.value)),
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!("drop-param-{uniform}-{slot}")))
                            .flex_none()
                            .cursor_pointer()
                            .child(icon("close", MUTED))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.remove_param(uniform, slot, window, cx);
                            })),
                    ),
            )
            .children(row.map(|row| {
                div()
                    .h(px(SLIDER_HEIGHT * zoom))
                    .child(Slider::new(&row.value).disabled(self.file_busy))
            }))
    }

    /// A param's name, read as text until it is clicked and typed into. A name
    /// WGSL would refuse reads red and is not stored.
    fn param_name(&self, uniform: UniformId, slot: usize, cx: &mut Context<'_, Self>) -> Div {
        let open = self.renaming == Some(Rename::Param(uniform, slot));
        let field = self
            .controls
            .get(&uniform)
            .and_then(|controls| controls.rows.get(slot))
            .map(|row| row.name.clone());
        let Some(field) = field.filter(|_| open) else {
            let name = self
                .project
                .params(uniform)
                .get(slot)
                .map_or_else(String::new, |param| param.name.clone());
            return div().flex_1().min_w_0().child(
                div()
                    .id(SharedString::from(format!("rename-param-{uniform}-{slot}")))
                    .truncate()
                    .cursor_pointer()
                    .child(name)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.start_rename(Rename::Param(uniform, slot), window, cx);
                    })),
            );
        };
        div()
            .flex_1()
            .min_w_0()
            .when(self.name_refused(uniform, slot, cx), |cell| {
                cell.text_color(rgb(ERROR))
            })
            .child(
                Input::new(&field)
                    .appearance(false)
                    .disabled(self.file_busy),
            )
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
                                                view.add_uniform(window, cx);
                                            }
                                        }),
                                    )
                            })),
                    ))
            })
    }

    /// Both ends of every wire the graph shows, in canvas space.
    fn wires(&self) -> Vec<(Point<f32>, Point<f32>)> {
        let mut wires: Vec<(Point<f32>, Point<f32>)> = Vec::new();
        for (from, to, slot) in self.project.connections() {
            let out = self.project.position(from);
            let into = self.project.position(to);
            // a Params block shows a wire per param, so the names on one card
            // line up with the same names on the other
            let rows = match from {
                NodeId::Uniform(uniform) => self.project.params(uniform).len().max(1),
                _ => 1,
            };
            for row in 0..rows {
                let (leaves, arrives) = match from {
                    NodeId::Uniform(_) => (Port::at(Side::Out, row), Port::at(Side::In, row)),
                    // a frame arrives on the row its slot is shown on
                    _ => (
                        IMAGE_OUT,
                        self.port_of(to, Link::Texture(slot)).unwrap_or(IMAGE_IN),
                    ),
                };
                wires.push((
                    port_anchor(from, out, leaves, self.zoom),
                    port_anchor(to, into, arrives, self.zoom),
                ));
            }
        }
        wires
    }

    pub(super) fn graph(&self, cx: &mut Context<'_, Self>) -> Div {
        let wires = self.wires();
        let origin = Rc::clone(&self.canvas_origin);
        let nodes: Vec<_> = self
            .project
            .shaders()
            .map(NodeId::Shader)
            .chain(self.project.uniforms().map(NodeId::Uniform))
            .chain([NodeId::Output])
            .collect();
        let zoom = self.zoom;
        // a tall card is reached by scrolling to it, so the graph is laid out
        // as far as its furthest corner rather than clipped to the pane
        let reach = nodes.iter().fold(point(0.0_f32, 0.0_f32), |far, node| {
            let at = self.project.position(*node);
            point(
                far.x.max(at[0] + NODE_WIDTH),
                far.y.max(at[1] + card_height(*node, self.body_rows(*node))),
            )
        });

        pane("Graph Canvas", "git_graph", super::pane_menu()).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(
                    div()
                        .id("graph-scroll")
                        .size_full()
                        .overflow_scroll()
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
                        // a click on the graph itself, rather than on a port,
                        // is how an armed port is put back down
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                                if view.armed.take().is_some() {
                                    cx.notify();
                                }
                            }),
                        )
                        .child(
                            div()
                                .relative()
                                .w(px((reach.x + MARGIN) * zoom))
                                .h(px((reach.y + MARGIN) * zoom))
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            origin.set(bounds.origin);
                                            bounds
                                        },
                                        move |_, bounds: Bounds<Pixels>, window, _| {
                                            super::wires::paint_grid(bounds, zoom, window);
                                            for (from, to) in &wires {
                                                super::wires::paint_wire(
                                                    bounds.origin,
                                                    *from,
                                                    *to,
                                                    zoom,
                                                    window,
                                                );
                                            }
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .children(nodes.into_iter().map(|node| self.node_card(node, cx))),
                        ),
                )
                // the controls stay put while the graph scrolls under them
                .children(self.armed.map(|_| {
                    div()
                        .absolute()
                        .top_3()
                        .left_3()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(ACCENT))
                        .bg(rgb(PANEL))
                        .px_2()
                        .py_1()
                        .text_size(px(SMALL_SIZE))
                        .text_color(rgb(MUTED))
                        .child("Click a port to connect, or the graph to cancel")
                }))
                .child(div().absolute().top_3().right_3().child(self.add_node(cx)))
                .child(self.zoom_controls(cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // a card taller than the pane is reached by scrolling, so the graph has to
    // be laid out past its last row
    #[test]
    fn a_card_is_as_tall_as_the_rows_it_lays_out() {
        for node in [NodeId::Shader(1), NodeId::Uniform(1), NodeId::Output] {
            for count in [0, 1, 2, PARAMS_MAX] {
                let last = u8::try_from(count.max(1) - 1).unwrap();
                let bottom = row_center(node, last) + ROW_HEIGHT / 2.0 + BODY_PAD;
                let height = card_height(node, count);
                assert!(height >= bottom, "{node} with {count}: {height} < {bottom}");
            }
        }
    }

    #[test]
    fn a_card_offers_the_slots_in_use_and_the_next_one() {
        assert_eq!(offered_slots(0).collect::<Vec<_>>(), vec![1]);
        assert_eq!(offered_slots(1).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(
            offered_slots(TEXTURES_MAX).count(),
            usize::from(TEXTURES_MAX),
            "a full card offers no further slot"
        );
        for taken in 0..=TEXTURES_MAX {
            let offered: Vec<u8> = offered_slots(taken).collect();
            assert!(offered.contains(&taken.max(1)), "{taken}: {offered:?}");
            assert!(offered.iter().all(|slot| (1..=TEXTURES_MAX).contains(slot)));
        }
    }

    // the wire used to be aimed with its own constants, and drifted
    #[test]
    fn a_wire_anchors_on_the_centre_of_the_painted_dot() {
        let at: Position = [120.0, 64.0];
        for zoom in [0.5, 1.0, 1.7, 2.0] {
            for node in [NodeId::Shader(1), NodeId::Uniform(1), NodeId::Output] {
                for port in [IMAGE_IN, IMAGE_OUT, Port::at(Side::Out, 2)] {
                    let offset = dot_offset(node, port, zoom);
                    let centre = point(
                        at[0] * zoom + offset.x + DOT * zoom / 2.0,
                        at[1] * zoom + offset.y + DOT * zoom / 2.0,
                    );
                    let anchor = port_anchor(node, at, port, zoom);
                    assert!(
                        (anchor.x - centre.x).abs() < 0.001 && (anchor.y - centre.y).abs() < 0.001,
                        "anchor {anchor:?} missed the dot centre {centre:?} at zoom {zoom}"
                    );
                }
            }
        }
    }
}
