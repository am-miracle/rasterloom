//! lays out the three resizable panes between the toolbar and the status bar

use std::{cell::Cell, rc::Rc, sync::Arc, time::Instant};

use gpui::{Context, Window, div, prelude::*, px, rgb};
use gpui_component::resizable::{h_resizable, resizable_panel};

use crate::{
    gpu::{DEFAULT_SIZE, PreviewRenderer},
    graph::Project,
    state::{PreviewPanel, Scale},
};

use super::{
    BORDER, ERROR, History, KEY_CONTEXT, LABEL_SIZE, Redo, SURFACE, TEXT, UI_FONT, Undo, Workspace,
    status::checkout_branch, viewport::Start,
};

impl Workspace {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let project = Project::new();
        let mut workspace = Self {
            history: History::new(&project),
            focus: cx.focus_handle(),
            saved_project: project.clone(),
            project,
            path: None,
            editor: None,
            selection: None,
            renaming: None,
            controls: std::collections::BTreeMap::new(),
            renderer: Arc::new(PreviewRenderer::default()),
            clock: Instant::now(),
            frame: None,
            frame_rate: None,
            rendering: false,
            preview_pane: Rc::new(Cell::new(DEFAULT_SIZE)),
            preview_passes: Rc::default(),
            preview_order: Vec::new(),
            timings: std::collections::BTreeMap::new(),
            images: std::collections::BTreeMap::new(),
            preview_size: DEFAULT_SIZE,
            readback_bytes: 0,
            canvas_origin: Rc::default(),
            dragged: None,
            armed: None,
            zoom: 1.0,
            menu: None,
            add_menu: false,
            card_menu: None,
            panel: PreviewPanel {
                visible: true,
                properties: true,
                target_menu: false,
                scale: Scale::Fit,
            },
            branch: checkout_branch(),
            diagnostic: None,
            blamed: None,
            preview_task: None,
            file_busy: false,
            file_error: None,
        };
        workspace.select_pass(workspace.project.output_node(), window, cx);
        // the graph holds the keyboard until a field is clicked into, so ⌘Z
        // walks the graph back from the moment the window opens
        window.focus(&workspace.focus);
        workspace.queue_preview(window, cx);
        workspace
    }

    pub(super) fn rerun(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy || self.project.output_node().is_none() {
            return;
        }
        self.diagnostic = None;
        self.blamed = None;
        self.frame_rate = None;
        // restarting the clock makes Run visible on an animated shader
        self.clock = Instant::now();
        self.panel.visible = true;
        self.start_preview(Start::Immediate, window, cx);
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &Undo, window, cx| view.undo(window, cx)))
            .on_action(cx.listener(|view, _: &Redo, window, cx| view.redo(window, cx)))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(SURFACE))
            .text_color(rgb(TEXT))
            .font_family(UI_FONT)
            .text_size(px(LABEL_SIZE))
            .child(self.toolbar(cx))
            .children(self.file_error.as_ref().map(|error| {
                div()
                    .px_4()
                    .py_2()
                    .text_color(rgb(ERROR))
                    .child(error.clone())
            }))
            .child(
                div().flex().flex_1().min_h_0().bg(rgb(BORDER)).child(
                    h_resizable("workspace-panes")
                        .child(
                            resizable_panel()
                                .size(px(420.0))
                                .size_range(px(220.0)..px(1200.0))
                                .child(self.graph(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size(px(480.0))
                                .size_range(px(240.0)..px(1400.0))
                                .child(self.editor()),
                        )
                        .when(self.panel.visible, |panes| {
                            panes.child(
                                resizable_panel()
                                    .size(px(360.0))
                                    .size_range(px(200.0)..px(1200.0))
                                    .child(self.preview(cx)),
                            )
                        }),
                ),
            )
            .child(self.status_bar(cx))
    }
}
