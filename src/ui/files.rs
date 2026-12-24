//! opens, saves and discards projects through the system dialogs

use std::path::PathBuf;

use gpui::{AsyncWindowContext, Context, PathPromptOptions, PromptLevel, Window, prelude::*};

use crate::graph::{NodeId, Project};

use super::Workspace;

impl Workspace {
    pub(super) fn unsaved(&self) -> Unsaved {
        if self.project == self.saved_project {
            Unsaved::Clean
        } else {
            Unsaved::Dirty
        }
    }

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

    pub(super) fn file_action(
        &mut self,
        action: FileAction,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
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
                            // a graph that replaced another cannot be undone
                            // back into it
                            workspace.history.reset(&workspace.project);
                            // the fields and half-made wires held for the old
                            // graph's cards are about its nodes, whatever ids
                            // the new graph reuses
                            workspace.forget_nodes();
                            let pass = workspace
                                .project
                                .output_node()
                                .or_else(|| workspace.project.shaders().next().map(NodeId::Shader));
                            workspace.select_pass(pass, window, cx);
                            // a reopened graph fills its image slots without
                            // the author choosing the files again
                            workspace.read_images(window, cx);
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

/// Whether the open project differs from its last saved state.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unsaved {
    Clean,
    Dirty,
}

#[derive(Clone, Copy)]
pub(super) enum FileAction {
    New,
    Open,
    Save,
    /// A bundled graph, replacing the project as Open does.
    Preset(&'static str),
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
        FileAction::Preset(source) => Project::parse(source)
            .map(|project| Some(FileChange::Replace(project, None)))
            .map_err(|error| format!("Could not load the preset: {error}")),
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
