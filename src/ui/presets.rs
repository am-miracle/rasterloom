//! graphs bundled into the binary so a preset is one click, not a file dialog

use gpui::{Context, Window};

use super::{Workspace, files::FileAction};

pub(super) const PRESETS: &[(&str, &str)] = &[(
    "Animated Plasma",
    include_str!("../../assets/presets/01_animated_plasma.json"),
)];

impl Workspace {
    pub(super) fn load_preset(
        &mut self,
        source: &'static str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        // the same guarded replacement as Open
        self.file_action(FileAction::Preset(source), window, cx);
    }
}
