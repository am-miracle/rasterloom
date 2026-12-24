//! the controls behind a card: which name is being typed into, and the slider
//! and rename plumbing the canvas paints

use gpui::{App, Context, Div, Window, div, prelude::*, px, rgb};
use gpui_component::{
    input::{InputEvent, InputState},
    slider::{SliderEvent, SliderState},
};

use crate::{
    graph::{NodeId, Param, UniformId},
    state::{Controls, Rename, Selection, SliderRow},
};

use super::{BORDER, Edit, MONO_FONT, MUTED, SMALL_SIZE, Workspace, viewport::Start};

// a slider crosses its range in this many positions
const STEPS: f32 = 200.0;

/// Where a value sits on its slider, from 0 to 1.
///
/// The slider runs over that fixed span rather than over the param's own
/// range, because it rounds to whole steps measured from zero: a step of the
/// range's width would land near `min` without reaching it, and a narrow range
/// would round the step away altogether.
fn fraction(param: &Param) -> f32 {
    ((param.value - param.min) / (param.max - param.min)).clamp(0.0, 1.0)
}

fn value_at(param: &Param, fraction: f32) -> f32 {
    let fraction = fraction.clamp(0.0, 1.0);
    // an end hands back the bound itself: a range as lopsided as -1 to 1e-8
    // has a span that rounds to 1.0, which interpolation cannot climb back
    if fraction <= 0.0 {
        return param.min;
    }
    if fraction >= 1.0 {
        return param.max;
    }
    param.min + fraction * (param.max - param.min)
}

pub(super) fn active_node(pass: NodeId) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .font_family(MONO_FONT)
        .text_size(px(SMALL_SIZE))
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(super::icon("file_code", MUTED))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_color(rgb(MUTED))
                .child(match pass {
                    NodeId::Compute(id) => format!("compute-pass-{id}.wgsl"),
                    NodeId::Shader(id) => format!("fragment-shader-{id}.wgsl"),
                    _ => "untitled.wgsl".to_owned(),
                }),
        )
}

