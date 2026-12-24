//! edits the selected shader and shows its preview diagnostic

use gpui::{Context, Div, Window, div, prelude::*, px, rgb};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::{
    graph::{NodeId, ShaderId},
    state::Editor,
};

use super::{CODE_LINE_HEIGHT, CODE_SIZE, ERROR, Edit, MONO_FONT, PANEL, Workspace, empty, pane};

impl Workspace {
    pub(super) fn select_shader(
        &mut self,
        shader: Option<ShaderId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.select_pass(shader.map(NodeId::Shader), window, cx);
    }

    /// Open a pass's WGSL in the editor, whether it renders or computes.
    pub(super) fn select_pass(
        &mut self,
        pass: Option<NodeId>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.editor = pass.and_then(|pass| {
            let source = self.project.pass_source(pass)?.to_owned();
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
                        if workspace.project.set_pass_source(pass, source) {
                            workspace.record(Edit::Source(pass));
                            workspace.queue_preview(window, cx);
                            cx.notify();
                        }
                    }
                },
            );
            Some(Editor {
                pass,
                input,
                _subscription: subscription,
            })
        });
        if let Some(pass) = pass {
            self.select_node(pass, window, cx);
        } else {
            self.selection = None;
        }
        self.rebuild_controls(window, cx);
    }

    pub(super) fn editor(&self) -> Div {
        let editor = pane("WGSL Editor", "code", super::pane_menu());
        let Some(active) = &self.editor else {
            return editor.child(empty("Select a shader or compute pass"));
        };
        editor
            .child(super::inspector::active_node(active.pass))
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
            .when(self.shows_error(active.pass), |editor| {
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
