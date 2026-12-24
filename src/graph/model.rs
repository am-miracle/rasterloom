//! stores shader drafts, uniform params and the graph's connections

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::topo::{self, Tangle};

pub(super) const VERSION: u32 = 5;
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

pub(crate) type ComputeId = u64;

pub(crate) type TextureId = u64;

pub(crate) type Position = [f32; 2];

// the Params block holds this many f32 slots, see ADR 0007
pub(crate) const PARAMS_MAX: usize = 16;

/// A shader reads the frames of other shaders on slots 1 through this one.
pub(crate) const TEXTURES_MAX: u8 = 4;

/// How many passes one preview may chain, so a graph cannot cost the preview
/// an unbounded number of renders a frame.
pub(crate) const PASSES_MAX: usize = 8;

/// The slot a compute pass's buffer arrives on, past the texture slots.
pub(crate) const BUFFER_SLOT: u8 = TEXTURES_MAX + 1;

/// How many values a compute pass's buffer may hold. Four bytes each, so the
/// largest is four megabytes, and the dispatch that fills it is bounded.
pub(crate) const ELEMENTS_MAX: u32 = 1 << 20;

const ELEMENTS_DEFAULT: u32 = 4096;

const COMPUTE: &str = r"@group(2) @binding(0) var<storage, read_write> values: array<f32>;

@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&values);
    if (id.x >= count) {
        return;
    }
    let at = f32(id.x) / f32(count);
    values[id.x] = fract(sin(at * 97.0) * 43758.5453);
}
";

const OUTPUT_AT: Position = [360.0, 150.0];

// generated padding takes these member names, so a param cannot
pub(crate) const PAD_PREFIX: &str = "_pad";

/// A node on the canvas, and the endpoint of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NodeId {
    Shader(ShaderId),
    Uniform(UniformId),
    Compute(ComputeId),
    Texture(TextureId),
    Output,
}

impl fmt::Display for NodeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shader(id) => write!(formatter, "shader:{id}"),
            Self::Uniform(id) => write!(formatter, "uniform:{id}"),
            Self::Compute(id) => write!(formatter, "compute:{id}"),
            Self::Texture(id) => write!(formatter, "texture:{id}"),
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
        if let Some(id) = text.strip_prefix("compute:") {
            return id.parse().map(Self::Compute).map_err(|_| unknown());
        }
        if let Some(id) = text.strip_prefix("texture:") {
            return id.parse().map(Self::Texture).map_err(|_| unknown());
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

/// A Compute node: WGSL that fills a storage buffer, and how many values that
/// buffer holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Compute {
    source: String,
    elements: u32,
}

impl Compute {
    fn problem(&self) -> Option<String> {
        if self.elements == 0 {
            return Some("fills a buffer with no values in it".to_owned());
        }
        if self.elements > ELEMENTS_MAX {
            return Some(format!("asks for more than {ELEMENTS_MAX} values"));
        }
        None
    }
}

/// An Image node: a file on disk whose pixels arrive on a shader's texture
/// slot. The path is what is saved; the pixels are decoded and cached outside
/// the project
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Texture {
    /// Where the file is, relative to the project file where it can be. A node
    /// the author has not chosen a file for yet holds nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<String>,
}

/// What arrives on a shader's texture slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    /// Another pass's rendered frame.
    Pass(ShaderId),
    /// An imported image.
    Image(TextureId),
}

