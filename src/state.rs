//! holds the active graph, shader selection, preview, and project status

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Entity, FocusHandle, Pixels, Point, RenderImage, Subscription, Task};
use gpui_component::{input::InputState, slider::SliderState};

use crate::{
    gpu::{Pass, PreviewRenderer},
    graph::{NodeId, Project, TextureId, UniformId},
    ui::{History, Link, Menu},
};

/// What an Image node's file came back as. Why it failed goes to the banner
/// the workspace carries, which is where the author asked for the file.
pub(crate) enum Loaded {
    Reading,
    Ready((u32, u32)),
    Failed,
}

/// One Image node's file and what reading it came to. Held beside the project
/// rather than in it, so comparing two projects stays the cheap thing the
/// unsaved check and the republish both lean on, see ADR 0013.
pub(crate) struct Imported {
    pub(crate) path: String,
    pub(crate) state: Loaded,
}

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
    pub(crate) pass: NodeId,
    pub(crate) input: Entity<InputState>,
    pub(crate) _subscription: Subscription,
}

pub(crate) struct Workspace {
    pub(crate) project: Project,
    pub(crate) saved_project: Project,
    /// What each edit left behind, so the graph can be walked back.
    pub(crate) history: History,
    /// What holds the keyboard when no text field does, so the graph's own
    /// undo is reachable without taking ⌘Z away from the editor.
    pub(crate) focus: FocusHandle,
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
    /// The pass the diagnostic came from, so the error shows under the source
    /// that failed rather than under whatever the editor has open.
    pub(crate) blamed: Option<NodeId>,
    /// The order the chain was last published in, which is what a failure's
    /// place in that chain is resolved against.
    pub(crate) preview_order: Vec<NodeId>,
    /// What each pass spent on the GPU in the last frame, empty on an adapter
    /// that cannot time one.
    pub(crate) timings: BTreeMap<NodeId, Duration>,
    /// What each Image node's file came back as.
    pub(crate) images: BTreeMap<TextureId, Imported>,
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
