//! edits the selected shader and shows its preview diagnostic

use gpui::{Context, Div, Window, div, prelude::*, px, rgb};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::{
    graph::{NodeId, ShaderId},
    state::Editor,
};

use super::{CODE_LINE_HEIGHT, CODE_SIZE, ERROR, MONO_FONT, PANEL, Workspace, empty, pane};

impl Workspace {
    pub(super) fn select_shader(
        &mut self,
        shader: Option<ShaderId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.editor = shader.and_then(|shader| {
            let source = self.project.source(shader)?.to_owned();
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .code_editor("text")
                    .default_value(source)
            });
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |workspace, input, event, window, cx| {
                    // a file dialog is holding a copy of the project to replace this one
                    if matches!(event, InputEvent::Change) && !workspace.file_busy {
                        let source = input.read(cx).value().to_string();
                        if workspace.project.set_source(shader, source) {
                            if workspace.project.output() == Some(shader) {
                                workspace.queue_preview(window, cx);
                            }
                            cx.notify();
                        }
                    }
                },
            );
            let node = NodeId::Shader(shader);
            let title = super::title_input(node, self.project.title(node), window, cx);
            Some(Editor {
                shader,
                input,
                title: title.0,
                _subscriptions: [subscription, title.1],
            })
        });
        self.rebuild_sliders(window, cx);
    }

    pub(super) fn editor(&self, cx: &mut Context<'_, Self>) -> Div {
        let editor = pane("WGSL Editor", "code", super::pane_menu());
        let Some(active) = &self.editor else {
            return editor.child(empty("Select a fragment shader"));
        };
        editor
            .child(super::inspector::active_node(active, self.control()))
            .children(self.params_panel(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .px_2()
                    .font_family(MONO_FONT)
                    .text_size(px(CODE_SIZE))
                    .line_height(px(CODE_SIZE * CODE_LINE_HEIGHT))
                    .child(
                        Input::new(&active.input)
                            .appearance(false)
                            .disabled(self.file_busy)
                            .h_full(),
                    ),
            )
            .when(self.project.output() == Some(active.shader), |editor| {
                editor.children(self.diagnostic.as_ref().map(|message| {
                    div()
                        .id("shader-diagnostic")
                        .max_h(px(145.0))
                        .overflow_y_scroll()
                        .p_3()
                        .bg(rgb(PANEL))
                        .font_family(MONO_FONT)
                        .text_color(rgb(ERROR))
                        .whitespace_normal()
                        .child(message.clone())
                }))
            })
    }
}