impl Workspace {
    /// Highlight a card and hold the field its title is typed into.
    pub(super) fn select_node(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self
            .selection
            .as_ref()
            .is_some_and(|held| held.node == node)
        {
            return;
        }
        self.renaming = None;
        let (title, subscription) = super::title_input(node, self.project.title(node), window, cx);
        self.selection = Some(Selection {
            node,
            title,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Build the controls for every Uniform node. Called whenever a node or a
    /// param appears or goes, never when a value moves.
    pub(super) fn rebuild_controls(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let controls = self
            .project
            .uniforms()
            .map(|uniform| {
                let rows = self
                    .project
                    .params(uniform)
                    .iter()
                    .enumerate()
                    .map(|(slot, param)| slider_row(uniform, slot, param, window, cx))
                    .collect();
                (uniform, Controls { rows })
            })
            .collect();
        self.controls = controls;
        // the fields a rename was pointing at have just been replaced
        self.renaming = None;
        cx.notify();
    }

    // only a uniform that feeds a shader can change what is rendered
    fn params_changed(
        &mut self,
        uniform: UniformId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.project.uniform_target(uniform).is_some() {
            // a slider cannot tangle a graph, so a refusal here is impossible
            drop(self.publish_passes());
            // a render already in flight picks the new values up itself
            if !self.rendering {
                self.start_preview(Start::Immediate, window, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn add_param(
        &mut self,
        uniform: UniformId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy || !self.project.add_param(uniform) {
            return;
        }
        self.record(Edit::Structure);
        self.rebuild_controls(window, cx);
        self.params_changed(uniform, window, cx);
        // a fresh param is called `p3`, so it is added ready to be named
        let slot = self.project.params(uniform).len().saturating_sub(1);
        self.start_rename(Rename::Param(uniform, slot), window, cx);
    }

    pub(super) fn remove_param(
        &mut self,
        uniform: UniformId,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        self.project.remove_param(uniform, slot);
        self.record(Edit::Structure);
        self.rebuild_controls(window, cx);
        self.params_changed(uniform, window, cx);
    }

    /// Open one of a card's names as a field, and put the caret in it.
    pub(super) fn start_rename(
        &mut self,
        rename: Rename,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        self.renaming = Some(rename);
        let input = match rename {
            Rename::Title(_) => self.selection.as_ref().map(|held| held.title.clone()),
            Rename::Param(uniform, slot) => self
                .controls
                .get(&uniform)
                .and_then(|controls| controls.rows.get(slot))
                .map(|row| row.name.clone()),
        };
        if let Some(input) = input {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        cx.notify();
    }

    /// Whether what was typed into a param's field was kept. A refused name
    /// leaves the stored one in place, and the field reads red until it is
    /// something WGSL will take.
    pub(super) fn name_refused(&self, uniform: UniformId, slot: usize, cx: &App) -> bool {
        self.controls
            .get(&uniform)
            .and_then(|controls| controls.rows.get(slot))
            .zip(self.project.params(uniform).get(slot))
            .is_some_and(|(row, param)| param.name != row.name.read(cx).value())
    }
}

fn slider_row(
    uniform: UniformId,
    slot: usize,
    param: &Param,
    window: &mut Window,
    cx: &mut Context<'_, Workspace>,
) -> SliderRow {
    let name = cx.new(|cx| InputState::new(window, cx).default_value(param.name.clone()));
    let value = cx.new(|_| {
        SliderState::new()
            .min(0.0)
            .max(1.0)
            .step(1.0 / STEPS)
            .default_value(fraction(param))
    });
    let renamed = cx.subscribe_in(&name, window, move |workspace, input, event, _, cx| {
        // a file dialog is holding a copy of the project to replace this one
        if workspace.file_busy {
            return;
        }
        match event {
            InputEvent::Change => {
                let typed = input.read(cx).value().to_string();
                // a refused name leaves the stored one in place, which is what
                // marks the field as unusable
                if workspace.project.rename_param(uniform, slot, &typed) {
                    workspace.record(Edit::ParamName(uniform, slot));
                }
                cx.notify();
            }
            // a refused name keeps the field open, red, rather than vanishing
            // with what was typed into it
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                // only this field closes its own rename: a blur can arrive
                // after the next field has opened
                if workspace.renaming == Some(Rename::Param(uniform, slot))
                    && !workspace.name_refused(uniform, slot, cx)
                {
                    workspace.renaming = None;
                    cx.notify();
                }
            }
            InputEvent::Focus => {}
        }
    });
    let moved = cx.subscribe_in(&value, window, move |workspace, _, event, window, cx| {
        let SliderEvent::Change(moved) = event;
        // a file dialog is holding a copy of the project to replace this one
        if workspace.file_busy {
            return;
        }
        let Some(value) = workspace
            .project
            .params(uniform)
            .get(slot)
            .map(|param| value_at(param, moved.start()))
        else {
            return;
        };
        if workspace.project.set_param_value(uniform, slot, value) {
            workspace.record(Edit::ParamValue(uniform, slot));
            workspace.params_changed(uniform, window, cx);
        }
    });
    SliderRow {
        name,
        value,
        _subscriptions: [renamed, moved],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Project;

    fn param(min: f32, max: f32, value: f32) -> Param {
        Param {
            name: "p".to_owned(),
            value,
            min,
            max,
        }
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "an end of the slider hands back a stored bound, not a sum"
    )]
    fn a_slider_end_hands_back_its_bound_however_lopsided_the_range() {
        let lopsided = param(-1.0, 1.0e-8, 0.0);
        assert_eq!((lopsided.max - lopsided.min), 1.0, "the span rounds away");
        assert_eq!(value_at(&lopsided, 1.0), 1.0e-8);
        assert_eq!(value_at(&lopsided, 0.0), -1.0);
        // and in between it still interpolates
        assert_eq!(value_at(&param(1.0, 20.0, 6.0), 0.5), 10.5);
    }

    // dragging `scale` fully left used to land on 1.045, not its own minimum
    #[test]
    fn a_slider_reaches_both_ends_of_the_range_it_was_given() {
        let preset =
            Project::parse(include_str!("../../assets/presets/01_animated_plasma.json")).unwrap();
        let params = preset.params_for(NodeId::Shader(preset.output().unwrap()));
        for param in params {
            assert!((value_at(param, 0.0) - param.min).abs() < f32::EPSILON);
            assert!((value_at(param, 1.0) - param.max).abs() < 1.0e-5);
            // and a stored value sits where its own position puts it
            let round_trip = value_at(param, fraction(param));
            assert!((round_trip - param.value).abs() < 1.0e-5, "{param:?}");
        }
        let scale = &params[1];
        assert!((scale.min - 1.0).abs() < f32::EPSILON, "{scale:?}");
        assert!(fraction(scale) > 0.0, "6.0 is not at either end of 1..20");
    }
}
