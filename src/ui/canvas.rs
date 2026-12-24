//! the node graph: draggable cards, their ports and the zoom controls

use std::{ops::RangeInclusive, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    Bounds, Context, Div, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, Window, canvas, deferred, div, point, prelude::*, px, rgb,
};

use gpui::ClipboardItem;
use gpui_component::{input::Input, slider::Slider};

use crate::{
    gpu::{Access, INPUT_PREFIX, buffer_declaration, inputs_declaration, params_declaration},
    graph::{
        BUFFER_SLOT, ComputeId, ELEMENTS_MAX, Frame, NodeId, PARAMS_MAX, Position, ShaderId,
        TEXTURES_MAX, TextureId, UniformId,
    },
    state::{Loaded, Rename},
};

use super::{
    ACCENT, BORDER, CARD, COMPUTE_EDGE, COMPUTE_TINT, CONTROL, ERROR, Edit, MONO_FONT, MUTED,
    OUTPUT_EDGE, OUTPUT_TINT, PANEL, SHADER_EDGE, SHADER_TINT, SMALL_SIZE, TEXT, TEXTURE_EDGE,
    TEXTURE_TINT, TITLE_SIZE, UNIFORM_EDGE, UNIFORM_TINT, Workspace, button, icon, pane,
    viewport::Start,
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
    /// A storage buffer leaving a compute pass, or arriving on a shader.
    Buffer,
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
// a compute pass hands its buffer on from the row a shader hands its frame on
const BUFFER_OUT: Port = IMAGE_OUT;

/// What both ends of a buffer connection are labelled with.
const BUFFER_NAME: &str = "values";

/// What the Add Node menu can put on the canvas.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shader,
    Compute,
    Uniform,
    Texture,
}

/// The link a connection arriving on a slot is shown as.
fn arriving(slot: u8) -> Link {
    if slot == BUFFER_SLOT {
        Link::Buffer
    } else {
        Link::Texture(slot)
    }
}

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
        // a compute card lists its rows the same way a shader's does, and an
        // image card is one such row
        NodeId::Shader(_) | NodeId::Compute(_) | NodeId::Texture(_) => {
            rows(count.max(1)) * (ROW_HEIGHT + ROW_GAP) - ROW_GAP
        }
    };
    HEADER_HEIGHT + 2.0 * BODY_PAD + body
}

