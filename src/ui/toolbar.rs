//! the toolbar: file menus, the preset chip and the Run button

use gpui::{Context, Div, Window, deferred, div, prelude::*, px, rgb};

use std::path::Path;

use crate::graph::ShaderId;

use super::{
    ACCENT, BORDER, MUTED, PANEL, Workspace,
    files::{FileAction, Unsaved},
    icon_button,
    presets::PRESETS,
};

impl Workspace {
    fn menu_items(&self, menu: Menu) -> Vec<(&'static str, Action)> {
        let selected = self.editor.as_ref().map(|editor| editor.shader);
        match menu {
            Menu::File => vec![
                ("New", Action::File(FileAction::New)),
                ("Open…", Action::File(FileAction::Open)),
                ("Save", Action::File(FileAction::Save)),
            ],
            Menu::Edit => vec![
                ("Add Fragment Shader", Action::AddShader),
                ("Remove Selected Shader", Action::RemoveShader(selected)),
            ],
            Menu::Graph => vec![
                ("Connect Selected to Output", Action::Connect(selected)),
                ("Disconnect Output", Action::Connect(None)),
                ("Reset Node Layout", Action::ResetLayout),
                ("Reset Zoom", Action::ResetZoom),
            ],
        }
    }

    fn run_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.menu = None;
        match action {
            Action::File(file) => self.file_action(file, window, cx),
            Action::AddShader => self.add_shader(window, cx),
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
        }
    }

    fn menu_button(&self, menu: Menu, cx: &mut Context<'_, Self>) -> Div {
        let open = self.menu == Some(menu);
        div()
            .relative()
            .child(
                icon_button(menu.label(), menu.glyph(), menu.label(), self.control())
                    .when(open, |button| button.bg(rgb(BORDER)))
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
                        .children(self.menu_items(menu).into_iter().map(|(label, action)| {
                            div()
                                .id(label)
                                .rounded_sm()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(BORDER)))
                                .child(label)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.run_action(action, window, cx);
                                }))
                        })),
                ))
            })
    }

    pub(super) fn toolbar(&self, cx: &mut Context<'_, Self>) -> Div {
        let name = self.path.as_deref().and_then(Path::file_name).map_or_else(
            || "Untitled".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let dirty = self.unsaved() == Unsaved::Dirty;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_3()
            .py_2()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(self.menu_button(Menu::File, cx))
            .child(self.menu_button(Menu::Edit, cx))
            .child(self.menu_button(Menu::Graph, cx))
            .child(
                icon_button("run", "play_outlined", "Run", self.runnable())
                    .on_click(cx.listener(|view, _, window, cx| view.rerun(window, cx))),
            )
            .child(
                icon_button("save", "download", "Save", self.control()).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.file_action(FileAction::Save, window, cx);
                    },
                )),
            )
            .child(
                icon_button("toggle-preview", "eye", "Preview", self.control())
                    .when(self.panel.visible, |button| button.bg(rgb(BORDER)))
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.panel.visible {
                            view.close_preview(cx);
                        } else {
                            view.open_preview(window, cx);
                        }
                    })),
            )
            .child(div().w(px(1.0)).h(px(16.0)).mx_2().bg(rgb(BORDER)))
            .child(div().text_xs().text_color(rgb(MUTED)).child("Preset:"))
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
                    .text_xs()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(BORDER)))
                    .child(super::icon("blocks", ACCENT))
                    .child(*label)
                    .child(super::icon("chevron_down", MUTED))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.load_preset(source, window, cx);
                    }))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "Rasterloom — {name}{}",
                        if dirty { " •" } else { "" }
                    )),
            )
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
    RemoveShader(Option<ShaderId>),
    Connect(Option<ShaderId>),
    ResetLayout,
    ResetZoom,
}
