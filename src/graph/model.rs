//! stores shader drafts, uniform params and the graph's connections

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::topo::{self, Tangle};

pub(super) const VERSION: u32 = 3;
const GRADIENT: &str = r"@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let blue = vec3<f32>(0.18, 0.40, 0.95);
    let amber = vec3<f32>(1.0, 0.64, 0.22);
    let color = mix(blue, amber, uv.x);
    return vec4<f32>(color * (1.0 - 0.45 * uv.y), 1.0);
}
";

pub(crate) type ShaderId = u64;

pub(crate) type UniformId = u64;

pub(crate) type Position = [f32; 2];

// the Params block holds this many f32 slots, see ADR 0007
pub(crate) const PARAMS_MAX: usize = 16;

/// A shader reads the frames of other shaders on slots 1 through this one.
pub(crate) const TEXTURES_MAX: u8 = 4;

/// How many passes one preview may chain, so a graph cannot cost the preview
/// an unbounded number of renders a frame.
pub(crate) const PASSES_MAX: usize = 8;

const OUTPUT_AT: Position = [360.0, 150.0];

// generated padding takes these member names, so a param cannot
pub(crate) const PAD_PREFIX: &str = "_pad";

/// A node on the canvas, and the endpoint of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NodeId {
    Shader(ShaderId),
    Uniform(UniformId),
    Output,
}

impl fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shader(id) => write!(formatter, "shader:{id}"),
            Self::Uniform(id) => write!(formatter, "uniform:{id}"),
            Self::Output => formatter.write_str("output"),
        }
    }
}

impl FromStr for NodeId {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let unknown = || format!("Unknown node \"{text}\"");
        if text == "output" {
            return Ok(Self::Output);
        }
        if let Some(id) = text.strip_prefix("shader:") {
            return id.parse().map(Self::Shader).map_err(|_| unknown());
        }
        if let Some(id) = text.strip_prefix("uniform:") {
            return id.parse().map(Self::Uniform).map_err(|_| unknown());
        }
        // version 1 keyed positions by bare shader id
        text.parse().map(Self::Shader).map_err(|_| unknown())
    }
}

impl Serialize for NodeId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for NodeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

/// One connection, named by where it arrives: `slot` numbers the inputs of
/// `to`. Slot 0 is the one input the Output has and the `Params` block a
/// shader reads; a shader's slots 1 through `TEXTURES_MAX` take the frames of
/// other shaders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Edge {
    from: NodeId,
    to: NodeId,
    #[serde(default)]
    slot: u8,
}

impl Edge {
    fn sink(self) -> (NodeId, u8) {
        (self.to, self.slot)
    }
}

/// One slider's declaration and its current value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Param {
    pub(crate) name: String,
    pub(crate) value: f32,
    pub(crate) min: f32,
    pub(crate) max: f32,
}

/// A Uniform node: the params a connected shader reads at binding 1.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Uniform {
    params: Vec<Param>,
}

