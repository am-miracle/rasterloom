//! holds the active graph, shader selection, preview, and project status

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use gpui::{Entity, Pixels, Point, RenderImage, Subscription, Task};
use gpui_component::{input::InputState, slider::SliderState};

use crate::{
    gpu::PreviewRenderer,
    graph::{NodeId, Param, Project, ShaderId, UniformId},
    ui::Menu,
};

/// The Live Preview pane's own toggles.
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

/// The inspector's slider rows, rebuilt whenever the params they edit change.
pub(crate) struct Sliders {
    pub(crate) uniform: UniformId,
    pub(crate) title: Entity<InputState>,
    pub(crate) rows: Vec<SliderRow>,
    pub(crate) _title_subscription: Subscription,
}

pub(crate) struct SliderRow {
    pub(crate) name: Entity<InputState>,
    pub(crate) value: Entity<SliderState>,
    pub(crate) _subscriptions: [Subscription; 2],
}

pub(crate) struct Editor {
    pub(crate) shader: ShaderId,
    pub(crate) input: Entity<InputState>,
    pub(crate) title: Entity<InputState>,
    pub(crate) _subscriptions: [Subscription; 2],
}

pub(crate) struct Workspace {
    pub(crate) project: Project,
    pub(crate) saved_project: Project,
    pub(crate) path: Option<PathBuf>,
    pub(crate) editor: Option<Editor>,
    pub(crate) sliders: Option<Sliders>,
    pub(crate) renderer: Arc<PreviewRenderer>,
    pub(crate) clock: Instant,
    pub(crate) frame: Option<Arc<RenderImage>>,
    pub(crate) frame_rate: Option<(f32, f32)>,
    pub(crate) rendering: bool,
    pub(crate) preview_pane: Rc<Cell<(u32, u32)>>,
    // the values the next frame renders with, read afresh by a running render
    pub(crate) preview_params: Rc<RefCell<Vec<Param>>>,
    pub(crate) preview_size: (u32, u32),
    pub(crate) readback_bytes: u32,
    pub(crate) diagnostic: Option<String>,
    // the canvas reports where it was painted so drags can work in its space
    pub(crate) canvas_origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) dragged: Option<(NodeId, Point<Pixels>)>,
    pub(crate) zoom: f32,
    pub(crate) menu: Option<Menu>,
    pub(crate) add_menu: bool,
    pub(crate) panel: PreviewPanel,
    pub(crate) branch: Option<String>,
    pub(crate) preview_task: Option<Task<()>>,
    pub(crate) file_busy: bool,
    pub(crate) file_error: Option<String>,
}
