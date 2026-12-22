//! holds the active graph, shader selection, preview, and project status

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Instant};

use gpui::{Entity, Pixels, Point, RenderImage, Subscription, Task};
use gpui_component::input::InputState;

use crate::{
    gpu::PreviewRenderer,
    graph::{Project, ShaderId},
    ui::{Menu, Node},
};

/// The Live Preview pane's own toggles, kept together so the workspace
/// does not accumulate loose flags.
#[derive(Default)]
pub(crate) struct PreviewPanel {
    pub(crate) visible: bool,
    pub(crate) properties: bool,
    pub(crate) target_menu: bool,
    pub(crate) scale: Scale,
}

/// How the rendered frame is sized inside the pane.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Scale {
    #[default]
    Fit,
    Actual,
}

pub(crate) struct Editor {
    pub(crate) shader: ShaderId,
    pub(crate) input: Entity<InputState>,
    pub(crate) _subscription: Subscription,
}

pub(crate) struct Workspace {
    pub(crate) project: Project,
    pub(crate) saved_project: Project,
    pub(crate) path: Option<PathBuf>,
    pub(crate) editor: Option<Editor>,
    pub(crate) renderer: Arc<PreviewRenderer>,
    pub(crate) clock: Instant,
    pub(crate) frame: Option<Arc<RenderImage>>,
    pub(crate) frame_rate: Option<(f32, f32)>,
    pub(crate) preview_pane: Rc<Cell<(u32, u32)>>,
    pub(crate) preview_size: (u32, u32),
    pub(crate) readback_bytes: u32,
    pub(crate) diagnostic: Option<String>,
    // the canvas reports where it was painted so drags can work in its space
    pub(crate) canvas_origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) dragged: Option<(Node, Point<Pixels>)>,
    pub(crate) zoom: f32,
    pub(crate) menu: Option<Menu>,
    pub(crate) panel: PreviewPanel,
    pub(crate) branch: Option<String>,
    pub(crate) preview_task: Option<Task<()>>,
    pub(crate) file_busy: bool,
    pub(crate) file_error: Option<String>,
}
