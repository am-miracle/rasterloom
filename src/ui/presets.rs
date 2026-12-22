//! graphs bundled into the binary so a preset is one click, not a file dialog

use gpui::{Context, Window};

use crate::graph::Project;

use super::Workspace;

pub(super) const PRESETS: &[(&str, &str)] = &[(
    "Animated Plasma",
    include_str!("../../assets/presets/01_animated_plasma.json"),
)];

impl Workspace {
    pub(super) fn load_preset(
        &mut self,
        source: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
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
}
