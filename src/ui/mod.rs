//! shares styles and controls across the workspace panes

mod canvas;
mod editor;
mod files;
mod inspector;
mod presets;
mod properties;
mod status;
mod toolbar;
mod viewport;
mod wires;
mod workspace;

use gpui::{Div, ElementId, IntoElement, div, prelude::*, px, rgb, svg};

use crate::{graph::ShaderId, state::Workspace};

pub(crate) use canvas::Node;
pub(crate) use toolbar::Menu;

const BACKGROUND: u32 = 0x0d_1117;
const PANEL: u32 = 0x16_1b22;
const BORDER: u32 = 0x30_363d;
const TEXT: u32 = 0xe6_edf3;
const MUTED: u32 = 0x9b_a6b2;
const ACCENT: u32 = 0x80_baff;
const ERROR: u32 = 0xff_a298;
const OK: u32 = 0x5a_d68b;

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
    fn control(&self) -> Control {
        if self.file_busy {
            Control::Disabled
        } else {
            Control::Active
        }
    }

    fn runnable(&self) -> Control {
        if self.file_busy || self.project.output().is_none() {
            Control::Disabled
        } else {
            Control::Active
        }
    }
}

fn shader_name(id: ShaderId) -> String {
    format!("Fragment Shader {id}")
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
        .bg(rgb(BACKGROUND))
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
                .text_xs()
                .child(icon(glyph, MUTED))
                .child(div().flex_1().child(title))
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
        .text_sm()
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
        .text_xs()
        .bg(rgb(BORDER))
        .text_color(rgb(if disabled { MUTED } else { TEXT }))
        .when(!disabled, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(0x41_4b59)))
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
        .text_xs()
        .text_color(rgb(tint))
        .when(!disabled, |button| {
            button.cursor_pointer().hover(|style| style.bg(rgb(PANEL)))
        })
        .child(icon(glyph, tint))
        .child(label.into())
}