impl Uniform {
    fn problem(&self) -> Option<String> {
        if self.params.len() > PARAMS_MAX {
            return Some(format!("holds more than {PARAMS_MAX} params"));
        }
        let mut named = BTreeSet::new();
        for param in &self.params {
            let name = param.name.as_str();
            if !is_identifier(name) {
                return Some(format!("\"{name}\" is not a usable WGSL name"));
            }
            if !named.insert(name) {
                return Some(format!("declares \"{name}\" twice"));
            }
            if !param.value.is_finite() || !param.min.is_finite() || !param.max.is_finite() {
                return Some(format!("gives \"{name}\" a value that is not a number"));
            }
            if param.min >= param.max {
                return Some(format!("gives \"{name}\" an empty range"));
            }
            // a slider steps across the range, which has to be a number too
            if !(param.max - param.min).is_finite() {
                return Some(format!("gives \"{name}\" a range too wide to step"));
            }
            if param.value < param.min || param.value > param.max {
                return Some(format!("puts \"{name}\" outside its own range"));
            }
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Project {
    pub(super) version: u32,
    /// What the author called this graph, shown instead of its file name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    shaders: BTreeMap<ShaderId, String>,
    #[serde(default)]
    uniforms: BTreeMap<UniformId, Uniform>,
    #[serde(default)]
    edges: Vec<Edge>,
    #[serde(default)]
    positions: BTreeMap<NodeId, Position>,
    #[serde(default)]
    titles: BTreeMap<NodeId, String>,
    // version 1 recorded the Output connection and its card here
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<ShaderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_at: Option<Position>,
}

impl Project {
    pub(crate) fn new() -> Self {
        let mut project = Self {
            version: VERSION,
            name: None,
            shaders: BTreeMap::from([(1, GRADIENT.to_owned())]),
            uniforms: BTreeMap::new(),
            edges: Vec::new(),
            positions: BTreeMap::new(),
            titles: BTreeMap::new(),
            output: None,
            output_at: None,
        };
        project.connect(Some(1));
        project
    }

    /// Fold what version 1 stored in its own fields into the graph's edges and
    /// positions, so the rest of the app only ever sees the current shape.
    pub(super) fn upgrade(&mut self) {
        if let Some(shader) = self.output.take() {
            // unfiltered: a dangling connection is for `problem` to report
            self.set_edge((NodeId::Output, 0), Some(NodeId::Shader(shader)));
        }
        if let Some(at) = self.output_at.take() {
            self.positions.entry(NodeId::Output).or_insert(at);
        }
        self.version = VERSION;
    }

    /// The first broken invariant, phrased for the user who opened the file.
    pub(super) fn problem(&self) -> Option<String> {
        for (id, uniform) in &self.uniforms {
            if let Some(problem) = uniform.problem() {
                return Some(format!("Uniform {id} {problem}"));
            }
        }
        let mut sinks = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for edge in &self.edges {
            let Edge { from, to, slot } = *edge;
            if !self.contains(from) || !self.contains(to) {
                return Some(format!("{from} is connected to {to}, which is missing"));
            }
            let slots = match (from, to) {
                (NodeId::Shader(_), NodeId::Output) | (NodeId::Uniform(_), NodeId::Shader(_)) => {
                    0..=0
                }
                // a shader samples another's frame on one of its texture slots
                (NodeId::Shader(source), NodeId::Shader(sink)) if source != sink => {
                    1..=TEXTURES_MAX
                }
                _ => return Some(format!("{from} cannot be connected to {to}")),
            };
            if !slots.contains(&slot) {
                return Some(format!("{to} has no input {slot}"));
            }
            if !sinks.insert(edge.sink()) {
                return Some(format!("two connections feed {to}"));
            }
            // one Params block, so one shader, see ADR 0007
            if matches!(from, NodeId::Uniform(_)) && !sources.insert(from) {
                return Some(format!("{from} feeds more than one shader"));
            }
        }
        // an order to execute the passes in is the last thing a graph needs
        if let Err(tangle) = topo::order(self) {
            return Some(tangle.to_string());
        }
        None
    }

    fn contains(&self, node: NodeId) -> bool {
        match node {
            NodeId::Shader(id) => self.shaders.contains_key(&id),
            NodeId::Uniform(id) => self.uniforms.contains_key(&id),
            NodeId::Output => true,
        }
    }

    fn edge_into(&self, sink: (NodeId, u8)) -> Option<NodeId> {
        self.edges
            .iter()
            .find(|edge| edge.sink() == sink)
            .map(|edge| edge.from)
    }

    fn set_edge(&mut self, sink: (NodeId, u8), from: Option<NodeId>) {
        self.edges.retain(|edge| edge.sink() != sink);
        if let Some(from) = from {
            self.edges.push(Edge {
                from,
                to: sink.0,
                slot: sink.1,
            });
            // one order for one graph, so an untouched project stays equal to
            // the file it was opened from
            self.edges
                .sort_by_key(|edge| (edge.to, edge.slot, edge.from));
        }
    }

    /// The params a shader reads at binding 1, empty unless a Uniform node is
    /// connected to it.
    pub(crate) fn params_for(&self, shader: ShaderId) -> &[Param] {
        self.attached(shader)
            .map_or(&[], |uniform| self.params(uniform))
    }

    pub(crate) fn params(&self, uniform: UniformId) -> &[Param] {
        self.uniforms
            .get(&uniform)
            .map_or(&[], |block| block.params.as_slice())
    }

    pub(crate) fn uniforms(&self) -> impl Iterator<Item = UniformId> + '_ {
        self.uniforms.keys().copied()
    }

    pub(crate) fn add_uniform(&mut self) -> Option<UniformId> {
        let id = self
            .uniforms
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)?;
        self.uniforms.insert(id, Uniform::default());
        Some(id)
    }

    pub(crate) fn remove_uniform(&mut self, uniform: UniformId) {
        self.uniforms.remove(&uniform);
        self.remove_node(NodeId::Uniform(uniform));
    }

    pub(crate) fn attached(&self, shader: ShaderId) -> Option<UniformId> {
        match self.edge_into((NodeId::Shader(shader), 0)) {
            Some(NodeId::Uniform(id)) => Some(id),
            _ => None,
        }
    }

    /// The shader a Uniform node feeds. One block holds binding 1, so a
    /// uniform has at most one of these.
    pub(crate) fn uniform_target(&self, uniform: UniformId) -> Option<ShaderId> {
        self.edges.iter().find_map(|edge| match *edge {
            Edge {
                from: NodeId::Uniform(id),
                to: NodeId::Shader(shader),
                ..
            } if id == uniform => Some(shader),
            _ => None,
        })
    }

    pub(crate) fn attach(&mut self, shader: ShaderId, uniform: Option<UniformId>) {
        let from = uniform
            .filter(|id| self.uniforms.contains_key(id))
            .map(NodeId::Uniform);
        // a uniform feeds one shader, so take it off the one it was feeding
        if let Some(NodeId::Uniform(id)) = from
            && let Some(previous) = self.uniform_target(id)
        {
            self.set_edge((NodeId::Shader(previous), 0), None);
        }
        self.set_edge((NodeId::Shader(shader), 0), from);
    }

    /// The shader whose frame arrives on one of a shader's texture slots.
    pub(crate) fn input(&self, shader: ShaderId, slot: u8) -> Option<ShaderId> {
        match self.edge_into((NodeId::Shader(shader), slot)) {
            Some(NodeId::Shader(id)) if slot != 0 => Some(id),
            _ => None,
        }
    }

    /// Every texture slot of a shader, connected or not, in slot order.
    pub(crate) fn inputs(&self, shader: ShaderId) -> impl Iterator<Item = Option<ShaderId>> + '_ {
        (1..=TEXTURES_MAX).map(move |slot| self.input(shader, slot))
    }