/// What a pass's GPU time reads as on its card, short enough to sit beside the
/// card's kind without pushing it out.
fn millis(span: Duration) -> String {
    let ms = span.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.2} ms")
    } else {
        format!("{ms:.1} ms")
    }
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
            NodeId::Shader(_) | NodeId::Compute(_) | NodeId::Texture(_) => {
                row * (ROW_HEIGHT + ROW_GAP) + ROW_HEIGHT / 2.0
            }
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
        pass: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy || self.project.output_node() == pass {
            return;
        }
        self.project.connect_node(pass);
        self.record(Edit::Structure);
        self.clear_preview(window, cx);
        self.queue_preview(window, cx);
        cx.notify();
    }

    pub(super) fn wire_uniform(
        &mut self,
        pass: NodeId,
        uniform: Option<UniformId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy || self.project.attached(pass) == uniform {
            return;
        }
        self.project.attach(pass, uniform);
        self.record(Edit::Structure);
        self.rebuild_controls(window, cx);
        // the params a connected pass reads have just changed, whether it is
        // this pass or the one the uniform was taken off
        if self.project.output_node().is_some() {
            self.start_preview(Start::Immediate, window, cx);
        }
        cx.notify();
    }

    pub(super) fn add_shader(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if let Some(shader) = self.project.add_shader() {
            self.record(Edit::Structure);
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
        } else {
            self.record(Edit::Structure);
        }
        self.rebuild_controls(window, cx);
        cx.notify();
    }

    pub(super) fn add_compute(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if let Some(compute) = self.project.add_compute() {
            self.record(Edit::Structure);
            self.select_node(NodeId::Compute(compute), window, cx);
        } else {
            self.file_error = Some("This graph has exhausted its compute IDs.".into());
            cx.notify();
        }
    }

    pub(super) fn add_texture(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        if let Some(texture) = self.project.add_texture() {
            self.record(Edit::Structure);
            self.select_node(NodeId::Texture(texture), window, cx);
        } else {
            self.file_error = Some("This graph has exhausted its image IDs.".into());
            cx.notify();
        }
    }

    pub(super) fn remove_texture(
        &mut self,
        texture: TextureId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        self.project.remove_texture(texture);
        self.record(Edit::Structure);
        self.forget_selection(NodeId::Texture(texture));
        self.images.remove(&texture);
        self.read_images(window, cx);
        self.graph_changed(window, cx);
    }

    pub(super) fn remove_compute(
        &mut self,
        compute: ComputeId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        // the trailing graph_changed clears the preview the pass was feeding,
        // so disconnecting here records nothing of its own
        if self.project.output_node() == Some(NodeId::Compute(compute)) {
            self.project.connect_node(None);
        }
        self.project.remove_compute(compute);
        self.forget_selection(NodeId::Compute(compute));
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.pass == NodeId::Compute(compute))
        {
            let next = self.next_pass();
            self.select_pass(next, window, cx);
        }
        self.graph_changed(window, cx);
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
        if self.project.output_node() == Some(NodeId::Shader(shader)) {
            self.project.connect_node(None);
        }
        self.project.remove_shader(shader);
        self.forget_selection(NodeId::Shader(shader));
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.pass == NodeId::Shader(shader))
        {
            let next = self.next_pass();
            self.select_pass(next, window, cx);
        }
        // a shader feeding another's slot is not the Output's own, so nothing
        // above has republished the chain the running render still holds
        self.graph_changed(window, cx);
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
        self.record(Edit::Structure);
        self.forget_selection(NodeId::Uniform(uniform));
        self.rebuild_controls(window, cx);
        if fed.is_some() && self.project.output_node().is_some() {
            self.start_preview(Start::Immediate, window, cx);
        }
        cx.notify();
    }

    /// What the editor falls back to once the pass it had open is gone: what
    /// the Output reads, or failing that whatever pass is left.
    pub(super) fn next_pass(&self) -> Option<NodeId> {
        self.project.output_node().or_else(|| {
            self.project
                .shaders()
                .map(NodeId::Shader)
                .next()
                .or_else(|| self.project.computes().map(NodeId::Compute).next())
        })
    }

    /// Drop every interaction that names a node, for a graph being replaced
    /// wholesale: a port armed in the old graph, or a menu open over one of
    /// its cards, would otherwise land on whatever node the new graph gives
    /// that id to.
    pub(super) fn forget_nodes(&mut self) {
        self.selection = None;
        self.renaming = None;
        self.armed = None;
        self.card_menu = None;
        self.dragged = None;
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
                (NodeId::Shader(_), Link::Image, NodeId::Output, _)
                | (NodeId::Compute(_), Link::Buffer, NodeId::Output, _) => {
                    self.wire_output(Some(source), window, cx);
                    return true;
                }
                (NodeId::Compute(compute), Link::Buffer, NodeId::Shader(shader), Link::Buffer) => {
                    if self.project.set_buffer(shader, Some(compute)) {
                        self.graph_changed(window, cx);
                    }
                    return true;
                }
                (
                    NodeId::Shader(shader),
                    Link::Image,
                    NodeId::Shader(sink),
                    Link::Texture(slot),
                ) => {
                    if self
                        .project
                        .set_input(sink, slot, Some(Frame::Pass(shader)))
                    {
                        self.graph_changed(window, cx);
                    } else {
                        self.file_error =
                            Some("That would leave a shader reading its own frame back.".into());
                    }
                    return true;
                }
                (
                    NodeId::Texture(texture),
                    Link::Image,
                    NodeId::Shader(sink),
                    Link::Texture(slot),
                ) => {
                    if self
                        .project
                        .set_input(sink, slot, Some(Frame::Image(texture)))
                    {
                        self.graph_changed(window, cx);
                    }
                    return true;
                }
                (
                    NodeId::Uniform(uniform),
                    _,
                    NodeId::Shader(_) | NodeId::Compute(_),
                    Link::Params,
                ) => {
                    self.wire_uniform(sink, Some(uniform), window, cx);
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
            (NodeId::Shader(_) | NodeId::Compute(_), Link::Params) => {
                self.wire_uniform(node, None, window, cx);
            }
            (NodeId::Shader(shader), Link::Texture(slot)) => {
                if self.project.set_input(shader, slot, None) {
                    self.graph_changed(window, cx);
                }
            }
            (NodeId::Shader(shader), Link::Buffer) => {
                if self.project.set_buffer(shader, None) {
                    self.graph_changed(window, cx);
                }
            }
            (NodeId::Shader(_) | NodeId::Compute(_) | NodeId::Output, _) => {
                self.wire_output(None, window, cx);
            }
            (NodeId::Uniform(uniform), _) => {
                if let Some(pass) = self.project.uniform_target(uniform) {
                    self.wire_uniform(pass, None, window, cx);
                }
            }
            (NodeId::Texture(texture), _) => {
                if let Some((shader, slot)) = self.image_target(texture)
                    && self.project.set_input(shader, slot, None)
                {
                    self.graph_changed(window, cx);
                }
            }
        }
    }

    /// The slot an Image node feeds, if it feeds one. An image arrives on one
    /// slot at a time, as a pass's frame does.
    fn image_target(&self, texture: TextureId) -> Option<(ShaderId, u8)> {
        self.project.shaders().find_map(|shader| {
            (1..=TEXTURES_MAX)
                .find(|slot| self.project.input(shader, *slot) == Some(Frame::Image(texture)))
                .map(|slot| (shader, slot))
        })
    }

    /// A rewired graph renders a different chain, so the preview starts over.
    ///
    /// Unless the chain it would run is the one already published: deleting a
    /// card no chain reaches changes the graph without changing the render, and
    /// the frame on screen is still that render's own, see ADR 0003.
    fn graph_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.record(Edit::Structure);
        self.republish(window, cx);
    }

    /// The republishing half of `graph_changed`, for a graph that arrived
    /// rather than was edited and so has nothing to record.
    pub(super) fn republish(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let published = self.preview_passes.borrow().clone();
        if !self
            .publish_passes()
            .is_ok_and(|passes| passes == published)
        {
            self.clear_preview(window, cx);
        }
        self.queue_preview(window, cx);
        cx.notify();
    }

    /// A pass's own setting changed rather than the shape of the graph: the
    /// chain still runs the same cards, so the frame on screen stays until the
    /// next one replaces it, as a slider's does. An edit the GPU then refuses
    /// leaves that frame up with the error beneath it, see ADR 0003.
    pub(super) fn pass_changed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        drop(self.publish_passes());
        // a render already in flight picks the new plan up itself
        if !self.rendering {
            self.start_preview(Start::Immediate, window, cx);
        }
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

    /// Whether a shader's card shows the port a buffer arrives on: only once
    /// the graph holds a compute pass that could fill one.
    fn offers_buffer(&self, shader: ShaderId) -> bool {
        self.project.buffer(shader).is_some() || self.project.computes().next().is_some()
    }

    /// Every port on a card: where it sits, what it connects, and the name
    /// beside it.
    fn ports(&self, node: NodeId) -> Vec<(Port, Link, String)> {
        match node {
            NodeId::Shader(shader) => {
                let params = self.block_names(self.project.attached(NodeId::Shader(shader)));
                let taken = params.len();
                let slots: Vec<u8> = self.open_slots(shader).collect();
                let after = taken + slots.len();
                params
                    .into_iter()
                    .enumerate()
                    .map(|(row, name)| (Port::at(Side::In, row), Link::Params, name))
                    .chain(slots.into_iter().enumerate().map(move |(index, slot)| {
                        (
                            Port::at(Side::In, taken + index),
                            Link::Texture(slot),
                            format!("{INPUT_PREFIX}{slot}"),
                        )
                    }))
                    .chain(self.offers_buffer(shader).then(|| {
                        (
                            Port::at(Side::In, after),
                            Link::Buffer,
                            BUFFER_NAME.to_owned(),
                        )
                    }))
                    .chain([(IMAGE_OUT, Link::Image, "color (Texture2D)".to_owned())])
                    .collect()
            }
            NodeId::Compute(compute) => self
                .block_names(self.project.attached(NodeId::Compute(compute)))
                .into_iter()
                .enumerate()
                .map(|(row, name)| (Port::at(Side::In, row), Link::Params, name))
                .chain([(BUFFER_OUT, Link::Buffer, format!("{BUFFER_NAME} (Buffer)"))])
                .collect(),
            NodeId::Uniform(uniform) => self
                .block_names(Some(uniform))
                .into_iter()
                .enumerate()
                .map(|(row, name)| (Port::at(Side::Out, row), Link::Params, name))
                .collect(),
            NodeId::Texture(_) => vec![(IMAGE_OUT, Link::Image, "image (Texture2D)".to_owned())],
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
            (NodeId::Shader(_) | NodeId::Compute(_), Link::Params) => {
                self.project.attached(node).map(NodeId::Uniform)
            }
            (NodeId::Shader(shader), Link::Texture(slot)) => {
                self.project.input(shader, slot).map(|input| match input {
                    Frame::Pass(from) => NodeId::Shader(from),
                    Frame::Image(from) => NodeId::Texture(from),
                })
            }
            (NodeId::Shader(shader), Link::Buffer) => {
                self.project.buffer(shader).map(NodeId::Compute)
            }
            (NodeId::Shader(_) | NodeId::Compute(_), _) => self
                .project
                .output_node()
                .filter(|output| *output == node)
                .map(|_| NodeId::Output),
            (NodeId::Uniform(uniform), _) => self.project.uniform_target(uniform),
            (NodeId::Texture(texture), _) => self
                .image_target(texture)
                .map(|(shader, _)| NodeId::Shader(shader)),
            (NodeId::Output, _) => self.project.output_node(),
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
        self.record(Edit::Position(node));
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
            NodeId::Uniform(_) | NodeId::Compute(_) | NodeId::Texture(_) | NodeId::Output => None,
        }
    }

    /// The highlighted card's pass, whether it renders or computes, since
    /// either may be what the Output reads.
    pub(super) fn selected_pass(&self) -> Option<NodeId> {
        match self.selection.as_ref()?.node {
            pass @ (NodeId::Shader(_) | NodeId::Compute(_)) => Some(pass),
            NodeId::Uniform(_) | NodeId::Texture(_) | NodeId::Output => None,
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
                    .attached(NodeId::Shader(shader))
                    .map_or(0, |uniform| self.project.params(uniform).len())
                    .max(1);
                params + self.open_slots(shader).count() + usize::from(self.offers_buffer(shader))
            }
            // the file it reads, and what reading it came to
            NodeId::Texture(_) => 2,
            // the ports, plus the row the element count sits on
            NodeId::Compute(compute) => {
                self.project
                    .attached(NodeId::Compute(compute))
                    .map_or(0, |uniform| self.project.params(uniform).len())
                    .max(1)
                    + 1
            }
        }
    }

    fn node_card(&self, node: NodeId, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let at = self.project.position(node);
        let (tint, edge) = match node {
            NodeId::Shader(_) => (SHADER_TINT, SHADER_EDGE),
            NodeId::Compute(_) => (COMPUTE_TINT, COMPUTE_EDGE),
            NodeId::Uniform(_) => (UNIFORM_TINT, UNIFORM_EDGE),
            NodeId::Texture(_) => (TEXTURE_TINT, TEXTURE_EDGE),
            NodeId::Output => (OUTPUT_TINT, OUTPUT_EDGE),
        };
        let kind = match node {
            NodeId::Shader(_) => "Fragment Shader Node",
            NodeId::Compute(_) => "Compute Pass Node",
            NodeId::Uniform(_) => "Uniform Node",
            NodeId::Texture(_) => "Image Node",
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
                            match node {
                                NodeId::Shader(_) | NodeId::Compute(_) => {
                                    view.select_pass(Some(node), window, cx);
                                }
                                NodeId::Uniform(_) | NodeId::Texture(_) | NodeId::Output => {
                                    view.select_node(node, window, cx);
                                }
                            }
                            view.start_drag(node, event.position, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.card_title(node, title, cx))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_color(rgb(MUTED))
                                    .child(div().flex_1().min_w_0().truncate().child(kind))
                                    .children(
                                        self.timings
                                            .get(&node)
                                            .map(|span| div().flex_none().child(millis(*span))),
                                    ),
                            ),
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
                NodeId::Texture(texture) => Some(
                    action(
                        "file_code",
                        format!("choose-image-{texture}"),
                        if self.file_busy { BORDER } else { MUTED },
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.choose_image(texture, window, cx);
                    })),
                ),
                NodeId::Shader(_) | NodeId::Compute(_) | NodeId::Output => None,
            })
            .children(match node {
                NodeId::Uniform(_) | NodeId::Shader(_) | NodeId::Compute(_) => Some(
                    action("ellipsis", format!("menu-{node}"), MUTED).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.card_menu = (view.card_menu != Some(node)).then_some(node);
                            cx.notify();
                        },
                    )),
                ),
                NodeId::Texture(_) | NodeId::Output => None,
            })
            .children(match node {
                NodeId::Output => None,
                _ => Some(
                    action("close", format!("remove-{node}"), MUTED).on_click(cx.listener(
                        move |view, _, window, cx| match node {
                            NodeId::Shader(shader) => view.remove_shader(shader, window, cx),
                            NodeId::Uniform(uniform) => view.remove_uniform(uniform, window, cx),
                            NodeId::Compute(compute) => view.remove_compute(compute, window, cx),
                            NodeId::Texture(texture) => view.remove_texture(texture, window, cx),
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
                let frames = inputs_declaration(&slots);
                let buffer = self
                    .project
                    .buffer(shader)
                    .map(|_| buffer_declaration(Access::Reads));
                let declaration = (frames.is_some() || buffer.is_some()).then(|| {
                    let mut text = frames.unwrap_or_default();
                    text.push_str(&buffer.unwrap_or_default());
                    text
                });
                ("Copy bindings", declaration)
            }
            NodeId::Compute(_) => (
                "Copy buffer binding",
                Some(buffer_declaration(Access::Fills)),
            ),
            NodeId::Texture(_) | NodeId::Output => ("", None),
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

    /// How many values a compute pass fills. Buffer sizes are powers of two
    /// in practice, so the card steps rather than asks for a number.
    fn element_row(&self, compute: ComputeId, cx: &mut Context<'_, Self>) -> Div {
        let zoom = self.zoom;
        let elements = self.project.elements(compute);
        let step = |glyph: &'static str, to: u32, within: bool| {
            // a file dialog is holding a copy of the project to replace this
            // one, so a step taken now would be read back over
            let on = within && !self.file_busy;
            div()
                .id(SharedString::from(format!("{glyph}-elements-{compute}")))
                .flex_none()
                .rounded_sm()
                .cursor_pointer()
                .child(icon(glyph, if on { MUTED } else { BORDER }))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.file_busy {
                        return;
                    }
                    if view.project.set_elements(compute, to) {
                        view.record(Edit::Elements(compute));
                        view.pass_changed(window, cx);
                    }
                }))
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(ROW_HEIGHT * zoom))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child("elements"),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(TEXT))
                    .child(elements.to_string()),
            )
            .child(step("minus", elements / 2, elements > 1))
            .child(step(
                "plus",
                elements.saturating_mul(2),
                elements < ELEMENTS_MAX,
            ))
    }

    /// What an Image card says about its file: the size it came back as, or
    /// why it did not. The whole message goes to the banner the pane carries,
    /// since a card is too narrow to hold one.
    fn image_row(&self, text: String, tint: u32) -> Div {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(ROW_HEIGHT * self.zoom))
            .child(div().truncate().text_color(rgb(tint)).child(text))
    }

    /// The file an Image node reads, by name alone: a card is too narrow for
    /// the path, and the name is what the author recognises.
    fn image_name(&self, texture: TextureId) -> String {
        let Some(path) = self.project.texture_path(texture) else {
            return "no image".to_owned();
        };
        std::path::Path::new(path).file_name().map_or_else(
            || path.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// What reading that file came to, shown under its name.
    fn image_status(&self, texture: TextureId) -> (String, u32) {
        match self.image_state(texture) {
            Some(Loaded::Ready((width, height))) => (format!("{width}×{height}"), MUTED),
            Some(Loaded::Reading) => ("reading…".to_owned(), MUTED),
            Some(Loaded::Failed) => ("unreadable".to_owned(), ERROR),
            None => ("choose a file".to_owned(), BORDER),
        }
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
            NodeId::Shader(_) | NodeId::Compute(_) => body
                .children(match node {
                    NodeId::Compute(compute) => Some(self.element_row(compute, cx)),
                    _ => None,
                })
                .child(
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
            NodeId::Texture(texture) => {
                let (status, tint) = self.image_status(texture);
                body.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(self.image_row(self.image_name(texture), TEXT))
                        .child(self.port_row(node, IMAGE_OUT, Link::Image, "image".to_owned(), cx)),
                )
                .child(self.image_row(status, tint))
            }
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
        let choices: [(&'static str, Kind); 4] = [
            ("Fragment Shader", Kind::Shader),
            ("Compute Pass", Kind::Compute),
            ("Uniform Node", Kind::Uniform),
            ("Image", Kind::Texture),
        ];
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
                            .children(choices.map(|(label, kind)| {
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
                                            match kind {
                                                Kind::Shader => view.add_shader(window, cx),
                                                Kind::Compute => view.add_compute(window, cx),
                                                Kind::Uniform => view.add_uniform(window, cx),
                                                Kind::Texture => view.add_texture(window, cx),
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
                    // a frame or a buffer arrives on the row its slot is
                    // shown on
                    _ => (
                        IMAGE_OUT,
                        self.port_of(to, arriving(slot)).unwrap_or(IMAGE_IN),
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
            .chain(self.project.computes().map(NodeId::Compute))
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
                            cx.listener(|view, _: &gpui::MouseDownEvent, window, cx| {
                                window.focus(&view.focus);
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

    // the figure shares the card's kind line, so it has to stay short at both
    // ends of what a pass can cost
    #[test]
    fn a_pass_reports_its_time_in_milliseconds() {
        assert_eq!(millis(Duration::from_micros(214)), "0.21 ms");
        assert_eq!(millis(Duration::ZERO), "0.00 ms");
        assert_eq!(millis(Duration::from_millis(1250)), "1250.0 ms");
        assert!(millis(Duration::from_micros(9999)).len() <= 8);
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
