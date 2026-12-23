//! orders multipass graphs for execution and rejects cycles

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use super::model::{NodeId, PASSES_MAX, Project, ShaderId};

/// Why a graph has no order to run in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tangle {
    /// The shader a loop was found at, following texture inputs.
    Cycle(ShaderId),
    /// The chain the Output asks for is longer than a preview may render.
    TooDeep,
}

impl fmt::Display for Tangle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Cycle(shader) => write!(
                formatter,
                "{} reads its own frame back through the graph",
                NodeId::Shader(shader)
            ),
            Self::TooDeep => write!(
                formatter,
                "the Output asks for more than {PASSES_MAX} passes"
            ),
        }
    }
}

/// How far a shader has been walked, so a second visit can tell a diamond from
/// a loop: a shader met again while its own inputs are still open is a loop.
enum Mark {
    Open,
    Done,
}

/// The shaders the Output depends on, each one before whatever reads it.
///
/// Walks inputs depth first from the connected shader, so a graph is ordered by
/// what the preview will actually render: a shader no chain reaches costs
/// nothing. Iterative, because the depth is only bounded once the walk is done.
pub(super) fn order(project: &Project) -> Result<Vec<ShaderId>, Tangle> {
    let Some(last) = project.output() else {
        return Ok(Vec::new());
    };
    let mut marks: BTreeMap<ShaderId, Mark> = BTreeMap::new();
    let mut order = Vec::new();
    // the flag says the shader's own inputs have been pushed already
    let mut pending = vec![(last, false)];
    while let Some((shader, walked)) = pending.pop() {
        if walked {
            if order.len() >= PASSES_MAX {
                return Err(Tangle::TooDeep);
            }
            marks.insert(shader, Mark::Done);
            order.push(shader);
            continue;
        }
        match marks.get(&shader) {
            Some(Mark::Done) => continue,
            Some(Mark::Open) => return Err(Tangle::Cycle(shader)),
            None => {}
        }
        marks.insert(shader, Mark::Open);
        pending.push((shader, true));
        pending.extend(project.inputs(shader).flatten().map(|input| (input, false)));
    }
    Ok(order)
}

/// Whether a shader reads another's frame, directly or through the chain.
///
/// A connection into `on` from `shader` would close a loop exactly when this
/// holds, which is what keeps `Project::set_input` from building one.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "reached through `Project::set_input`, wired in phase 4"
    )
)]
pub(super) fn depends_on(project: &Project, shader: ShaderId, on: ShaderId) -> bool {
    if shader == on {
        return true;
    }
    let mut seen = BTreeSet::new();
    let mut pending = vec![shader];
    while let Some(shader) = pending.pop() {
        if !seen.insert(shader) {
            continue;
        }
        for input in project.inputs(shader).flatten() {
            if input == on {
                return true;
            }
            pending.push(input);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project of chained shaders: `wiring` lists each shader's inputs, and
    /// the last shader is the one the Output reads.
    fn chain(wiring: &[&[ShaderId]]) -> Project {
        let mut project = Project::new();
        // `Project::new` already holds shader 1
        while project.shaders().count() < wiring.len() {
            project.add_shader().unwrap();
        }
        let last = project.shaders().last().unwrap();
        project.connect(Some(last));
        for (shader, inputs) in (1..).zip(wiring) {
            for (slot, input) in (1..).zip(*inputs) {
                assert!(
                    project.set_input(shader, slot, Some(*input)),
                    "shader:{shader} slot {slot} from shader:{input}"
                );
            }
        }
        project
    }

    #[test]
    fn a_chain_runs_from_the_shader_that_reads_nothing() {
        // 3 reads 2, 2 reads 1
        let project = chain(&[&[], &[1], &[2]]);
        assert_eq!(project.passes(), Ok(vec![1, 2, 3]));
    }

    #[test]
    fn a_shader_two_passes_read_is_rendered_once_and_first() {
        // 4 reads 2 and 3, both of which read 1
        let project = chain(&[&[], &[1], &[1], &[2, 3]]);
        let order = project.passes().unwrap();
        assert_eq!(order.len(), 4, "{order:?} renders a shared input twice");
        assert_eq!(order[0], 1, "{order:?} does not start at the shared input");
        assert_eq!(order[3], 4, "{order:?} does not end at the Output's shader");
        let at = |shader| order.iter().position(|id| *id == shader).unwrap();
        assert!(at(2) < at(3) || at(3) < at(2));
        assert!(at(2) < at(4) && at(3) < at(4));
    }

    #[test]
    fn a_shader_no_chain_reaches_is_not_a_pass() {
        let mut project = chain(&[&[], &[1]]);
        project.add_shader().unwrap();
        assert_eq!(project.passes(), Ok(vec![1, 2]), "an orphan was rendered");
    }

    #[test]
    fn a_graph_with_nothing_connected_has_no_passes() {
        let mut project = Project::new();
        project.connect(None);
        assert_eq!(project.passes(), Ok(Vec::new()));
    }

    // a hand-written file can hold what the canvas refuses to build
    #[test]
    fn a_loop_is_reported_rather_than_followed() {
        let mut project = chain(&[&[], &[1]]);
        assert!(
            !project.set_input(1, 1, Some(2)),
            "the canvas closed a loop"
        );
        project.force_input(1, 1, 2);
        assert!(matches!(project.passes(), Err(Tangle::Cycle(_))));
        assert!(project.problem().is_some(), "a loop was saved");
    }

    #[test]
    fn a_shader_reading_itself_is_a_loop() {
        let mut project = chain(&[&[]]);
        assert!(!project.set_input(1, 1, Some(1)));
        assert!(depends_on(&project, 1, 1));
    }

    #[test]
    fn a_chain_longer_than_the_preview_renders_is_refused() {
        let wiring: Vec<Vec<ShaderId>> = (0..=PASSES_MAX)
            .map(|index| match u64::try_from(index).unwrap() {
                0 => Vec::new(),
                id => vec![id],
            })
            .collect();
        let borrowed: Vec<&[ShaderId]> = wiring.iter().map(Vec::as_slice).collect();
        let project = chain(&borrowed);
        assert_eq!(project.passes(), Err(Tangle::TooDeep));
    }

    #[test]
    fn the_longest_chain_the_preview_renders_is_allowed() {
        let wiring: Vec<Vec<ShaderId>> = (0..PASSES_MAX)
            .map(|index| match u64::try_from(index).unwrap() {
                0 => Vec::new(),
                id => vec![id],
            })
            .collect();
        let borrowed: Vec<&[ShaderId]> = wiring.iter().map(Vec::as_slice).collect();
        let project = chain(&borrowed);
        assert_eq!(project.passes().map(|order| order.len()), Ok(PASSES_MAX));
    }
}
