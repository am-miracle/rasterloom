//! the undo stack: what the project looked like before each edit

use std::time::{Duration, Instant};

use gpui::{Context, Window};

use crate::{
    graph::{ComputeId, NodeId, Project, UniformId},
    state::Workspace,
};

/// Undoes the last change to the graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, gpui::Action)]
#[action(namespace = rasterloom)]
pub(crate) struct Undo;

/// Redoes the last undone change to the graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, gpui::Action)]
#[action(namespace = rasterloom)]
pub(crate) struct Redo;

/// Where the graph's own undo is bound, which is everywhere a text field is
/// not: `gpui-component` already undoes typing inside one, and that is what
/// ⌘Z should still do there.
pub(crate) const KEY_CONTEXT: &str = "Workspace";
pub(crate) const BINDING_CONTEXT: &str = "Workspace && !Input";

/// How many edits back the stack reaches. Each entry is a whole project,
/// sources included, so the bound is memory rather than taste.
const DEPTH: usize = 64;
/// How long a run of the same kind of edit keeps folding into one entry.
const COALESCE: Duration = Duration::from_millis(600);

/// What kind of change was made, so a run of the same kind folds into one
/// entry. Two edits of different kinds never fold, however close together.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edit {
    /// A node, an edge or the layout: the shape of the graph rather than the
    /// contents of one card.
    Structure,
    Source(NodeId),
    Title(NodeId),
    ParamName(UniformId, usize),
    ParamValue(UniformId, usize),
    Elements(ComputeId),
    Position(NodeId),
}

impl Edit {
    /// Whether a run of this kind folds into one entry. A dragged card or a
    /// typed word is one change to undo; a second added node is its own.
    fn folds(self) -> bool {
        !matches!(self, Self::Structure)
    }
}

/// The projects an undo walks back through.
///
/// Edits are recorded after the fact rather than before: `held` is the project
/// as the last recorded edit left it, and the next edit pushes that before
/// taking its place. One call at the end of a handler then covers it, and a
/// mutation the model refused records nothing, because nothing changed.
pub(crate) struct History {
    held: Project,
    done: Vec<Project>,
    undone: Vec<Project>,
    last: Option<(Edit, Instant)>,
}

impl History {
    pub(crate) fn new(project: &Project) -> Self {
        Self {
            held: project.clone(),
            done: Vec::new(),
            undone: Vec::new(),
            last: None,
        }
    }

    /// Start over around a project that replaced the last one wholesale, so an
    /// Open cannot be undone back into the graph it replaced.
    pub(crate) fn reset(&mut self, project: &Project) {
        *self = Self::new(project);
    }

    fn record(&mut self, now: &Project, edit: Edit, at: Instant) {
        if *now == self.held {
            return;
        }
        let folds = self.last.is_some_and(|(last, when)| {
            last == edit && edit.folds() && at.duration_since(when) <= COALESCE
        });
        if folds {
            self.held = now.clone();
        } else {
            self.done
                .push(std::mem::replace(&mut self.held, now.clone()));
            if self.done.len() > DEPTH {
                self.done.remove(0);
            }
            // the branch that was undone away from is no longer reachable
            self.undone.clear();
        }
        self.last = Some((edit, at));
    }

    fn undo(&mut self) -> Option<Project> {
        let previous = self.done.pop()?;
        self.undone
            .push(std::mem::replace(&mut self.held, previous.clone()));
        self.last = None;
        Some(previous)
    }

    fn redo(&mut self) -> Option<Project> {
        let next = self.undone.pop()?;
        self.done
            .push(std::mem::replace(&mut self.held, next.clone()));
        self.last = None;
        Some(next)
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
}

impl Workspace {
    /// Note the edit just made, so it can be walked back.
    pub(super) fn record(&mut self, edit: Edit) {
        self.history.record(&self.project, edit, Instant::now());
    }

    pub(super) fn undo(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(project) = (!self.file_busy).then(|| self.history.undo()).flatten() {
            self.restore(project, window, cx);
        }
    }

    pub(super) fn redo(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(project) = (!self.file_busy).then(|| self.history.redo()).flatten() {
            self.restore(project, window, cx);
        }
    }

