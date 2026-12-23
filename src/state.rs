//! holds the active graph, shader selection, preview, and project status

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use gpui::{Entity, Pixels, Point, RenderImage, Subscription, Task};
use gpui_component::{input::InputState, slider::SliderState};

use crate::{
    gpu::{Pass, PreviewRenderer},
    graph::{NodeId, Project, ShaderId, UniformId},
    ui::{Link, Menu},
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

/// One Uniform node's live controls, rebuilt whenever its params change.
///
/// Every Uniform node has a set, because the sliders are painted on its card
/// rather than on whichever node the editor is showing.
pub(crate) struct Controls {
    pub(crate) rows: Vec<SliderRow>,
}

/// The highlighted node, and the field its title is typed into.
pub(crate) struct Selection {
    pub(crate) node: NodeId,
    pub(crate) title: Entity<InputState>,
    pub(crate) _subscription: Subscription,
}

/// The one name a card is showing as a field rather than as text. Everything
/// is edited in place, so only one of them is open at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rename {
    Title(NodeId),
    Param(UniformId, usize),
}

pub(crate) struct SliderRow {
    pub(crate) name: Entity<InputState>,
    pub(crate) value: Entity<SliderState>,
    pub(crate) _subscriptions: [Subscription; 2],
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
    pub(crate) selection: Option<Selection>,
    pub(crate) renaming: Option<Rename>,
    pub(crate) controls: BTreeMap<UniformId, Controls>,
    pub(crate) renderer: Arc<PreviewRenderer>,
    pub(crate) clock: Instant,
    pub(crate) frame: Option<Arc<RenderImage>>,
    pub(crate) frame_rate: Option<(f32, f32)>,
    pub(crate) rendering: bool,
    pub(crate) preview_pane: Rc<Cell<(u32, u32)>>,
    // what the next frame renders, read afresh by a running render so a slider
    // does not have to replace the task that would publish it
    pub(crate) preview_passes: Rc<RefCell<Vec<Pass>>>,
    pub(crate) preview_size: (u32, u32),
    pub(crate) readback_bytes: u32,
    pub(crate) diagnostic: Option<String>,
    // the canvas reports where it was painted so drags can work in its space
    pub(crate) canvas_origin: Rc<Cell<Point<Pixels>>>,
    pub(crate) dragged: Option<(NodeId, Point<Pixels>)>,
    // the port a second click wires to, so a shader can be told which of its
    // inputs a frame arrives on
    pub(crate) armed: Option<(NodeId, Link)>,
    pub(crate) zoom: f32,
    pub(crate) menu: Option<Menu>,
    pub(crate) add_menu: bool,
    // the card whose own menu is open, at most one across the canvas
    pub(crate) card_menu: Option<NodeId>,
    pub(crate) panel: PreviewPanel,
    pub(crate) branch: Option<String>,
    pub(crate) preview_task: Option<Task<()>>,
    pub(crate) file_busy: bool,
    pub(crate) file_error: Option<String>,
}
