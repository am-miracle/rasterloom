//! the toolbar: the file, edit, graph and preset menus, and the Run button

use gpui::{
    Context, Div, FontWeight, IntoElement, MouseButton, MouseDownEvent, Window, deferred, div,
    prelude::*, px, rgb,
};

use crate::graph::{NodeId, ShaderId};

use super::{
    ACCENT, BORDER, CHROME, CONTROL, Control, Edit, LABEL_SIZE, MUTED, PANEL, Workspace,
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
        // the Output reads a compute pass as readily as a shader
        let pass = self.selected_pass();
        let on_pass = if pass.is_some() {
            Control::Active
        } else {
            Control::Disabled
        };
        let always = Control::Active;
        let enabled = |on: bool| {
            if on {
                Control::Active
            } else {
                Control::Disabled
            }
        };
        let on_undo = enabled(self.history.can_undo());
        let on_redo = enabled(self.history.can_redo());
        match menu {
            Menu::File => vec![
                ("New", Action::File(FileAction::New), always),
                ("Open…", Action::File(FileAction::Open), always),
                ("Save", Action::File(FileAction::Save), always),
                ("Quit", Action::Quit, always),
            ],
            Menu::Edit => vec![
                ("Undo", Action::Undo, on_undo),
                ("Redo", Action::Redo, on_redo),
                ("Add Fragment Shader", Action::AddShader, always),
                ("Add Compute Pass", Action::AddCompute, always),
                ("Add Uniform Node", Action::AddUniform, always),
                ("Add Image Node", Action::AddTexture, always),
                (
                    "Remove Selected Shader",
                    Action::RemoveShader(selected),
                    on_shader,
                ),
            ],
            // the bundled graphs are file actions like Open, so they are a
            // menu of them rather than a chip a preset
            Menu::Preset => PRESETS
                .iter()
                .map(|(label, source)| (*label, Action::File(FileAction::Preset(source)), always))
                .collect(),
            Menu::Graph => vec![
                ("Connect Selected to Output", Action::Connect(pass), on_pass),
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
            Action::AddCompute => self.add_compute(window, cx),
            Action::AddUniform => self.add_uniform(window, cx),
            Action::AddTexture => self.add_texture(window, cx),
            Action::RemoveShader(Some(shader)) => self.remove_shader(shader, window, cx),
            Action::Connect(pass) => self.wire_output(pass, window, cx),
            Action::ResetLayout => {
                self.project.clear_positions();
                self.record(Edit::Structure);
                cx.notify();
            }
            Action::ResetZoom => {
                self.zoom = 1.0;
                cx.notify();
            }
            Action::Undo => self.undo(window, cx),
            Action::Redo => self.redo(window, cx),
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
                    .on_click(cx.listener(move |view, _, _, cx| view.open_menu(menu, cx))),
            )
            .when(open, |wrapper| wrapper.child(self.menu_list(menu, cx)))
    }

    /// The chip that opens the bundled graphs, showing which one is loaded.
    fn preset_menu(&self, cx: &mut Context<'_, Self>) -> Div {
        let open = self.menu == Some(Menu::Preset);
        let loaded = self
            .project
            .name()
            .map_or_else(|| "Choose".to_owned(), ToOwned::to_owned);
        div()
            .relative()
            .child(
                div()
                    .id("preset")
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
                    .when(open, |chip| chip.bg(rgb(BORDER)))
                    .hover(|style| style.bg(rgb(BORDER)))
                    .child(super::icon(Menu::Preset.glyph(), ACCENT))
                    .child(loaded)
                    .child(super::icon("chevron_down", MUTED))
                    .on_click(cx.listener(|view, _, _, cx| view.open_menu(Menu::Preset, cx))),
            )
            .when(open, |wrapper| {
                wrapper.child(self.menu_list(Menu::Preset, cx))
            })
    }

    fn open_menu(&mut self, menu: Menu, cx: &mut Context<'_, Self>) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
        cx.notify();
    }

    fn menu_list(&self, menu: Menu, cx: &mut Context<'_, Self>) -> impl IntoElement {
        // painted after the panes so the menu is not buried by the canvas
        deferred(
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
                .children(
                    self.menu_items(menu)
                        .into_iter()
                        .map(|(label, action, control)| {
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
                        }),
                ),
        )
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
            .child(self.preset_menu(cx))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    File,
    Edit,
    Graph,
    Preset,
}

impl Menu {
    fn label(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Edit => "Edit",
            Self::Graph => "Graph",
            Self::Preset => "Preset",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Edit => "pencil",
            Self::Graph => "git_graph",
            Self::Preset => "blocks",
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    File(FileAction),
    Undo,
    Redo,
    AddShader,
    AddCompute,
    AddUniform,
    AddTexture,
    RemoveShader(Option<ShaderId>),
    Connect(Option<NodeId>),
    ResetLayout,
    ResetZoom,
    Quit,
}
