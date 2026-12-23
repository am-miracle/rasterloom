//! controls for the active node: the file it edits, and the params of the
//! Uniform node feeding it

use gpui::{ClipboardItem, Context, Div, SharedString, Window, div, prelude::*, px, rgb};
use gpui_component::{
    input::{Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState},
};

use crate::{
    gpu::params_declaration,
    graph::{NodeId, PARAMS_MAX, Param, UniformId},
    state::{Editor, SliderRow, Sliders},
};

use super::{
    BORDER, Control, ERROR, MONO_FONT, MUTED, PANEL, SMALL_SIZE, TEXT, UNIFORM_EDGE, Workspace,
    button, icon, viewport::Start,
};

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

pub(super) fn active_node(active: &Editor, control: Control) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .text_size(px(SMALL_SIZE))
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(super::icon("file_code", MUTED))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(&active.title)
                    .appearance(false)
                    .disabled(control.is_disabled()),
            ),
        )
        .child(
            div()
                .flex_none()
                .truncate()
                .font_family(MONO_FONT)
                .text_color(rgb(MUTED))
                .child(format!("fragment-shader-{}.wgsl", active.shader)),
        )
}

impl Workspace {
    /// Build a row of controls for each param of the Uniform node feeding the
    /// selected shader. Called whenever that set changes, never for a value.
    pub(super) fn rebuild_sliders(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let attached = self
            .selected()
            .and_then(|shader| self.project.attached(shader));
        let sliders = attached.map(|uniform| {
            let node = NodeId::Uniform(uniform);
            let (title, subscription) =
                super::title_input(node, self.project.title(node), window, cx);
            Sliders {
                uniform,
                title,
                rows: self
                    .project
                    .params(uniform)
                    .iter()
                    .enumerate()
                    .map(|(slot, param)| slider_row(slot, param, window, cx))
                    .collect(),
                _title_subscription: subscription,
            }
        });
        self.sliders = sliders;
        cx.notify();
    }

    // only the shader this uniform feeds needs a new frame
    fn params_changed(
        &mut self,
        uniform: UniformId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(shader) = self.project.uniform_target(uniform)
            && self.project.output() == Some(shader)
        {
            self.preview_params
                .replace(self.project.params_for(shader).to_vec());
            // a render already in flight picks the new values up itself
            if !self.rendering {
                self.start_preview(Start::Immediate, window, cx);
            }
        }
        cx.notify();
    }

    fn add_param(&mut self, uniform: UniformId, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy || !self.project.add_param(uniform) {
            return;
        }
        self.rebuild_sliders(window, cx);
        self.params_changed(uniform, window, cx);
    }

    fn remove_param(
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
        self.rebuild_sliders(window, cx);
        self.params_changed(uniform, window, cx);
    }

    fn param_row(
        &self,
        uniform: UniformId,
        slot: usize,
        row: &SliderRow,
        cx: &mut Context<'_, Self>,
    ) -> Div {
        let params = self.project.params(uniform);
        let stored = params.get(slot);
        let refused = stored.is_some_and(|param| param.name != row.name.read(cx).value());
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(96.0))
                            .font_family(MONO_FONT)
                            .text_size(px(SMALL_SIZE))
                            .text_color(rgb(if refused { ERROR } else { TEXT }))
                            .child(
                                Input::new(&row.name)
                                    .appearance(false)
                                    .disabled(self.file_busy),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Slider::new(&row.value).disabled(self.file_busy)),
                    )
                    .child(
                        div()
                            .w(px(40.0))
                            .font_family(MONO_FONT)
                            .text_size(px(SMALL_SIZE))
                            .text_color(rgb(MUTED))
                            .child(
                                stored.map_or_else(String::new, |param| {
                                    format!("{:.2}", param.value)
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("remove-param-{slot}")))
                            .cursor_pointer()
                            .child(icon("close", MUTED))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.remove_param(uniform, slot, window, cx);
                            })),
                    ),
            )
            .when(refused, |row| {
                row.child(
                    div()
                        .text_size(px(SMALL_SIZE))
                        .text_color(rgb(ERROR))
                        .child("Not a usable WGSL member name, so it was not stored"),
                )
            })
    }

    pub(super) fn params_panel(&self, cx: &mut Context<'_, Self>) -> Option<Div> {
        let sliders = self.sliders.as_ref()?;
        let uniform = sliders.uniform;
        let full = if self.file_busy || self.project.params(uniform).len() >= PARAMS_MAX {
            Control::Disabled
        } else {
            Control::Active
        };
        let declaration = params_declaration(self.project.params(uniform));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(rgb(BORDER))
                .bg(rgb(PANEL))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon("blocks", UNIFORM_EDGE))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&sliders.title)
                                    .appearance(false)
                                    .disabled(self.file_busy),
                            ),
                        )
                        // the declaration is there to be pasted into a shader
                        .children(declaration.clone().map(|wgsl| {
                            button("copy-params", "Copy", self.control()).on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(wgsl.clone()));
                                },
                            ))
                        }))
                        .child(button("add-param", "+ Param", full).on_click(cx.listener(
                            move |view, _, window, cx| view.add_param(uniform, window, cx),
                        ))),
                )
                // sixteen rows would otherwise push the editor off the pane
                .child(
                    div()
                        .id("params-rows")
                        .flex()
                        .flex_col()
                        .gap_2()
                        .max_h(px(208.0))
                        .overflow_y_scroll()
                        .children(
                            sliders
                                .rows
                                .iter()
                                .enumerate()
                                .map(|(slot, row)| self.param_row(uniform, slot, row, cx)),
                        ),
                )
                .children(declaration.map(|declaration| {
                    div()
                        .id("params-declaration")
                        .max_h(px(132.0))
                        .overflow_y_scroll()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .p_2()
                        .font_family(MONO_FONT)
                        .text_size(px(SMALL_SIZE))
                        .text_color(rgb(MUTED))
                        .child(declaration)
                }))
                .when(sliders.rows.is_empty(), |panel| {
                    panel.child(
                        div()
                            .text_color(rgb(MUTED))
                            .child("Add a param to give this shader a slider."),
                    )
                }),
        )
    }
}

fn slider_row(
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
        if matches!(event, InputEvent::Change) {
            let Some(uniform) = workspace.sliders.as_ref().map(|sliders| sliders.uniform) else {
                return;
            };
            let typed = input.read(cx).value().to_string();
            // a refused name leaves the stored one in place, which is what
            // marks the row as unusable
            workspace.project.rename_param(uniform, slot, &typed);
            cx.notify();
        }
    });
    let moved = cx.subscribe_in(&value, window, move |workspace, _, event, window, cx| {
        let SliderEvent::Change(moved) = event;
        // a file dialog is holding a copy of the project to replace this one
        if workspace.file_busy {
            return;
        }
        let Some(uniform) = workspace.sliders.as_ref().map(|sliders| sliders.uniform) else {
            return;
        };
        let Some(value) = workspace
            .project
            .params(uniform)
            .get(slot)
            .map(|param| value_at(param, moved.start()))
        else {
            return;
        };
        if workspace.project.set_param_value(uniform, slot, value) {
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
        let params = preset.params_for(preset.output().unwrap());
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
