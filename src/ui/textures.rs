//! chooses image files and decodes them for the slots that read them

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{Context, PathPromptOptions, Window, prelude::*};

use crate::{
    graph::{NodeId, TextureId},
    state::{Imported, Loaded, Workspace},
};

use super::Edit;

impl Workspace {
    /// Ask for a file for one Image node, and read it once it is chosen.
    pub(super) fn choose_image(
        &mut self,
        texture: TextureId,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if self.file_busy {
            return;
        }
        self.file_busy = true;
        self.file_error = None;
        cx.notify();
        cx.spawn_in(window, async move |workspace, cx| {
            let chosen = pick(cx).await;
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.file_busy = false;
                    match chosen {
                        Ok(Some(path)) => workspace.set_image(texture, &path, window, cx),
                        Ok(None) => {}
                        Err(error) => workspace.file_error = Some(error),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    fn set_image(
        &mut self,
        texture: TextureId,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let stored = path.to_string_lossy().into_owned();
        if !self.project.set_texture_path(texture, Some(stored)) {
            return;
        }
        self.record(Edit::Structure);
        self.read_images(window, cx);
        // whatever slot reads this node now samples a different image
        self.republish(window, cx);
    }

    /// Decode whatever the graph's Image nodes name and this workspace has not
    /// read yet, and let go of what no node names any more.
    ///
    /// Called after a path changes and after a file replaces the graph, so a
    /// reopened project fills its slots without the author asking again.
    pub(super) fn read_images(&mut self, window: &Window, cx: &mut Context<'_, Self>) {
        let keep: BTreeSet<PathBuf> = self.project.texture_paths().map(PathBuf::from).collect();
        self.renderer.forget_images(&keep);
        self.images
            .retain(|texture, held| self.project.texture_path(*texture) == Some(&held.path));
        let pending: Vec<(TextureId, String)> = self
            .project
            .textures()
            .filter(|texture| !self.images.contains_key(texture))
            .filter_map(|texture| {
                let path = self.project.texture_path(texture)?;
                Some((texture, path.to_owned()))
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        for (texture, path) in &pending {
            self.images.insert(
                *texture,
                Imported {
                    path: path.clone(),
                    state: Loaded::Reading,
                },
            );
        }
        let renderer = Arc::clone(&self.renderer);
        cx.spawn_in(window, async move |workspace, cx| {
            for (texture, path) in pending {
                let renderer = Arc::clone(&renderer);
                let reading = path.clone();
                // decoding a photograph is not work for the frame's own thread
                let read = cx
                    .background_spawn(async move { renderer.load_image(Path::new(&reading)) })
                    .await;
                let settled = workspace.update(cx, |workspace, cx| {
                    // the node may have been given another file, or deleted,
                    // while this one was being read
                    if workspace
                        .images
                        .get(&texture)
                        .is_none_or(|held| held.path != path)
                    {
                        return;
                    }
                    let state = match read {
                        Ok(size) => Loaded::Ready(size),
                        Err(error) => {
                            let card = workspace.node_title(NodeId::Texture(texture));
                            workspace.file_error = Some(format!("{card}: {error}"));
                            Loaded::Failed
                        }
                    };
                    workspace.images.insert(texture, Imported { path, state });
                    cx.notify();
                });
                if settled.is_err() {
                    break;
                }
            }
            // the slots that were reading blank now have their pixels
            let _ = cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| workspace.pass_changed(window, cx))
            });
        })
        .detach();
    }

    /// What an Image node's card says it is holding.
    pub(super) fn image_state(&self, texture: TextureId) -> Option<&Loaded> {
        Some(&self.images.get(&texture)?.state)
    }
}

async fn pick(cx: &mut gpui::AsyncWindowContext) -> Result<Option<PathBuf>, String> {
    let chooser = cx
        .update(|_, cx| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import image".into()),
            })
        })
        .map_err(|error| error.to_string())?;
    let paths = chooser
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("Could not choose an image: {error}"))?;
    Ok(paths.and_then(|paths| paths.into_iter().next()))
}
