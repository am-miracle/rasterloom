//! holds the active graph, shader selection, preview, and project status

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc, time::Instant};

use gpui::{Entity, Pixels, Point, RenderImage, Subscription, Task};
use gpui_component::input::InputState;

use crate::{
    gpu::PreviewRenderer,
    graph::{Project, ShaderId},
    ui::{Menu, Node},
};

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
    pub(crate) diagnostic: Option<String>,
    // the canvas reports where it was painted so drags can work in its space
    pub(crate) canvas_origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) dragged: Option<(Node, Point<Pixels>)>,
    pub(crate) zoom: f32,
    pub(crate) menu: Option<Menu>,
    pub(crate) properties: bool,
    pub(crate) fit: bool,
    pub(crate) branch: Option<String>,
    pub(crate) preview_task: Option<Task<()>>,
    pub(crate) file_busy: bool,
    pub(crate) file_error: Option<String>,
}
