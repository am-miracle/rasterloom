//! lays out the workspace and handles project dialogs

use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use gpui_component::resizable::{h_resizable, resizable_panel};

use gpui::{
    AsyncWindowContext, Context, Div, PathPromptOptions, PromptLevel, Window, div, prelude::*, px,
    rgb,
};

use crate::{
    gpu::PreviewRenderer,
    graph::{Project, ShaderId},
};

use super::{ACCENT, BACKGROUND, BORDER, ERROR, MUTED, PANEL, TEXT, Workspace, icon_button};

const PRESETS: &[(&str, &str)] = &[(
    "Animated Plasma",
    include_str!("../../assets/presets/01_animated_plasma.json"),
)];

impl Workspace {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<'_, Self>) -> Self {
        let project = Project::new();
        let mut workspace = Self {
            saved_project: project.clone(),
            project,
            path: None,
            editor: None,
            renderer: Arc::new(PreviewRenderer::default()),
            clock: Instant::now(),
            frame: None,
            frame_rate: None,
            canvas_origin: Rc::default(),
            dragged: None,
            zoom: 1.0,
            menu: None,
            properties: true,
            fit: true,
            branch: checkout_branch(),
            diagnostic: None,
            preview_task: None,
            file_busy: false,
            file_error: None,
        };
        workspace.select_shader(workspace.project.output(), window, cx);
        workspace.queue_preview(window, cx);
        workspace
    }

    fn load_preset(&mut self, source: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        match Project::parse(source) {
            Ok(project) => {
                self.clear_preview(window, cx);
                self.saved_project = project.clone();
                self.project = project;
                self.path = None;
                self.file_error = None;
                let shader = self
                    .project
                    .output()
                    .or_else(|| self.project.shaders().next());
                self.select_shader(shader, window, cx);
                self.queue_preview(window, cx);
            }
            Err(error) => self.file_error = Some(format!("Could not load the preset: {error}")),
        }
        cx.notify();
    }

    pub(super) fn rerun(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy || self.project.output().is_none() {
            return;
        }
        self.diagnostic = None;
        self.queue_preview(window, cx);
    }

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
                wrapper.child(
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
                )
            })
    }

    fn unsaved(&self) -> Unsaved {
        if self.project == self.saved_project {
            Unsaved::Clean
        } else {
            Unsaved::Dirty
        }
    }

    fn toolbar(&self, cx: &mut Context<'_, Self>) -> Div {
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
                icon_button("run", "play", "Run", self.control())
                    .on_click(cx.listener(|view, _, window, cx| view.rerun(window, cx))),
            )
            .child(
                icon_button("save", "save", "Save", self.control()).on_click(cx.listener(
                    |view, _, window, cx| {
                        view.file_action(FileAction::Save, window, cx);
                    },
                )),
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
                    .child(super::icon("palette", ACCENT))
                    .child(*label)
                    .child(super::icon("chevron-down", MUTED))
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

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(self.toolbar(cx))
            .children(self.file_error.as_ref().map(|error| {
                div()
                    .px_4()
                    .py_2()
                    .text_sm()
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
                                .child(self.editor(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size(px(360.0))
                                .size_range(px(200.0)..px(1200.0))
                                .child(self.preview(cx)),
                        ),
                ),
            )
            .child(self.status_bar(cx))
    }
}

impl Workspace {
    pub(crate) fn can_close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if self.file_busy {
            return false;
        }
        if self.project == self.saved_project {
            return true;
        }
        self.file_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |workspace, cx| {
            let discard = confirm_discard(cx).await.unwrap_or(false);
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.file_busy = false;
                    if discard {
                        window.remove_window();
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        false
    }

    fn file_action(&mut self, action: FileAction, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.file_busy {
            return;
        }
        self.file_busy = true;
        self.file_error = None;
        let unsaved = self.unsaved();
        let snapshot = self.project.clone();
        let path = self.path.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let result = run_file_action(action, unsaved, snapshot, path, cx).await;
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.file_busy = false;
                    match result {
                        Ok(Some(FileChange::Replace(project, path))) => {
                            workspace.clear_preview(window, cx);
                            workspace.saved_project = project.clone();
                            workspace.project = project;
                            workspace.path = path;
                            let shader = workspace
                                .project
                                .output()
                                .or_else(|| workspace.project.shaders().next());
                            workspace.select_shader(shader, window, cx);
                            workspace.queue_preview(window, cx);
                        }
                        Ok(Some(FileChange::Saved(project, path))) => {
                            workspace.saved_project = project;
                            workspace.path = Some(path);
                        }
                        Ok(None) => {}
                        Err(error) => workspace.file_error = Some(error),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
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
            Self::Graph => "workflow",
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

// the checkout this graph is being edited in, read once at startup
fn checkout_branch() -> Option<String> {
    let head = std::fs::read_to_string(".git/HEAD").ok()?;
    let name = head.trim().strip_prefix("ref: refs/heads/")?;
    Some(name.to_owned())
}

/// Whether the open project differs from its last saved state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsaved {
    Clean,
    Dirty,
}

#[derive(Clone, Copy)]
enum FileAction {
    New,
    Open,
    Save,
}

enum FileChange {
    Replace(Project, Option<PathBuf>),
    Saved(Project, PathBuf),
}

async fn run_file_action(
    action: FileAction,
    unsaved: Unsaved,
    project: Project,
    path: Option<PathBuf>,
    cx: &mut AsyncWindowContext,
) -> Result<Option<FileChange>, String> {
    if unsaved == Unsaved::Dirty
        && !matches!(action, FileAction::Save)
        && !confirm_discard(cx).await?
    {
        return Ok(None);
    }
    match action {
        FileAction::New => Ok(Some(FileChange::Replace(Project::new(), None))),
        FileAction::Open => {
            let chooser = cx
                .update(|_, cx| {
                    cx.prompt_for_paths(PathPromptOptions {
                        files: true,
                        directories: false,
                        multiple: false,
                        prompt: Some("Open Rasterloom project".into()),
                    })
                })
                .map_err(|error| error.to_string())?;
            let paths = chooser
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| format!("Could not choose a project: {error}"))?;
            let Some(path) = paths.and_then(|paths| paths.into_iter().next()) else {
                return Ok(None);
            };
            cx.background_spawn(async move {
                let project = Project::open(&path)
                    .map_err(|error| format!("Could not open {}: {error}", path.display()))?;
                Ok(Some(FileChange::Replace(project, Some(path))))
            })
            .await
        }
        FileAction::Save => {
            let path = if let Some(path) = path {
                path
            } else {
                let directory = std::env::current_dir().map_err(|error| error.to_string())?;
                let chooser = cx
                    .update(|_, cx| cx.prompt_for_new_path(&directory, Some("Untitled.json")))
                    .map_err(|error| error.to_string())?;
                let path = chooser
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| format!("Could not choose a save location: {error}"))?;
                let Some(path) = path else {
                    return Ok(None);
                };
                path
            };
            cx.background_spawn(async move {
                project
                    .save(&path)
                    .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
                Ok(Some(FileChange::Saved(project, path)))
            })
            .await
        }
    }
}

async fn confirm_discard(cx: &mut AsyncWindowContext) -> Result<bool, String> {
    let answer = cx
        .update(|window, cx| {
            window.prompt(
                PromptLevel::Warning,
                "Discard unsaved changes?",
                Some("Save the current project first to keep your edits."),
                &["Cancel", "Discard"],
                cx,
            )
        })
        .map_err(|error| error.to_string())?;
    Ok(matches!(answer.await, Ok(1)))
}