    /// Put the workspace back around a project the history handed over.
    ///
    /// The fields and half-made wires held for the graph on screen are about
    /// its nodes, whatever ids the restored one gives to its own, so they go
    /// the same way they do when a file replaces the graph.
    fn restore(&mut self, project: Project, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.project = project;
        self.forget_nodes();
        // the editor keeps the pass it had open where the restored graph still
        // has it, since an undone source edit is still that pass's own
        let pass = self
            .editor
            .as_ref()
            .map(|editor| editor.pass)
            .filter(|pass| self.project.pass_source(*pass).is_some())
            .or_else(|| self.next_pass());
        self.select_pass(pass, window, cx);
        // a restored graph may name a file this workspace has not read, or
        // stop naming one it has
        self.read_images(window, cx);
        self.republish(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project one edit on from the last, so a record has something to hold.
    fn renamed(project: &Project, title: &str) -> Project {
        let mut next = project.clone();
        next.set_title(NodeId::Output, title);
        next
    }

    /// Which action ⌘Z reaches with a given context stack, through gpui's own
    /// keymap rather than through a guess about how it resolves one.
    fn bound(stack: &[&str]) -> Option<&'static str> {
        let mut keymap = gpui::Keymap::default();
        keymap.add_bindings([
            // what gpui-component binds for a text field
            gpui::KeyBinding::new("cmd-z", gpui_component::input::Undo, Some("Input")),
            gpui::KeyBinding::new("cmd-z", Undo, Some(BINDING_CONTEXT)),
        ]);
        let stroke = [gpui::Keystroke::parse("cmd-z").expect("a valid keystroke")];
        let contexts: Vec<_> = stack
            .iter()
            .map(|name| gpui::KeyContext::parse(name).expect("a valid context"))
            .collect();
        let (bindings, _) = keymap.bindings_for_input(&stroke, &contexts);
        let action = bindings.first()?.action();
        if action.as_any().is::<Undo>() {
            Some("graph")
        } else {
            Some("text")
        }
    }

    // ⌘Z is the one chord both undos want, and gpui hands a binding with no
    // context the deepest match of all, so the graph's own has to be scoped
    // out of a field rather than left global
    #[test]
    fn the_graphs_undo_stays_out_of_a_text_field() {
        assert_eq!(bound(&[KEY_CONTEXT]), Some("graph"));
        assert_eq!(bound(&[KEY_CONTEXT, "Input"]), Some("text"));
        assert_eq!(
            bound(&[KEY_CONTEXT, "Root", "Input"]),
            Some("text"),
            "however deep the field sits"
        );
        // which is why the workspace holds the keyboard from the moment the
        // window opens: a scoped binding needs a stack to be scoped against
        assert_eq!(bound(&[]), None, "nothing focused, nothing to match");
    }

    #[test]
    fn a_run_of_one_kind_of_edit_undoes_in_one_step() {
        let start = Project::new();
        let mut history = History::new(&start);
        let at = Instant::now();
        let typed = Edit::Title(NodeId::Output);
        for (step, title) in ["a", "ab", "abc"].into_iter().enumerate() {
            let step = u32::try_from(step).unwrap_or(0);
            history.record(
                &renamed(&start, title),
                typed,
                at + Duration::from_millis(u64::from(step) * 100),
            );
        }
        assert_eq!(history.undo().as_ref(), Some(&start), "one step back");
        assert!(!history.can_undo());
    }

    #[test]
    fn a_run_that_paused_is_two_steps() {
        let start = Project::new();
        let mut history = History::new(&start);
        let at = Instant::now();
        let typed = Edit::Title(NodeId::Output);
        history.record(&renamed(&start, "a"), typed, at);
        history.record(&renamed(&start, "ab"), typed, at + COALESCE * 2);
        assert_eq!(
            history.undo().as_ref(),
            Some(&renamed(&start, "a")),
            "the pause ended the run"
        );
        assert!(history.can_undo(), "the first keystroke is its own entry");
    }

    // two clicks on Add Node are two nodes to undo, however fast they came
    #[test]
    fn a_structural_edit_never_folds_into_the_one_before_it() {
        let start = Project::new();
        let mut history = History::new(&start);
        let at = Instant::now();
        let mut project = Project::new();
        for step in 0..3_u32 {
            project.add_shader().unwrap();
            history.record(&project, Edit::Structure, at + Duration::from_millis(1));
            assert!(history.can_undo(), "{step}");
        }
        for _ in 0..3 {
            assert!(history.undo().is_some());
        }
        assert!(!history.can_undo());
    }

    #[test]
    fn a_change_that_changed_nothing_is_not_an_edit() {
        let start = Project::new();
        let mut history = History::new(&start);
        history.record(&start, Edit::Structure, Instant::now());
        assert!(!history.can_undo());
    }

    #[test]
    fn undo_and_redo_walk_the_same_line() {
        let start = Project::new();
        let mut history = History::new(&start);
        let one = renamed(&start, "one");
        let two = renamed(&one, "two");
        history.record(&one, Edit::Structure, Instant::now());
        history.record(&two, Edit::Structure, Instant::now());
        assert_eq!(history.undo().as_ref(), Some(&one));
        assert_eq!(history.undo().as_ref(), Some(&start));
        assert_eq!(history.redo().as_ref(), Some(&one));
        assert_eq!(history.redo().as_ref(), Some(&two));
        assert!(!history.can_redo());
    }

    // the branch an undo stepped off is gone once the graph moves on
    #[test]
    fn an_edit_after_an_undo_drops_what_was_undone() {
        let start = Project::new();
        let mut history = History::new(&start);
        history.record(&renamed(&start, "one"), Edit::Structure, Instant::now());
        assert!(history.undo().is_some());
        assert!(history.can_redo());
        history.record(&renamed(&start, "two"), Edit::Structure, Instant::now());
        assert!(!history.can_redo());
    }

    #[test]
    fn the_stack_keeps_the_newest_edits_and_no_more() {
        let start = Project::new();
        let mut history = History::new(&start);
        let mut project = Project::new();
        for step in 0..DEPTH + 8 {
            project.set_title(NodeId::Output, &format!("step {step}"));
            history.record(&project, Edit::Structure, Instant::now());
        }
        assert_eq!(history.done.len(), DEPTH);
        for _ in 0..DEPTH {
            assert!(history.undo().is_some());
        }
        assert!(!history.can_undo(), "the oldest edits were dropped");
    }

    #[test]
    fn a_reset_leaves_nothing_to_walk_back_into() {
        let start = Project::new();
        let mut history = History::new(&start);
        history.record(&renamed(&start, "one"), Edit::Structure, Instant::now());
        history.reset(&start);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }
}