    /// Feed one shader's frame into another's texture slot, or clear the slot.
    ///
    /// Refuses a slot a shader does not have, a shader reading itself, and a
    /// connection that would leave the graph with no order to run in, so a
    /// tangle cannot be built one click at a time.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the canvas wires texture inputs in phase 4")
    )]
    pub(crate) fn set_input(&mut self, shader: ShaderId, slot: u8, from: Option<ShaderId>) -> bool {
        if !(1..=TEXTURES_MAX).contains(&slot) || !self.shaders.contains_key(&shader) {
            return false;
        }
        let source = match from {
            Some(source) => {
                if source == shader
                    || !self.shaders.contains_key(&source)
                    || topo::depends_on(self, source, shader)
                {
                    return false;
                }
                Some(NodeId::Shader(source))
            }
            None => None,
        };
        if self.input(shader, slot) == from {
            return false;
        }
        self.set_edge((NodeId::Shader(shader), slot), source);
        true
    }

    /// The shaders the preview renders, each one before whatever reads it.
    /// Empty when nothing is connected to the Output.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the preview renders the chain in phase 3")
    )]
    pub(crate) fn passes(&self) -> Result<Vec<ShaderId>, Tangle> {
        topo::order(self)
    }

    /// Build a connection `set_input` would refuse, the way a hand-written
    /// file can, so the checks that catch one can be tested.
    #[cfg(test)]
    pub(super) fn force_input(&mut self, shader: ShaderId, slot: u8, from: ShaderId) {
        self.set_edge((NodeId::Shader(shader), slot), Some(NodeId::Shader(from)));
    }

    pub(crate) fn add_param(&mut self, uniform: UniformId) -> bool {
        let Some(block) = self.uniforms.get_mut(&uniform) else {
            return false;
        };
        if block.params.len() >= PARAMS_MAX {
            return false;
        }
        let mut index = 0_usize;
        let name = loop {
            let candidate = format!("p{index}");
            if block.params.iter().all(|param| param.name != candidate) {
                break candidate;
            }
            index += 1;
        };
        block.params.push(Param {
            name,
            value: 0.5,
            min: 0.0,
            max: 1.0,
        });
        true
    }

    pub(crate) fn remove_param(&mut self, uniform: UniformId, slot: usize) {
        if let Some(block) = self.uniforms.get_mut(&uniform)
            && slot < block.params.len()
        {
            block.params.remove(slot);
        }
    }

    #[expect(
        clippy::float_cmp,
        reason = "a slider that lands back on the stored value is not an edit"
    )]
    pub(crate) fn set_param_value(&mut self, uniform: UniformId, slot: usize, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(param) = self
            .uniforms
            .get_mut(&uniform)
            .and_then(|block| block.params.get_mut(slot))
        else {
            return false;
        };
        let value = value.clamp(param.min, param.max);
        if param.value == value {
            return false;
        }
        param.value = value;
        true
    }

    /// Store a new name for a param, unless it would leave the Params block
    /// undeclarable. The caller can tell it was refused by the name it still
    /// reads back.
    pub(crate) fn rename_param(&mut self, uniform: UniformId, slot: usize, name: &str) -> bool {
        let Some(block) = self.uniforms.get_mut(&uniform) else {
            return false;
        };
        let taken = block
            .params
            .iter()
            .enumerate()
            .any(|(index, param)| index != slot && param.name == name);
        if taken || !is_identifier(name) {
            return false;
        }
        let Some(param) = block.params.get_mut(slot) else {
            return false;
        };
        if param.name == name {
            return false;
        }
        name.clone_into(&mut param.name);
        true
    }

    pub(crate) fn connections(&self) -> impl Iterator<Item = (NodeId, NodeId)> + '_ {
        self.edges.iter().map(|edge| (edge.from, edge.to))
    }

    pub(crate) fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The name the author gave this node, if they renamed it. The UI supplies
    /// the fallback, so a node that was never renamed stores nothing.
    pub(crate) fn title(&self, node: NodeId) -> Option<&str> {
        self.titles.get(&node).map(String::as_str)
    }

    pub(crate) fn set_title(&mut self, node: NodeId, title: &str) -> bool {
        let title = title.trim();
        if !self.contains(node) {
            return false;
        }
        // back to the derived name, rather than storing an empty header
        if title.is_empty() {
            return self.titles.remove(&node).is_some();
        }
        if self.titles.get(&node).is_some_and(|stored| stored == title) {
            return false;
        }
        self.titles.insert(node, title.to_owned());
        true
    }

    pub(crate) fn position(&self, node: NodeId) -> Position {
        self.positions
            .get(&node)
            .copied()
            .unwrap_or_else(|| default_position(node))
    }

    pub(crate) fn set_position(&mut self, node: NodeId, at: Position) {
        if self.contains(node) {
            self.positions.insert(node, at);
        }
    }

    pub(crate) fn clear_positions(&mut self) {
        self.positions.clear();
    }

    pub(crate) fn shaders(&self) -> impl Iterator<Item = ShaderId> + '_ {
        self.shaders.keys().copied()
    }

    pub(crate) fn source(&self, id: ShaderId) -> Option<&str> {
        self.shaders.get(&id).map(String::as_str)
    }

    pub(crate) fn set_source(&mut self, id: ShaderId, source: String) -> bool {
        let Some(current) = self.shaders.get_mut(&id) else {
            return false;
        };
        if *current == source {
            return false;
        }
        *current = source;
        true
    }

    pub(crate) fn add_shader(&mut self) -> Option<ShaderId> {
        let id = self
            .shaders
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)?;
        self.shaders.insert(id, GRADIENT.to_owned());
        Some(id)
    }

    pub(crate) fn remove_shader(&mut self, id: ShaderId) {
        self.shaders.remove(&id);
        self.remove_node(NodeId::Shader(id));
    }

    fn remove_node(&mut self, node: NodeId) {
        self.positions.remove(&node);
        self.titles.remove(&node);
        self.edges
            .retain(|edge| edge.from != node && edge.to != node);
    }

    pub(crate) fn output(&self) -> Option<ShaderId> {
        match self.edge_into((NodeId::Output, 0)) {
            Some(NodeId::Shader(id)) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn connect(&mut self, shader: Option<ShaderId>) {
        let from = shader
            .filter(|id| self.shaders.contains_key(id))
            .map(NodeId::Shader);
        self.set_edge((NodeId::Output, 0), from);
    }
}

// stagger new nodes down the canvas until the user drags them
fn default_position(node: NodeId) -> Position {
    let step = |id: u64| f32::from(u8::try_from(id.saturating_sub(1) % 6).unwrap_or(0));
    match node {
        NodeId::Shader(id) => [40.0 + 14.0 * step(id), 40.0 + 104.0 * step(id)],
        NodeId::Uniform(id) => [24.0 + 14.0 * step(id), 320.0 + 92.0 * step(id)],
        NodeId::Output => OUTPUT_AT,
    }
}

fn is_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
        // WGSL reserves a lone underscore and every double-underscore name
        && name != "_"
        && !name.starts_with("__")
        && !name.starts_with(PAD_PREFIX)
        // naga's own list, so every name this accepts is one its parser does:
        // it covers reserved words like `class` as well as the keywords
        && !wgpu::naga::keywords::wgsl::RESERVED.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uniform(params: Vec<Param>) -> Project {
        let mut project = Project::new();
        project.uniforms.insert(1, Uniform { params });
        project.set_edge((NodeId::Shader(1), 0), Some(NodeId::Uniform(1)));
        project
    }

    fn param(name: &str) -> Param {
        Param {
            name: name.to_owned(),
            value: 0.5,
            min: 0.0,
            max: 1.0,
        }
    }

    #[test]
    fn removing_the_connected_shader_leaves_output_disconnected() {
        let mut project = Project::new();
        let output = project.output().unwrap();
        project.remove_shader(output);
        assert!(project.output().is_none());
        assert!(project.source(output).is_none());
    }

    #[test]
    fn removing_a_shader_drops_the_uniform_feeding_it() {
        let mut project = uniform(vec![param("warp")]);
        assert_eq!(project.problem(), None);
        project.remove_shader(1);
        assert_eq!(project.edges, Vec::new());
        assert_eq!(project.problem(), None, "the uniform is now unconnected");
    }

    #[test]
    fn a_params_block_takes_distinct_wgsl_names_in_their_own_range() {
        assert_eq!(uniform(vec![param("warp"), param("gain")]).problem(), None);
        for broken in [
            vec![param("warp"), param("warp")],
            vec![param("let")],
            vec![param("2fast")],
            vec![param("__held")],
            vec![param("class")],
            vec![param("Self")],
            vec![param("_pad1")],
            vec![param("_")],
            vec![param("no-dashes")],
            vec![Param {
                min: 1.0,
                max: 0.0,
                ..param("backwards")
            }],
            vec![Param {
                value: 4.0,
                ..param("above")
            }],
            vec![Param {
                min: f32::NAN,
                ..param("unreal")
            }],
            vec![Param {
                min: -3.0e38,
                max: 3.0e38,
                ..param("unsteppable")
            }],
            (0..=PARAMS_MAX)
                .map(|index| param(&format!("p{index}")))
                .collect(),
        ] {
            let names: Vec<_> = broken.iter().map(|param| param.name.clone()).collect();
            assert!(
                uniform(broken).problem().is_some(),
                "{names:?} should not validate"
            );
        }
    }

    #[test]
    fn a_connection_has_to_make_sense_for_the_nodes_it_joins() {
        let mut dangling = Project::new();
        dangling.set_edge((NodeId::Output, 0), Some(NodeId::Shader(7)));
        assert!(dangling.problem().is_some(), "shader 7 does not exist");

        let mut backwards = Project::new();
        backwards.uniforms.insert(1, Uniform::default());
        backwards.set_edge((NodeId::Output, 0), Some(NodeId::Uniform(1)));
        assert!(backwards.problem().is_some(), "a uniform is not an image");

        let mut shared = uniform(vec![param("warp")]);
        let second = shared.add_shader().unwrap();
        shared.edges.push(Edge {
            from: NodeId::Uniform(1),
            to: NodeId::Shader(second),
            slot: 0,
        });
        assert!(shared.problem().is_some(), "one block feeds one shader");

        let mut doubled = uniform(vec![param("warp")]);
        doubled.uniforms.insert(2, Uniform::default());
        doubled.edges.push(Edge {
            from: NodeId::Uniform(2),
            to: NodeId::Shader(1),
            slot: 0,
        });
        assert!(doubled.problem().is_some(), "binding 1 holds one block");
    }

    #[test]
    fn a_texture_input_only_lands_on_a_slot_a_shader_has() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        assert!(
            project.set_input(second, 1, Some(1)),
            "slot 1 takes a frame"
        );
        assert_eq!(project.input(second, 1), Some(1));
        assert!(project.problem().is_none(), "{:?}", project.problem());

        // slot 0 is the Params block, so a frame cannot arrive there
        assert!(!project.set_input(second, 0, Some(1)));
        assert!(!project.set_input(second, TEXTURES_MAX + 1, Some(1)));
        for slot in [0, TEXTURES_MAX + 1] {
            let mut forced = Project::new();
            let sink = forced.add_shader().unwrap();
            forced.force_input(sink, slot, 1);
            assert!(forced.problem().is_some(), "slot {slot} is not an input");
        }

        let mut itself = Project::new();
        itself.force_input(1, 1, 1);
        assert!(itself.problem().is_some(), "a shader cannot read itself");
    }

    #[test]
    fn clearing_a_texture_slot_leaves_the_others_alone() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        let third = project.add_shader().unwrap();
        assert!(project.set_input(third, 1, Some(1)));
        assert!(project.set_input(third, 2, Some(second)));
        assert!(project.set_input(third, 1, None));
        assert_eq!(project.input(third, 1), None);
        assert_eq!(project.input(third, 2), Some(second));
        // and clearing a slot that is already empty is not a change
        assert!(!project.set_input(third, 1, None));
    }

    #[test]
    fn removing_a_shader_drops_the_frames_it_was_feeding() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        assert!(project.set_input(second, 1, Some(1)));
        project.remove_shader(1);
        assert_eq!(project.input(second, 1), None);
        assert!(project.problem().is_none(), "{:?}", project.problem());
    }

    #[test]
    fn a_uniform_feeds_one_shader_at_a_time() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        let block = project.add_uniform().unwrap();
        project.attach(1, Some(block));
        assert_eq!(project.attached(1), Some(block));

        project.attach(second, Some(block));
        assert_eq!(project.attached(1), None, "it moved rather than forked");
        assert_eq!(project.uniform_target(block), Some(second));
        assert_eq!(project.problem(), None);

        project.remove_uniform(block);
        assert_eq!(project.attached(second), None);
    }

    #[test]
    fn params_are_named_so_the_declaration_stays_valid() {
        let mut project = Project::new();
        let block = project.add_uniform().unwrap();
        let names = |project: &Project| {
            project
                .params(block)
                .iter()
                .map(|param| param.name.clone())
                .collect::<Vec<_>>()
        };
        assert!(project.add_param(block));
        assert!(project.add_param(block));
        assert_eq!(names(&project), ["p0", "p1"]);

        assert!(!project.rename_param(block, 1, "p0"), "already taken");
        assert!(!project.rename_param(block, 1, "fn"), "a WGSL keyword");
        assert!(project.rename_param(block, 1, "gain"));
        project.remove_param(block, 0);
        assert!(project.add_param(block));
        assert_eq!(names(&project), ["gain", "p0"], "a freed name comes back");

        while project.add_param(block) {}
        assert_eq!(project.params(block).len(), PARAMS_MAX);
        assert_eq!(project.problem(), None);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "clamping to a range endpoint lands on it exactly"
    )]
    fn a_param_holds_the_range_its_slider_was_built_from() {
        let mut project = Project::new();
        let block = project.add_uniform().unwrap();
        assert!(project.add_param(block));
        assert!(project.set_param_value(block, 0, 4.0));
        assert_eq!(project.params(block)[0].value, 1.0, "clamped to max");
        assert!(
            !project.set_param_value(block, 0, 2.0),
            "it is already at the top, so this is not an edit"
        );
        assert!(!project.set_param_value(block, 1, 0.5), "no second param");
        // a slider on a hand-widened range can hand back a value that is not one
        assert!(!project.set_param_value(block, 0, f32::NAN));
        assert!(project.params(block)[0].value.is_finite());
    }

    #[test]
    fn a_renamed_node_keeps_its_title_until_it_is_cleared() {
        let mut project = Project::new();
        let shader = NodeId::Shader(1);
        let block = project.add_uniform().unwrap();
        assert_eq!(project.title(shader), None, "the UI derives it instead");

        assert!(project.set_title(shader, "  Plasma Generator  "));
        assert_eq!(project.title(shader), Some("Plasma Generator"));
        assert!(!project.set_title(shader, "Plasma Generator"), "no change");
        assert!(project.set_title(shader, "   "), "blank gives it back");
        assert_eq!(project.title(shader), None);
        assert!(!project.set_title(NodeId::Shader(9), "ghost"), "no node 9");

        assert!(project.set_title(NodeId::Uniform(block), "Plasma Controls"));
        project.remove_uniform(block);
        assert_eq!(project.title(NodeId::Uniform(block)), None);
    }

    #[test]
    fn a_project_that_could_not_be_reopened_is_not_written() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        let mut project = uniform(vec![param("warp")]);
        project.save(&path).unwrap();

        // only a hand-edited file or a later bug reaches this state, but it
        // must not land on top of work that still opens
        project.uniforms.get_mut(&1).unwrap().params[0].value = f32::NAN;
        assert!(project.save(&path).is_err());
        assert!(Project::open(&path).is_ok(), "the good copy is still there");
    }

    #[test]
    fn a_node_id_survives_the_name_it_is_stored_under() {
        for node in [NodeId::Shader(3), NodeId::Uniform(12), NodeId::Output] {
            assert_eq!(node.to_string().parse(), Ok(node));
        }
        assert_eq!("7".parse(), Ok(NodeId::Shader(7)), "a version 1 key");
        assert!("shader:x".parse::<NodeId>().is_err());
        assert!("sampler:1".parse::<NodeId>().is_err());
    }
}
