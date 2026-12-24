//! shares styles and controls across the workspace panes

mod canvas;
mod editor;
mod edits;
mod files;
mod inspector;
mod presets;
mod properties;
mod status;
mod textures;
mod toolbar;
mod viewport;
mod wires;
mod workspace;

use gpui::{
    Div, ElementId, Entity, FontWeight, IntoElement, Subscription, Window, div, prelude::*, px,
    rgb, svg,
};
use gpui_component::input::{InputEvent, InputState};

use crate::{
    graph::NodeId,
    state::{Rename, Workspace},
};

pub(crate) use canvas::Link;
pub(crate) use edits::{BINDING_CONTEXT, Edit, History, KEY_CONTEXT, Redo, Undo};
pub(crate) use toolbar::Menu;

// surfaces, deepest first
const CHROME: u32 = 0x0d_1117;
const SURFACE: u32 = 0x11_151c;
const PANEL: u32 = 0x16_1b22;
const CARD: u32 = 0x1c_212b;
const CONTROL: u32 = 0x25_2c38;

const BORDER: u32 = 0x2d_3545;
pub(super) const GRID: u32 = 0x2a_3140;

const TEXT: u32 = 0xe2_e8f0;
const MUTED: u32 = 0x64_748b;
const ACCENT: u32 = 0x38_bdf8;
const OK: u32 = 0x22_c55e;
// the palette names no failure colour; this is its family's red
const ERROR: u32 = 0xf8_7171;

// each node kind gets its own header tint and edge
const SHADER_TINT: u32 = 0x24_3a43;
const SHADER_EDGE: u32 = 0x2d_d4bf;
const OUTPUT_TINT: u32 = 0x31_2a4e;
const OUTPUT_EDGE: u32 = 0x8b_5cf6;
const UNIFORM_TINT: u32 = 0x33_305c;
const UNIFORM_EDGE: u32 = 0x8b_8cf0;
const COMPUTE_TINT: u32 = 0x3a_3326;
const COMPUTE_EDGE: u32 = 0xf5_9e0b;
const TEXTURE_TINT: u32 = 0x24_3340;
const TEXTURE_EDGE: u32 = 0x60_a5fa;

const UI_FONT: &str = "Inter";
const MONO_FONT: &str = "JetBrains Mono";

const TITLE_SIZE: f32 = 13.0;
const LABEL_SIZE: f32 = 12.0;
const CODE_SIZE: f32 = 13.0;
const SMALL_SIZE: f32 = 11.0;
const CODE_LINE_HEIGHT: f32 = 1.45;

/// Whether a control responds, so callers pass intent rather than a bare flag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Active,
    Disabled,
}

impl Control {
    fn is_disabled(self) -> bool {
        self == Self::Disabled
    }
}

impl Workspace {
    fn node_title(&self, node: NodeId) -> String {
        self.project
            .title(node)
            .map_or_else(|| derived_name(node), ToOwned::to_owned)
    }

    fn control(&self) -> Control {
        if self.file_busy {
            Control::Disabled
        } else {
            Control::Active
        }
    }

    fn runnable(&self) -> Control {
        if self.file_busy || self.project.output_node().is_none() {
            Control::Disabled
        } else {
            Control::Active
        }
    }
}

/// A one-line field for a card's title, left empty until the author types one
/// so the derived name can keep following the node's id.
fn title_input(
    node: NodeId,
    stored: Option<&str>,
    window: &mut Window,
    cx: &mut gpui::Context<'_, Workspace>,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(derived_name(node))
            .default_value(stored.unwrap_or_default().to_owned())
    });
    let subscription = cx.subscribe_in(&input, window, move |workspace, input, event, _, cx| {
        // a file dialog is holding a copy of the project to replace this one
        if workspace.file_busy {
            return;
        }
        match event {
            InputEvent::Change => {
                let typed = input.read(cx).value().to_string();
                if workspace.project.set_title(node, &typed) {
                    workspace.record(Edit::Title(node));
                    cx.notify();
                }
            }
            // only this field closes its own rename: a blur can arrive after
            // the next field has opened
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                if workspace.renaming == Some(Rename::Title(node)) {
                    workspace.renaming = None;
                    cx.notify();
                }
            }
            InputEvent::Focus => {}
        }
    });
    (input, subscription)
}

/// What a card is called when the author has not renamed it.
fn derived_name(node: NodeId) -> String {
    match node {
        NodeId::Shader(id) => format!("Fragment Shader {id}"),
        NodeId::Uniform(id) => format!("Uniform {id}"),
        NodeId::Compute(id) => format!("Compute Pass {id}"),
        NodeId::Texture(id) => format!("Image {id}"),
        NodeId::Output => "Viewport Output".to_owned(),
    }
}

fn icon(name: &'static str, color: u32) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(14.0))
        .flex_none()
        .text_color(rgb(color))
}

fn pane(title: &'static str, glyph: &'static str, trailing: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .bg(rgb(SURFACE))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .bg(rgb(PANEL))
                .border_b_1()
                .border_color(rgb(BORDER))
                .text_size(px(TITLE_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon(glyph, MUTED))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(trailing),
        )
}

fn pane_menu() -> impl IntoElement {
    icon("ellipsis", BORDER)
}

fn empty(message: &'static str) -> Div {
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p_4()
        .text_size(px(LABEL_SIZE))
        .text_color(rgb(MUTED))
        .child(message)
}

fn button(
    id: impl Into<ElementId>,
    label: impl Into<gpui::SharedString>,
    control: Control,
) -> gpui::Stateful<Div> {
    let disabled = control.is_disabled();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .rounded_md()
        .px_2()
        .py_1()
        .text_size(px(LABEL_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .bg(rgb(CONTROL))
        .text_color(rgb(if disabled { MUTED } else { TEXT }))
        .when(!disabled, |button| {
            button.cursor_pointer().hover(|style| style.bg(rgb(BORDER)))
        })
        .child(label.into())
}

fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<gpui::SharedString>,
    control: Control,
) -> gpui::Stateful<Div> {
    let disabled = control.is_disabled();
    let tint = if disabled { MUTED } else { TEXT };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .rounded_md()
        .px_2()
        .py_1()
        .text_size(px(LABEL_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(tint))
        .when(!disabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(CONTROL)))
        })
        .child(icon(glyph, tint))
        .child(label.into())
}