impl Frame {
    /// The pass behind this frame, if a pass is what draws it. An image is
    /// already pixels, so it is no pass and orders nothing.
    pub(crate) fn pass(self) -> Option<ShaderId> {
        match self {
            Self::Pass(shader) => Some(shader),
            Self::Image(_) => None,
        }
    }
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
    computes: BTreeMap<ComputeId, Compute>,
    #[serde(default)]
    textures: BTreeMap<TextureId, Texture>,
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
            computes: BTreeMap::new(),
            textures: BTreeMap::new(),
            edges: Vec::new(),
            positions: BTreeMap::new(),
            titles: BTreeMap::new(),
            output: None,
            output_at: None,
        };
        project.connect(Some(1));
        project
    }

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
        for (id, compute) in &self.computes {
            if let Some(problem) = compute.problem() {
                return Some(format!("Compute {id} {problem}"));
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
                // the Output shows a rendered frame, or a buffer coloured in
                (NodeId::Shader(_) | NodeId::Compute(_), NodeId::Output)
                // and both kinds of pass read the same Params block
                | (NodeId::Uniform(_), NodeId::Shader(_) | NodeId::Compute(_)) => 0..=0,
                // a shader samples another's frame on one of its texture slots
                (NodeId::Shader(source), NodeId::Shader(sink)) if source != sink => {
                    1..=TEXTURES_MAX
                }
                // an imported image arrives on the same slots, already drawn
                (NodeId::Texture(_), NodeId::Shader(_)) => 1..=TEXTURES_MAX,
                // a buffer arrives past them, as a buffer and not a frame
                (NodeId::Compute(_), NodeId::Shader(_)) => BUFFER_SLOT..=BUFFER_SLOT,
                _ => return Some(format!("{from} cannot be connected to {to}")),
            };
            if !slots.contains(&slot) {
                return Some(format!("{to} has no input {slot}"));
            }
            if !sinks.insert(edge.sink()) {
                return Some(format!("two connections feed {to}"));
            }
            if matches!(from, NodeId::Uniform(_)) && !sources.insert(from) {
                return Some(format!("{from} feeds more than one pass"));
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
            NodeId::Compute(id) => self.computes.contains_key(&id),
            NodeId::Texture(id) => self.textures.contains_key(&id),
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

    /// The params a pass reads at binding 1, empty unless a Uniform node is
    /// connected to it.
    pub(crate) fn params_for(&self, pass: NodeId) -> &[Param] {
        self.attached(pass)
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

    /// The Uniform node feeding a pass, whether it renders or computes.
    pub(crate) fn attached(&self, pass: NodeId) -> Option<UniformId> {
        match self.edge_into((pass, 0)) {
            Some(NodeId::Uniform(id)) if matches!(pass, NodeId::Shader(_) | NodeId::Compute(_)) => {
                Some(id)
            }
            _ => None,
        }
    }

    /// The pass a Uniform node feeds. One block holds binding 1, so a uniform
    /// has at most one of these.
    pub(crate) fn uniform_target(&self, uniform: UniformId) -> Option<NodeId> {
        self.edges.iter().find_map(|edge| match *edge {
            Edge {
                from: NodeId::Uniform(id),
                to: pass @ (NodeId::Shader(_) | NodeId::Compute(_)),
                ..
            } if id == uniform => Some(pass),
            _ => None,
        })
    }

    pub(crate) fn attach(&mut self, pass: NodeId, uniform: Option<UniformId>) {
        if !matches!(pass, NodeId::Shader(_) | NodeId::Compute(_)) || !self.contains(pass) {
            return;
        }
        let from = uniform
            .filter(|id| self.uniforms.contains_key(id))
            .map(NodeId::Uniform);
        // a uniform feeds one pass, so take it off the one it was feeding
        if let Some(NodeId::Uniform(id)) = from
            && let Some(previous) = self.uniform_target(id)
        {
            self.set_edge((previous, 0), None);
        }
        self.set_edge((pass, 0), from);
    }

    /// What arrives on one of a shader's texture slots: another pass's frame,
    /// or an imported image.
    pub(crate) fn input(&self, shader: ShaderId, slot: u8) -> Option<Frame> {
        if !(1..=TEXTURES_MAX).contains(&slot) {
            return None;
        }
        match self.edge_into((NodeId::Shader(shader), slot)) {
            Some(NodeId::Shader(id)) => Some(Frame::Pass(id)),
            Some(NodeId::Texture(id)) => Some(Frame::Image(id)),
            _ => None,
        }
    }

    /// Every texture slot of a shader, connected or not, in slot order.
    pub(crate) fn inputs(&self, shader: ShaderId) -> impl Iterator<Item = Option<Frame>> + '_ {
        (1..=TEXTURES_MAX).map(move |slot| self.input(shader, slot))
    }

    /// Feed one shader's frame into another's texture slot, or clear the slot
    pub(crate) fn set_input(&mut self, shader: ShaderId, slot: u8, from: Option<Frame>) -> bool {
        if !(1..=TEXTURES_MAX).contains(&slot) || !self.shaders.contains_key(&shader) {
            return false;
        }
        let source = match from {
            Some(Frame::Pass(source)) => {
                if source == shader
                    || !self.shaders.contains_key(&source)
                    || topo::depends_on(self, source, shader)
                {
                    return false;
                }
                Some(NodeId::Shader(source))
            }
            // an image draws nothing, so it can close no loop
            Some(Frame::Image(texture)) if self.textures.contains_key(&texture) => {
                Some(NodeId::Texture(texture))
            }
            Some(Frame::Image(_)) => return false,
            None => None,
        };
        if self.input(shader, slot) == from {
            return false;
        }
        self.set_edge((NodeId::Shader(shader), slot), source);
        true
    }

    /// The shaders the preview renders, each one before whatever reads it.
    pub(crate) fn passes(&self) -> Result<Vec<NodeId>, Tangle> {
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

    /// Every connection, with the slot it arrives on, so the canvas can draw a
    /// wire to the row the author sees it arrive on.
    pub(crate) fn connections(&self) -> impl Iterator<Item = (NodeId, NodeId, u8)> + '_ {
        self.edges
            .iter()
            .map(|edge| (edge.from, edge.to, edge.slot))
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

    /// What the Output is showing: a shader's frame, or a compute pass's
    /// buffer coloured in.
    pub(crate) fn output_node(&self) -> Option<NodeId> {
        self.edge_into((NodeId::Output, 0))
    }

    /// The shader the Output shows, if a shader is what it is showing. The app
    /// itself reads `output_node`, since a compute pass may be there instead.
    #[cfg(test)]
    pub(crate) fn output(&self) -> Option<ShaderId> {
        match self.output_node()? {
            NodeId::Shader(id) => Some(id),
            NodeId::Uniform(_) | NodeId::Compute(_) | NodeId::Texture(_) | NodeId::Output => None,
        }
    }

    pub(crate) fn connect(&mut self, shader: Option<ShaderId>) {
        self.connect_node(shader.map(NodeId::Shader));
    }

    pub(crate) fn connect_node(&mut self, pass: Option<NodeId>) {
        let from = pass.filter(|node| {
            matches!(node, NodeId::Shader(_) | NodeId::Compute(_)) && self.contains(*node)
        });
        self.set_edge((NodeId::Output, 0), from);
    }

    pub(crate) fn computes(&self) -> impl Iterator<Item = ComputeId> + '_ {
        self.computes.keys().copied()
    }

    pub(crate) fn add_compute(&mut self) -> Option<ComputeId> {
        let id = self
            .computes
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)?;
        self.computes.insert(
            id,
            Compute {
                source: COMPUTE.to_owned(),
                elements: ELEMENTS_DEFAULT,
            },
        );
        Some(id)
    }

    pub(crate) fn remove_compute(&mut self, compute: ComputeId) {
        self.computes.remove(&compute);
        self.remove_node(NodeId::Compute(compute));
    }

    pub(crate) fn compute_source(&self, compute: ComputeId) -> Option<&str> {
        self.computes.get(&compute).map(|pass| pass.source.as_str())
    }

    pub(crate) fn set_compute_source(&mut self, compute: ComputeId, source: String) -> bool {
        let Some(pass) = self.computes.get_mut(&compute) else {
            return false;
        };
        if pass.source == source {
            return false;
        }
        pass.source = source;
        true
    }

    /// How many values a compute pass's buffer holds, which is also what its
    /// dispatch covers.
    pub(crate) fn elements(&self, compute: ComputeId) -> u32 {
        self.computes
            .get(&compute)
            .map_or(ELEMENTS_DEFAULT, |pass| pass.elements)
    }

    pub(crate) fn set_elements(&mut self, compute: ComputeId, elements: u32) -> bool {
        let Some(pass) = self.computes.get_mut(&compute) else {
            return false;
        };
        let elements = elements.clamp(1, ELEMENTS_MAX);
        if pass.elements == elements {
            return false;
        }
        pass.elements = elements;
        true
    }

    /// The WGSL a pass runs, whether it renders or computes.
    pub(crate) fn pass_source(&self, pass: NodeId) -> Option<&str> {
        match pass {
            NodeId::Shader(shader) => self.source(shader),
            NodeId::Compute(compute) => self.compute_source(compute),
            NodeId::Uniform(_) | NodeId::Texture(_) | NodeId::Output => None,
        }
    }

    pub(crate) fn set_pass_source(&mut self, pass: NodeId, source: String) -> bool {
        match pass {
            NodeId::Shader(shader) => self.set_source(shader, source),
            NodeId::Compute(compute) => self.set_compute_source(compute, source),
            NodeId::Uniform(_) | NodeId::Texture(_) | NodeId::Output => false,
        }
    }

    pub(crate) fn textures(&self) -> impl Iterator<Item = TextureId> + '_ {
        self.textures.keys().copied()
    }

    pub(crate) fn add_texture(&mut self) -> Option<TextureId> {
        let id = self
            .textures
            .keys()
            .next_back()
            .copied()
            .unwrap_or(0)
            .checked_add(1)?;
        self.textures.insert(id, Texture::default());
        Some(id)
    }

    pub(crate) fn remove_texture(&mut self, texture: TextureId) {
        self.textures.remove(&texture);
        self.remove_node(NodeId::Texture(texture));
    }

    /// The file an Image node reads, as the project stores it.
    pub(crate) fn texture_path(&self, texture: TextureId) -> Option<&str> {
        self.textures.get(&texture)?.path.as_deref()
    }

    pub(crate) fn set_texture_path(&mut self, texture: TextureId, path: Option<String>) -> bool {
        let Some(node) = self.textures.get_mut(&texture) else {
            return false;
        };
        let path = path.filter(|path| !path.is_empty());
        if node.path == path {
            return false;
        }
        node.path = path;
        true
    }

    /// Every file the graph's Image nodes read, so what was decoded for a file
    /// no node names any more can be let go.
    pub(crate) fn texture_paths(&self) -> impl Iterator<Item = &str> + '_ {
        self.textures
            .values()
            .filter_map(|node| node.path.as_deref())
    }

    /// Every Image node's path, to be rewritten between the form a file
    /// stores and the form the running app resolves, see `io`.
    pub(super) fn texture_paths_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.textures
            .values_mut()
            .filter_map(|node| node.path.as_mut())
    }

    /// The compute pass whose buffer a shader reads.
    pub(crate) fn buffer(&self, shader: ShaderId) -> Option<ComputeId> {
        match self.edge_into((NodeId::Shader(shader), BUFFER_SLOT)) {
            Some(NodeId::Compute(id)) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn set_buffer(&mut self, shader: ShaderId, from: Option<ComputeId>) -> bool {
        if !self.shaders.contains_key(&shader) || self.buffer(shader) == from {
            return false;
        }
        let source = match from {
            Some(compute) if self.computes.contains_key(&compute) => Some(NodeId::Compute(compute)),
            Some(_) => return false,
            None => None,
        };
        self.set_edge((NodeId::Shader(shader), BUFFER_SLOT), source);
        true
    }
}

// stagger new nodes down the canvas until the user drags them
fn default_position(node: NodeId) -> Position {
    let step = |id: u64| f32::from(u8::try_from(id.saturating_sub(1) % 6).unwrap_or(0));
    match node {
        NodeId::Shader(id) => [40.0 + 14.0 * step(id), 40.0 + 104.0 * step(id)],
        NodeId::Uniform(id) => [24.0 + 14.0 * step(id), 320.0 + 92.0 * step(id)],
        NodeId::Compute(id) => [180.0 + 14.0 * step(id), 200.0 + 96.0 * step(id)],
        NodeId::Texture(id) => [200.0 + 14.0 * step(id), 400.0 + 92.0 * step(id)],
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
            project.set_input(second, 1, Some(Frame::Pass(1))),
            "slot 1 takes a frame"
        );
        assert_eq!(project.input(second, 1), Some(Frame::Pass(1)));
        assert!(project.problem().is_none(), "{:?}", project.problem());

        // slot 0 is the Params block, so a frame cannot arrive there
        assert!(!project.set_input(second, 0, Some(Frame::Pass(1))));
        assert!(!project.set_input(second, TEXTURES_MAX + 1, Some(Frame::Pass(1))));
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

    // an image is pixels already, so it arrives on a slot like a frame but
    // orders nothing and can close no loop
    #[test]
    fn an_image_lands_on_a_texture_slot_without_becoming_a_pass() {
        let mut project = Project::new();
        let image = project.add_texture().unwrap();
        assert!(project.set_input(1, 1, Some(Frame::Image(image))));
        assert_eq!(project.input(1, 1), Some(Frame::Image(image)));
        assert!(project.problem().is_none(), "{:?}", project.problem());
        assert_eq!(
            project.passes(),
            Ok(vec![NodeId::Shader(1)]),
            "an image is not a pass of its own"
        );

        // and only onto a slot a shader has, like any other frame
        assert!(!project.set_input(1, 0, Some(Frame::Image(image))));
        assert!(!project.set_input(1, TEXTURES_MAX + 1, Some(Frame::Image(image))));
        // a node that is not there feeds nothing
        assert!(!project.set_input(1, 2, Some(Frame::Image(image + 1))));
    }

    #[test]
    fn an_image_node_keeps_the_file_it_was_given() {
        let mut project = Project::new();
        let image = project.add_texture().unwrap();
        assert_eq!(project.texture_path(image), None, "a new node holds none");
        assert!(project.set_texture_path(image, Some("/tmp/noise.png".to_owned())));
        assert!(
            !project.set_texture_path(image, Some("/tmp/noise.png".to_owned())),
            "the same file again is not a change"
        );
        assert_eq!(project.texture_path(image), Some("/tmp/noise.png"));
        assert_eq!(
            project.texture_paths().collect::<Vec<_>>(),
            vec!["/tmp/noise.png"]
        );

        // deleting the node takes the slot it fed with it
        assert!(project.set_input(1, 1, Some(Frame::Image(image))));
        project.remove_texture(image);
        assert_eq!(project.input(1, 1), None);
        assert_eq!(project.texture_paths().count(), 0);
    }

    // an Image node reads nothing, so it takes no Params block either
    #[test]
    fn an_image_node_is_no_pass_to_attach_a_uniform_to() {
        let mut project = Project::new();
        let image = project.add_texture().unwrap();
        let block = project.add_uniform().unwrap();
        project.attach(NodeId::Texture(image), Some(block));
        assert_eq!(project.attached(NodeId::Texture(image)), None);
        assert_eq!(project.uniform_target(block), None);
    }

    #[test]
    fn clearing_a_texture_slot_leaves_the_others_alone() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        let third = project.add_shader().unwrap();
        assert!(project.set_input(third, 1, Some(Frame::Pass(1))));
        assert!(project.set_input(third, 2, Some(Frame::Pass(second))));
        assert!(project.set_input(third, 1, None));
        assert_eq!(project.input(third, 1), None);
        assert_eq!(project.input(third, 2), Some(Frame::Pass(second)));
        // and clearing a slot that is already empty is not a change
        assert!(!project.set_input(third, 1, None));
    }

    #[test]
    fn removing_a_shader_drops_the_frames_it_was_feeding() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        assert!(project.set_input(second, 1, Some(Frame::Pass(1))));
        project.remove_shader(1);
        assert_eq!(project.input(second, 1), None);
        assert!(project.problem().is_none(), "{:?}", project.problem());
    }

    #[test]
    fn a_uniform_feeds_one_shader_at_a_time() {
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        let block = project.add_uniform().unwrap();
        let first = NodeId::Shader(1);
        let next = NodeId::Shader(second);
        project.attach(first, Some(block));
        assert_eq!(project.attached(first), Some(block));

        project.attach(next, Some(block));
        assert_eq!(project.attached(first), None, "it moved rather than forked");
        assert_eq!(project.uniform_target(block), Some(next));
        assert_eq!(project.problem(), None);

        project.remove_uniform(block);
        assert_eq!(project.attached(next), None);
    }

    #[test]
    fn a_compute_pass_feeds_a_shader_only_on_the_buffer_slot() {
        let mut project = Project::new();
        let compute = project.add_compute().unwrap();
        assert!(project.set_buffer(1, Some(compute)));
        assert_eq!(project.buffer(1), Some(compute));
        assert_eq!(project.problem(), None);
        assert_eq!(
            project.passes(),
            Ok(vec![NodeId::Compute(compute), NodeId::Shader(1)])
        );

        // a buffer is not a frame, so it never lands on a texture slot
        project.set_edge((NodeId::Shader(1), 1), Some(NodeId::Compute(compute)));
        assert!(project.problem().is_some(), "a buffer arrived as a frame");
    }

    #[test]
    fn a_compute_pass_takes_a_uniform_and_may_feed_the_output() {
        let mut project = Project::new();
        let compute = project.add_compute().unwrap();
        let block = project.add_uniform().unwrap();
        let pass = NodeId::Compute(compute);
        project.attach(pass, Some(block));
        assert_eq!(project.attached(pass), Some(block));

        project.connect_node(Some(pass));
        assert_eq!(project.output_node(), Some(pass));
        assert_eq!(project.output(), None, "the Output shows no shader's frame");
        assert_eq!(project.problem(), None);
        assert_eq!(project.passes(), Ok(vec![pass]));

        project.remove_compute(compute);
        assert_eq!(project.output_node(), None);
        assert_eq!(project.uniform_target(block), None);
        assert_eq!(project.problem(), None);
    }

    #[test]
    fn a_compute_pass_fills_a_buffer_the_preview_can_hold() {
        let mut project = Project::new();
        let compute = project.add_compute().unwrap();
        assert!(project.set_elements(compute, 0), "clamped up from nothing");
        assert_eq!(project.elements(compute), 1);
        assert!(project.set_elements(compute, ELEMENTS_MAX * 2));
        assert_eq!(project.elements(compute), ELEMENTS_MAX);
        assert_eq!(project.problem(), None);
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
