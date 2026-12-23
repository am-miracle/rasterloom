//! the toolbar: file menus, the preset chip and the Run button

use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, Window, deferred, div, prelude::*, px,
    rgb,
};

use crate::graph::ShaderId;

use super::{
    ACCENT, BORDER, CHROME, CONTROL, Control, LABEL_SIZE, MUTED, PANEL, Workspace,
    files::FileAction, icon_button, presets::PRESETS,
};

impl Workspace {
    fn menu_items(&self, menu: Menu) -> Vec<(&'static str, Action, Control)> {
        // a command that acts on the selection is only offered while a shader
        // is what the canvas has highlighted
        let selected = self.selected();
        let on_shader = if selected.is_some() {
            Control::Active
        } else {
            Control::Disabled
        };
        let always = Control::Active;
        match menu {
            Menu::File => vec![
                ("New", Action::File(FileAction::New), always),
                ("Open…", Action::File(FileAction::Open), always),
                ("Save", Action::File(FileAction::Save), always),
                ("Quit", Action::Quit, always),
            ],
            Menu::Edit => vec![
                ("Add Fragment Shader", Action::AddShader, always),
                ("Add Uniform Node", Action::AddUniform, always),
                (
                    "Remove Selected Shader",
                    Action::RemoveShader(selected),
                    on_shader,
                ),
            ],
            Menu::Graph => vec![
                (
                    "Connect Selected to Output",
                    Action::Connect(selected),
                    on_shader,
                ),
                ("Disconnect Output", Action::Connect(None), always),
                ("Reset Node Layout", Action::ResetLayout, always),
                ("Reset Zoom", Action::ResetZoom, always),
            ],
        }
    }

    fn run_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.menu = None;
        match action {
            Action::File(file) => self.file_action(file, window, cx),
            Action::AddShader => self.add_shader(window, cx),
            Action::AddUniform => self.add_uniform(window, cx),
            Action::RemoveShader(Some(shader)) => self.remove_shader(shader, window, cx),
            Action::Connect(shader) => self.wire_output(shader, window, cx),
            Action::ResetLayout => {
                self.project.clear_positions();
                cx.notify();
            }
            Action::ResetZoom => {
                self.zoom = 1.0;
                cx.notify();
            }
            Action::RemoveShader(None) => cx.notify(),
            // an unsaved graph prompts first
            Action::Quit => {
                if self.can_close(window, cx) {
                    cx.quit();
                }
            }
        }
    }

    fn menu_button(&self, menu: Menu, cx: &mut Context<'_, Self>) -> Div {
        let open = self.menu == Some(menu);
        div()
            .relative()
            .child(
                icon_button(menu.label(), menu.glyph(), menu.label(), self.control())
                    .when(open, |button| button.bg(rgb(CONTROL)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.menu = if view.menu == Some(menu) {
                            None
                        } else {
                            Some(menu)
                        };
                        cx.notify();
                    })),
            )
            .when(open, |wrapper| {
                // painted after the panes so the menu is not buried by the canvas
                wrapper.child(deferred(
                    div()
                        .absolute()
                        .top(px(28.0))
                        .left_0()
                        .w(px(220.0))
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .bg(rgb(PANEL))
                        .shadow_lg()
                        .p_1()
                        .children(self.menu_items(menu).into_iter().map(
                            |(label, action, control)| {
                                let disabled = control.is_disabled();
                                div()
                                    .id(label)
                                    .rounded_sm()
                                    .px_2()
                                    .py_1()
                                    .text_size(px(LABEL_SIZE))
                                    .when(disabled, |item| item.text_color(rgb(MUTED)))
                                    .when(!disabled, |item| {
                                        item.cursor_pointer().hover(|style| style.bg(rgb(BORDER)))
                                    })
                                    .child(label)
                                    // mouse down, so dismissal cannot beat the click
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |view, _, window, cx| {
                                            if disabled {
                                                view.menu = None;
                                                cx.notify();
                                            } else {
                                                view.run_action(action, window, cx);
                                            }
                                        }),
                                    )
                            },
                        )),
                ))
            })
    }

    pub(super) fn toolbar(&self, cx: &mut Context<'_, Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .bg(rgb(CHROME))
            .border_b_1()
            .border_color(rgb(BORDER))
            .on_mouse_down_out(cx.listener(|view, _: &MouseDownEvent, _, cx| {
                if view.menu.take().is_some() {
                    cx.notify();
                }
            }))
            .child(self.menu_button(Menu::File, cx))
            .child(self.menu_button(Menu::Edit, cx))
            .child(self.menu_button(Menu::Graph, cx))
            .child(
                icon_button("run", "play_outlined", "Run", self.runnable()).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.menu = None;
                        view.rerun(window, cx);
                    },
                )),
            )
            .child(
                icon_button("save", "download", "Save", self.control()).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.menu = None;
                        view.file_action(FileAction::Save, window, cx);
                    },
                )),
            )
            .child(
                icon_button("toggle-preview", "eye", "Preview", self.control())
                    .when(self.panel.visible, |button| button.bg(rgb(CONTROL)))
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.menu = None;
                        if view.panel.visible {
                            view.close_preview(window, cx);
                        } else {
                            view.open_preview(window, cx);
                        }
                    })),
            )
            .child(div().w(px(1.0)).h(px(16.0)).mx_2().bg(rgb(BORDER)))
            .child(div().text_color(rgb(MUTED)).child("Preset:"))
            .children(PRESETS.iter().map(|(label, source)| {
                div()
                    .id(gpui::SharedString::from(*label))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .px_2()
                    .py_1()
                    .text_size(px(LABEL_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(BORDER)))
                    .child(super::icon("blocks", ACCENT))
                    .child(*label)
                    .child(super::icon("chevron_down", MUTED))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.menu = None;
                        view.load_preset(source, window, cx);
                    }))
            }))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    File,
    Edit,
    Graph,
}

impl Menu {
    fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::Graph => "Graph",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Edit => "pencil",
            Self::Graph => "git_graph",
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    File(FileAction),
    AddShader,
    AddUniform,
    RemoveShader(Option<ShaderId>),
    Connect(Option<ShaderId>),
    ResetLayout,
    ResetZoom,
    Quit,
}
