//! The attribute graph: driver and driven attributes joined through math and remap nodes.
//!
//! A graph is a set of [`GraphNode`]s and [`GraphLink`]s from an output of one node to an input of
//! another. **Driver** nodes read an attribute of an object, **Number** and **Time** nodes give a
//! value, **Distance** gives how far apart two objects are, **Math**, **Function**, **Clamp**,
//! **Remap** and **Condition** nodes combine values, and **Driven** nodes write one attribute.
//!
//! The graph does not evaluate itself: [`AttrGraph::compile`] turns the chain into each driven
//! node into one formula of the expression language ([`modelcraft_anim::expr`]) over
//! `@<id>.<path>`, `time` and `frame`, and the engine keeps an expression constraint per driven
//! node in step with it. So a graph is ordered with every other constraint, its cycles through
//! attributes are found and reported by the same solve, its work is capped by the same cap, and
//! it is solved only when what it reads changes.
//!
//! Everything is bounded: [`MAX_NODES`] nodes, [`MAX_LINKS`] links, each input fed by at most one
//! link, no loops among the nodes themselves (refused when linking, cut when loading), and a
//! compiled formula no longer than the expression language reads.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use modelcraft_anim::expr::{Expr, MAX_SOURCE};
use serde::{Deserialize, Serialize};

use crate::{ObjectId, attr};

/// Most nodes in one graph.
pub const MAX_NODES: usize = 256;
/// Most links in one graph.
pub const MAX_LINKS: usize = 1024;
/// Prefix of the name of the constraint a driven node keeps: `Node graph <node id>`.
pub const CONSTRAINT_PREFIX: &str = "Node graph ";
/// Largest number a Number node or a parameter holds.
const MAX_VALUE: f64 = 1.0e9;

/// What a math node does with its two inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MathOp {
    #[default]
    Add,
    Subtract,
    Multiply,
    Divide,
    Minimum,
    Maximum,
    Power,
}

impl MathOp {
    pub const ALL: [MathOp; 7] = [MathOp::Add, MathOp::Subtract, MathOp::Multiply, MathOp::Divide, MathOp::Minimum, MathOp::Maximum, MathOp::Power];
}

/// What a vector math node makes of its two vectors (`a` and `b`, three inputs each).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VecOp {
    #[default]
    Add,
    Subtract,
    /// The vector at right angles to both.
    Cross,
    /// `a` times the number in `b`'s first input.
    Scale,
    /// `a` at length one (zero stays zero).
    Normalize,
}

impl VecOp {
    pub const ALL: [VecOp; 5] = [VecOp::Add, VecOp::Subtract, VecOp::Cross, VecOp::Scale, VecOp::Normalize];
}

/// What a vector measure node makes of its vectors: one number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    #[default]
    Length,
    Dot,
}

impl Measure {
    pub const ALL: [Measure; 2] = [Measure::Length, Measure::Dot];
}

/// How a condition node compares its first two inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    #[default]
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    Equal,
    NotEqual,
}

impl Compare {
    pub const ALL: [Compare; 6] = [Compare::Less, Compare::LessOrEqual, Compare::Greater, Compare::GreaterOrEqual, Compare::Equal, Compare::NotEqual];
    fn symbol(self) -> &'static str {
        match self {
            Compare::Less => " < ",
            Compare::LessOrEqual => " <= ",
            Compare::Greater => " > ",
            Compare::GreaterOrEqual => " >= ",
            Compare::Equal => " == ",
            Compare::NotEqual => " != ",
        }
    }
}

/// What a function node does with its input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Func {
    #[default]
    Negate,
    Absolute,
    Sine,
    Cosine,
    SquareRoot,
    Floor,
    Round,
    Sign,
    /// Radians to degrees.
    Degrees,
    /// Degrees to radians.
    Radians,
}

impl Func {
    pub const ALL: [Func; 10] =
        [Func::Negate, Func::Absolute, Func::Sine, Func::Cosine, Func::SquareRoot, Func::Floor, Func::Round, Func::Sign, Func::Degrees, Func::Radians];
    fn name(self) -> &'static str {
        match self {
            Func::Negate => "-",
            Func::Absolute => "abs",
            Func::Sine => "sin",
            Func::Cosine => "cos",
            Func::SquareRoot => "sqrt",
            Func::Floor => "floor",
            Func::Round => "round",
            Func::Sign => "sign",
            Func::Degrees => "deg",
            Func::Radians => "rad",
        }
    }
}

/// One node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeKind {
    /// Reads `path` of `object`.
    Driver {
        #[serde(default)]
        object: Option<ObjectId>,
        #[serde(default)]
        path: String,
    },
    /// Writes its input into `path` of `object`.
    Driven {
        #[serde(default)]
        object: Option<ObjectId>,
        #[serde(default)]
        path: String,
    },
    /// `a op b`; an input with no link uses its number.
    Math {
        #[serde(default)]
        op: MathOp,
        #[serde(default)]
        a: f64,
        #[serde(default)]
        b: f64,
    },
    /// Maps `in_min..in_max` onto `out_min..out_max`, clamped to the ends when `clamp` is on.
    Remap {
        #[serde(default)]
        in_min: f64,
        #[serde(default = "one")]
        in_max: f64,
        #[serde(default)]
        out_min: f64,
        #[serde(default = "one")]
        out_max: f64,
        #[serde(default = "yes")]
        clamp: bool,
    },
    /// `then_value` where `a compare b` holds, `else_value` where it does not; an input with no
    /// link uses its number.
    Condition {
        #[serde(default)]
        compare: Compare,
        #[serde(default)]
        a: f64,
        #[serde(default)]
        b: f64,
        #[serde(default = "one")]
        then_value: f64,
        #[serde(default)]
        else_value: f64,
    },
    /// Its input kept between `min` and `max`.
    Clamp {
        #[serde(default)]
        min: f64,
        #[serde(default = "one")]
        max: f64,
    },
    /// A function of its input.
    Function {
        #[serde(default)]
        func: Func,
    },
    /// How far apart two objects are: the length of the difference of their positions (each in
    /// its parent's space).
    Distance {
        #[serde(default)]
        a: Option<ObjectId>,
        #[serde(default)]
        b: Option<ObjectId>,
    },
    /// A constant.
    Number {
        #[serde(default)]
        value: f64,
    },
    /// The time in seconds, or the frame.
    Time {
        #[serde(default)]
        frame: bool,
    },
    /// Reads the three parts of a vector attribute (`translate`, `rotate`, `scale`, a colour, a
    /// vector user attribute) of `object`: outputs X, Y and Z.
    ReadVector {
        #[serde(default)]
        object: Option<ObjectId>,
        #[serde(default)]
        path: String,
    },
    /// A vector from two: inputs `a` X, Y, Z then `b` X, Y, Z (their numbers where not linked);
    /// outputs X, Y and Z.
    VectorMath {
        #[serde(default)]
        op: VecOp,
        #[serde(default)]
        a: [f64; 3],
        #[serde(default)]
        b: [f64; 3],
    },
    /// A number from one or two vectors (inputs as for vector math): the length of `a`, or the
    /// dot product of `a` and `b`.
    VectorMeasure {
        #[serde(default)]
        op: Measure,
        #[serde(default)]
        a: [f64; 3],
        #[serde(default)]
        b: [f64; 3],
    },
}

fn one() -> f64 {
    1.0
}
fn yes() -> bool {
    true
}

/// The kinds a graph can add, by id.
pub const KINDS: &[&str] =
    &["driver", "driven", "math", "remap", "condition", "clamp", "function", "distance", "number", "time", "read_vector", "vector_math", "vector_measure"];

impl NodeKind {
    pub fn default_of(kind: &str) -> Option<NodeKind> {
        Some(match kind {
            "driver" => NodeKind::Driver { object: None, path: "translate.x".into() },
            "driven" => NodeKind::Driven { object: None, path: "translate.x".into() },
            "math" => NodeKind::Math { op: MathOp::Multiply, a: 0.0, b: 1.0 },
            "remap" => NodeKind::Remap { in_min: 0.0, in_max: 1.0, out_min: 0.0, out_max: 1.0, clamp: true },
            "condition" => NodeKind::Condition { compare: Compare::Less, a: 0.0, b: 0.0, then_value: 1.0, else_value: 0.0 },
            "clamp" => NodeKind::Clamp { min: 0.0, max: 1.0 },
            "function" => NodeKind::Function { func: Func::Negate },
            "distance" => NodeKind::Distance { a: None, b: None },
            "number" => NodeKind::Number { value: 1.0 },
            "time" => NodeKind::Time { frame: false },
            "read_vector" => NodeKind::ReadVector { object: None, path: "translate".into() },
            "vector_math" => NodeKind::VectorMath { op: VecOp::Add, a: [0.0; 3], b: [0.0; 3] },
            "vector_measure" => NodeKind::VectorMeasure { op: Measure::Length, a: [0.0; 3], b: [0.0; 3] },
            _ => return None,
        })
    }

    pub fn id(&self) -> &'static str {
        match self {
            NodeKind::Driver { .. } => "driver",
            NodeKind::Driven { .. } => "driven",
            NodeKind::Math { .. } => "math",
            NodeKind::Remap { .. } => "remap",
            NodeKind::Condition { .. } => "condition",
            NodeKind::Clamp { .. } => "clamp",
            NodeKind::Function { .. } => "function",
            NodeKind::Distance { .. } => "distance",
            NodeKind::Number { .. } => "number",
            NodeKind::Time { .. } => "time",
            NodeKind::ReadVector { .. } => "read_vector",
            NodeKind::VectorMath { .. } => "vector_math",
            NodeKind::VectorMeasure { .. } => "vector_measure",
        }
    }

    /// How many inputs and outputs the node has.
    pub fn ports(&self) -> (usize, usize) {
        match self {
            NodeKind::Driver { .. } | NodeKind::Number { .. } | NodeKind::Time { .. } | NodeKind::Distance { .. } => (0, 1),
            NodeKind::Driven { .. } => (1, 0),
            NodeKind::Math { .. } => (2, 1),
            NodeKind::Remap { .. } | NodeKind::Clamp { .. } | NodeKind::Function { .. } => (1, 1),
            NodeKind::Condition { .. } => (4, 1),
            NodeKind::ReadVector { .. } => (0, 3),
            NodeKind::VectorMath { .. } => (6, 3),
            NodeKind::VectorMeasure { .. } => (6, 1),
        }
    }

    fn sanitize(&mut self) {
        let num = |v: &mut f64| *v = if v.is_finite() { v.clamp(-MAX_VALUE, MAX_VALUE) } else { 0.0 };
        match self {
            NodeKind::Driver { path, .. } | NodeKind::Driven { path, .. } | NodeKind::ReadVector { path, .. } => {
                if path.len() > attr::MAX_PATH || !path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
                    path.clear();
                }
            }
            NodeKind::Math { a, b, .. } => {
                num(a);
                num(b);
            }
            NodeKind::Remap { in_min, in_max, out_min, out_max, .. } => {
                for v in [in_min, in_max, out_min, out_max] {
                    num(v);
                }
            }
            NodeKind::Number { value } => num(value),
            NodeKind::Condition { a, b, then_value, else_value, .. } => {
                for v in [a, b, then_value, else_value] {
                    num(v);
                }
            }
            NodeKind::Clamp { min, max } => {
                num(min);
                num(max);
            }
            NodeKind::VectorMath { a, b, .. } | NodeKind::VectorMeasure { a, b, .. } => {
                for v in a.iter_mut().chain(b.iter_mut()) {
                    num(v);
                }
            }
            NodeKind::Time { .. } | NodeKind::Function { .. } | NodeKind::Distance { .. } => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: u64,
    #[serde(flatten)]
    pub kind: NodeKind,
    /// Its header's colour in the editor: 0 for none, 1 to 8 for a swatch. Layout only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub colour: u8,
    /// Shrunk to its header in the editor. Layout only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
    /// Muted: the node passes its input through unchanged (for each output, the input of the same
    /// number, or 0 when there is none); a muted driven node drives nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Where the node sits in the editor, in canvas units (layout only; `None` lets the editor
    /// place it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<[f32; 2]>,
}

fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// The number an unlinked input `k` of a node reads (its own setting, or 0).
fn own_number(kind: &NodeKind, k: usize) -> f64 {
    match (kind, k) {
        (NodeKind::Math { a, .. }, 0) | (NodeKind::Condition { a, .. }, 0) => *a,
        (NodeKind::Math { b, .. }, 1) | (NodeKind::Condition { b, .. }, 1) => *b,
        (NodeKind::Condition { then_value, .. }, 2) => *then_value,
        (NodeKind::Condition { else_value, .. }, 3) => *else_value,
        (NodeKind::VectorMath { a, b, .. } | NodeKind::VectorMeasure { a, b, .. }, k) => a.iter().chain(b.iter()).nth(k).copied().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// The points the wire into input `input` of `to` passes through in the editor (layout only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reroute {
    pub to: u64,
    pub input: usize,
    pub points: Vec<[f32; 2]>,
}

/// A text box on the editor's canvas, as material graphs keep them.
pub use modelcraft_matgraph::layout::Note;
use modelcraft_matgraph::layout::{MAX_NOTES, MAX_REROUTE_POINTS, SWATCHES};

/// A canvas point that is a number, held to the canvas's range.
fn canvas_point(p: [f32; 2]) -> Option<[f32; 2]> {
    let m = modelcraft_matgraph::MAX_POS;
    p.iter().all(|v| v.is_finite()).then(|| [p[0].clamp(-m, m), p[1].clamp(-m, m)])
}

/// A link from output `output` of `from` to input `input` of `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GraphLink {
    pub from: u64,
    #[serde(default)]
    pub output: usize,
    pub to: u64,
    #[serde(default)]
    pub input: usize,
}

/// Why a graph edit was refused.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphError(pub String);

fn refuse<T>(m: impl Into<String>) -> Result<T, GraphError> {
    Err(GraphError(m.into()))
}

/// The attribute graph of a scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AttrGraph {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<GraphNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<GraphLink>,
    #[serde(default)]
    next_id: u64,
    /// Groups of nodes in the editor (layout only): each node in at most one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<NodeGroup>,
    /// Text boxes on the editor's canvas (layout only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// Points wires pass through in the editor, per linked input (layout only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reroutes: Vec<Reroute>,
}

/// A named group of nodes in the node editor, shown as a frame or collapsed to one box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeGroup {
    pub id: u64,
    pub title: String,
    pub nodes: Vec<u64>,
    #[serde(default)]
    pub collapsed: bool,
}

/// Most groups in a graph.
pub const MAX_GROUPS: usize = 64;

impl AttrGraph {
    /// Put `ids` in a new group called `title` (out of any group they were in). Returns its id.
    pub fn group(&mut self, ids: &[u64], title: &str) -> Result<u64, GraphError> {
        let ids: Vec<u64> = ids.iter().copied().filter(|i| self.node(*i).is_some()).collect();
        if ids.is_empty() {
            return refuse("no nodes to group");
        }
        for g in &mut self.groups {
            g.nodes.retain(|n| !ids.contains(n));
        }
        self.groups.retain(|g| !g.nodes.is_empty());
        if self.groups.len() >= MAX_GROUPS {
            return refuse(format!("a graph holds at most {MAX_GROUPS} groups"));
        }
        let id = self.groups.iter().map(|g| g.id).max().map_or(1, |m| m.saturating_add(1));
        self.groups.push(NodeGroup { id, title: title.chars().take(64).collect(), nodes: ids, collapsed: false });
        Ok(id)
    }

    /// Dissolve a group; its nodes stay.
    pub fn ungroup(&mut self, id: u64) -> Result<(), GraphError> {
        let before = self.groups.len();
        self.groups.retain(|g| g.id != id);
        if self.groups.len() == before { refuse(format!("no group {id}")) } else { Ok(()) }
    }

    /// Collapse a group or open it, or give it a new title.
    pub fn set_group(&mut self, id: u64, collapsed: Option<bool>, title: Option<&str>) -> Result<(), GraphError> {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == id) else { return refuse(format!("no group {id}")) };
        if let Some(c) = collapsed {
            g.collapsed = c;
        }
        if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
            g.title = t.chars().take(64).collect();
        }
        Ok(())
    }

    /// Groups with members that exist, each node in one group, short titles, unique ids.
    fn tidy_groups(&mut self) {
        let live: BTreeSet<u64> = self.nodes.iter().map(|n| n.id).collect();
        let mut taken = BTreeSet::new();
        let mut ids = BTreeSet::new();
        self.groups.truncate(MAX_GROUPS);
        for g in &mut self.groups {
            g.nodes.retain(|n| live.contains(n) && taken.insert(*n));
            g.title = g.title.chars().take(64).collect();
        }
        self.groups.retain(|g| !g.nodes.is_empty() && ids.insert(g.id));
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.links.is_empty()
    }

    pub fn node(&self, id: u64) -> Option<&GraphNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The id the next [`AttrGraph::add`] gives, so one step can add a node and link it.
    pub fn next_node_id(&self) -> u64 {
        self.next_id.max(self.nodes.iter().map(|n| n.id).max().unwrap_or(0)).saturating_add(1)
    }

    /// Add a node; its id is assigned here.
    pub fn add(&mut self, mut kind: NodeKind) -> Result<u64, GraphError> {
        if self.nodes.len() >= MAX_NODES {
            return refuse(format!("a graph holds at most {MAX_NODES} nodes"));
        }
        kind.sanitize();
        self.next_id = self.next_id.max(self.nodes.iter().map(|n| n.id).max().unwrap_or(0)).saturating_add(1);
        let id = self.next_id;
        self.nodes.push(GraphNode { id, kind, colour: 0, collapsed: false, muted: false, pos: None });
        Ok(id)
    }

    /// Remove a node and its links.
    pub fn remove(&mut self, id: u64) -> Result<(), GraphError> {
        let Some(i) = self.nodes.iter().position(|n| n.id == id) else { return refuse(format!("no node {id}")) };
        self.nodes.remove(i);
        self.links.retain(|l| l.from != id && l.to != id);
        self.tidy_groups();
        self.tidy_layout();
        Ok(())
    }

    /// Replace a node's settings; its kind must stay the same (the ports would change).
    pub fn set(&mut self, id: u64, mut kind: NodeKind) -> Result<(), GraphError> {
        let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) else { return refuse(format!("no node {id}")) };
        if n.kind.id() != kind.id() {
            return refuse("a node keeps its kind; add a new node instead");
        }
        kind.sanitize();
        n.kind = kind;
        Ok(())
    }

    /// Whether `l` may be made: both ends exist, the ports exist, and it would not close a loop.
    pub fn check_link(&self, l: &GraphLink) -> Result<(), GraphError> {
        let (Some(from), Some(to)) = (self.node(l.from), self.node(l.to)) else { return refuse("both nodes must exist") };
        if l.output >= from.kind.ports().1 || l.input >= to.kind.ports().0 {
            return refuse("no such port");
        }
        if l.from == l.to || self.reaches(l.to, l.from) {
            return refuse("that link would make a loop");
        }
        Ok(())
    }

    /// Link `l`, replacing any link into the same input.
    pub fn link(&mut self, l: GraphLink) -> Result<(), GraphError> {
        self.check_link(&l)?;
        let before = self.links.iter().find(|x| x.to == l.to && x.input == l.input).copied();
        self.links.retain(|x| !(x.to == l.to && x.input == l.input));
        if self.links.len() >= MAX_LINKS {
            return refuse(format!("a graph holds at most {MAX_LINKS} links"));
        }
        self.links.push(l);
        // A wire that now comes from elsewhere loses its reroute points.
        if before.is_some_and(|b| b != l) {
            self.reroutes.retain(|r| !(r.to == l.to && r.input == l.input));
        }
        Ok(())
    }

    /// Add `nodes` and the `links` between them (`(from, output, to, input)`, indices into
    /// `nodes`) all at once: either everything is added or nothing is. Returns the new ids in
    /// the order of `nodes`. Used to paste and duplicate nodes as one step.
    pub fn paste(&mut self, nodes: &[NodeKind], links: &[(usize, usize, usize, usize)]) -> Result<Vec<u64>, GraphError> {
        if self.nodes.len().saturating_add(nodes.len()) > MAX_NODES {
            return refuse(format!("a graph holds at most {MAX_NODES} nodes"));
        }
        if self.links.len().saturating_add(links.len()) > MAX_LINKS {
            return refuse(format!("a graph holds at most {MAX_LINKS} links"));
        }
        let mut g = self.clone();
        let mut ids = Vec::with_capacity(nodes.len());
        for k in nodes {
            ids.push(g.add(k.clone())?);
        }
        for &(from, output, to, input) in links {
            let (Some(&from), Some(&to)) = (ids.get(from), ids.get(to)) else { return refuse("a pasted link names a node that is not pasted") };
            g.link(GraphLink { from, output, to, input })?;
        }
        *self = g;
        Ok(ids)
    }

    pub fn unlink(&mut self, to: u64, input: usize) -> Result<(), GraphError> {
        let before = self.links.len();
        self.links.retain(|x| !(x.to == to && x.input == input));
        if self.links.len() == before {
            return refuse("that input has no link");
        }
        self.tidy_layout();
        Ok(())
    }

    /// Mute a node or turn it back on. This changes what the graph computes.
    pub fn set_mute(&mut self, id: u64, muted: bool) -> Result<(), GraphError> {
        let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) else { return refuse(format!("no node {id}")) };
        n.muted = muted;
        Ok(())
    }

    /// Put nodes where they sit in the editor (layout only). Every id must exist.
    pub fn place(&mut self, places: &[(u64, [f32; 2])]) -> Result<(), GraphError> {
        if let Some((id, _)) = places.iter().find(|(id, _)| self.node(*id).is_none()) {
            return refuse(format!("no node {id}"));
        }
        for (id, p) in places {
            if let Some(n) = self.nodes.iter_mut().find(|n| n.id == *id) {
                n.pos = canvas_point(*p);
            }
        }
        Ok(())
    }

    /// Give a node a header colour (0 for none) and collapse or open it.
    pub fn set_look(&mut self, id: u64, colour: Option<u8>, collapsed: Option<bool>) -> Result<(), GraphError> {
        let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) else { return refuse(format!("no node {id}")) };
        if let Some(c) = colour {
            n.colour = c.min(SWATCHES);
        }
        if let Some(c) = collapsed {
            n.collapsed = c;
        }
        Ok(())
    }

    /// Add a note (`id` 0) or replace the one with its id. Returns its id.
    pub fn set_note(&mut self, mut note: Note) -> Result<u32, GraphError> {
        if let Some(old) = self.notes.iter_mut().find(|n| n.id == note.id && note.id != 0) {
            *old = note.sanitized();
            return Ok(old.id);
        }
        if self.notes.len() >= MAX_NOTES {
            return refuse(format!("a graph holds at most {MAX_NOTES} notes"));
        }
        note.id = self.notes.iter().map(|n| n.id).max().map_or(1, |m| m.saturating_add(1));
        let id = note.id;
        self.notes.push(note.sanitized());
        Ok(id)
    }

    pub fn remove_note(&mut self, id: u32) -> Result<(), GraphError> {
        let before = self.notes.len();
        self.notes.retain(|n| n.id != id);
        if self.notes.len() == before { refuse(format!("no note {id}")) } else { Ok(()) }
    }

    /// The reroute points of the wire into `input` of `to`.
    pub fn reroute(&self, to: u64, input: usize) -> &[[f32; 2]] {
        self.reroutes.iter().find(|r| r.to == to && r.input == input).map_or(&[], |r| r.points.as_slice())
    }

    /// Set the points the wire into `input` of `to` passes through; empty takes them away.
    pub fn set_reroute(&mut self, to: u64, input: usize, points: Vec<[f32; 2]>) -> Result<(), GraphError> {
        if !self.links.iter().any(|l| l.to == to && l.input == input) {
            return refuse("that input has no link");
        }
        if points.len() > MAX_REROUTE_POINTS {
            return refuse(format!("a wire passes through at most {MAX_REROUTE_POINTS} points"));
        }
        self.reroutes.retain(|r| !(r.to == to && r.input == input));
        let points: Vec<[f32; 2]> = points.into_iter().filter_map(canvas_point).collect();
        if !points.is_empty() {
            self.reroutes.push(Reroute { to, input, points });
        }
        Ok(())
    }

    /// Notes and reroutes held to the limits (as material graphs hold theirs).
    fn tidy_layout(&mut self) {
        self.notes.truncate(MAX_NOTES);
        let mut seen = BTreeSet::new();
        self.notes = std::mem::take(&mut self.notes).into_iter().filter(|n| n.id != 0 && seen.insert(n.id)).map(Note::sanitized).collect();
        let all = std::mem::take(&mut self.reroutes);
        let mut kept: Vec<Reroute> = Vec::new();
        for mut r in all {
            if !self.links.iter().any(|l| l.to == r.to && l.input == r.input) || kept.iter().any(|k| k.to == r.to && k.input == r.input) {
                continue;
            }
            r.points.truncate(MAX_REROUTE_POINTS);
            r.points = r.points.into_iter().filter_map(canvas_point).collect();
            if !r.points.is_empty() {
                kept.push(r);
            }
        }
        self.reroutes = kept;
        for n in &mut self.nodes {
            n.colour = n.colour.min(SWATCHES);
            n.pos = n.pos.and_then(canvas_point);
        }
    }

    /// Whether `to` can be reached from `from` along links (visits each node once).
    fn reaches(&self, from: u64, to: u64) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(self.links.iter().filter(|l| l.from == n).map(|l| l.to));
            }
        }
        false
    }

    /// Repair a graph read from a file: caps, unique ids, links between existing ports, one link
    /// per input, no loops, objects that exist.
    pub(crate) fn repair(&mut self, exists: impl Fn(ObjectId) -> bool) {
        self.nodes.truncate(MAX_NODES);
        let mut seen = BTreeSet::new();
        self.nodes.retain(|n| n.id != 0 && seen.insert(n.id));
        for n in &mut self.nodes {
            n.kind.sanitize();
            if let NodeKind::Driver { object, .. } | NodeKind::Driven { object, .. } | NodeKind::ReadVector { object, .. } = &mut n.kind
                && object.is_some_and(|o| !exists(o))
            {
                *object = None;
            }
            if let NodeKind::Distance { a, b } = &mut n.kind {
                for o in [a, b] {
                    if o.is_some_and(|x| !exists(x)) {
                        *o = None;
                    }
                }
            }
        }
        self.next_id = self.next_id.max(self.nodes.iter().map(|n| n.id).max().unwrap_or(0));
        let links = std::mem::take(&mut self.links);
        for l in links.into_iter().take(MAX_LINKS) {
            // `link` checks the ports and loops and keeps one link per input.
            let _ = self.link(l);
        }
        self.tidy_groups();
        self.tidy_layout();
    }

    /// Forget an object that left the scene.
    pub fn remove_object(&mut self, id: ObjectId) {
        for n in &mut self.nodes {
            if let NodeKind::Driver { object, .. } | NodeKind::Driven { object, .. } | NodeKind::ReadVector { object, .. } = &mut n.kind
                && *object == Some(id)
            {
                *object = None;
            }
            if let NodeKind::Distance { a, b } = &mut n.kind {
                for o in [a, b] {
                    if *o == Some(id) {
                        *o = None;
                    }
                }
            }
        }
    }

    /// The formula of every driven node, or why it has none, by node id. `has_attr` says
    /// whether an object has an attribute.
    pub fn compile(&self, has_attr: &dyn Fn(ObjectId, &str) -> bool) -> BTreeMap<u64, Result<Compiled, String>> {
        let inputs: BTreeMap<(u64, usize), &GraphLink> = self.links.iter().map(|l| ((l.to, l.input), l)).collect();
        let mut out = BTreeMap::new();
        for n in &self.nodes {
            let NodeKind::Driven { object, path } = &n.kind else { continue };
            let result = (|| {
                if n.muted {
                    return Err("it is muted".to_string());
                }
                let object = object.ok_or_else(|| "choose the object it drives".to_string())?;
                if !has_attr(object, path) {
                    return Err(format!("that object has no attribute {path:?}"));
                }
                let link = inputs.get(&(n.id, 0)).ok_or_else(|| "nothing is linked into it".to_string())?;
                let mut text = String::new();
                let mut budget = MAX_NODES * 2;
                self.write(link.from, link.output, &inputs, has_attr, &mut text, &mut budget)?;
                if text.len() > MAX_SOURCE {
                    return Err(format!("the chain is longer than one formula holds ({} of {MAX_SOURCE} characters)", text.len()));
                }
                Expr::parse(&text).map_err(|e| format!("the chain does not make a formula: {e}"))?;
                Ok(Compiled { object, path: path.clone(), expr: text })
            })();
            out.insert(n.id, result);
        }
        out
    }

    /// Append the formula of node `id`'s output. `budget` caps the nodes visited (the graph has
    /// no loops, but a node feeding many inputs is written once per use).
    fn write(
        &self,
        id: u64,
        output: usize,
        inputs: &BTreeMap<(u64, usize), &GraphLink>,
        has_attr: &dyn Fn(ObjectId, &str) -> bool,
        s: &mut String,
        budget: &mut usize,
    ) -> Result<(), String> {
        if *budget == 0 || s.len() > MAX_SOURCE {
            return Err(format!("the chain is longer than one formula holds ({MAX_SOURCE} characters)"));
        }
        *budget -= 1;
        let node = self.node(id).ok_or_else(|| "a linked node is gone".to_string())?;
        let input = |k: usize, s: &mut String, budget: &mut usize, fallback: f64| -> Result<(), String> {
            match inputs.get(&(id, k)) {
                Some(l) => self.write(l.from, l.output, inputs, has_attr, s, budget),
                None => {
                    number(s, fallback);
                    Ok(())
                }
            }
        };
        // A muted node passes the input of the same number as the output through (its own
        // number for it when nothing is linked), or gives 0 when it has no such input.
        if node.muted {
            return if output < node.kind.ports().0 {
                input(output, s, budget, own_number(&node.kind, output))
            } else {
                number(s, 0.0);
                Ok(())
            };
        }
        match &node.kind {
            NodeKind::Driver { object, path } => {
                let o = object.ok_or_else(|| "a driver has no object".to_string())?;
                if !has_attr(o, path) {
                    return Err(format!("a driver reads {path:?}, which its object does not have"));
                }
                let _ = write!(s, "@{}.{path}", o.0);
            }
            NodeKind::Number { value } => number(s, *value),
            NodeKind::Time { frame } => s.push_str(if *frame { "frame" } else { "time" }),
            NodeKind::Math { op, a, b } => {
                let infix = match op {
                    MathOp::Add => Some(" + "),
                    MathOp::Subtract => Some(" - "),
                    MathOp::Multiply => Some(" * "),
                    MathOp::Divide => Some(" / "),
                    _ => None,
                };
                match infix {
                    Some(sym) => {
                        s.push('(');
                        input(0, s, budget, *a)?;
                        s.push_str(sym);
                        input(1, s, budget, *b)?;
                        s.push(')');
                    }
                    None => {
                        s.push_str(match op {
                            MathOp::Minimum => "min(",
                            MathOp::Maximum => "max(",
                            _ => "pow(",
                        });
                        input(0, s, budget, *a)?;
                        s.push_str(", ");
                        input(1, s, budget, *b)?;
                        s.push(')');
                    }
                }
            }
            NodeKind::Remap { in_min, in_max, out_min, out_max, clamp } => {
                if (in_max - in_min).abs() < 1e-12 {
                    return Err("a remap needs two different input ends".into());
                }
                s.push_str("lerp(");
                number(s, *out_min);
                s.push_str(", ");
                number(s, *out_max);
                s.push_str(if *clamp { ", clamp((" } else { ", (" });
                input(0, s, budget, 0.0)?;
                s.push_str(" - ");
                number(s, *in_min);
                s.push_str(") / ");
                number(s, in_max - in_min);
                s.push_str(if *clamp { ", 0, 1))" } else { ")" });
            }
            NodeKind::Condition { compare, a, b, then_value, else_value } => {
                // lerp(else, then, 1 when the comparison holds, 0 when not).
                s.push_str("lerp(");
                input(3, s, budget, *else_value)?;
                s.push_str(", ");
                input(2, s, budget, *then_value)?;
                s.push_str(", (");
                input(0, s, budget, *a)?;
                s.push_str(compare.symbol());
                input(1, s, budget, *b)?;
                s.push_str("))");
            }
            NodeKind::Clamp { min, max } => {
                s.push_str("clamp(");
                input(0, s, budget, 0.0)?;
                s.push_str(", ");
                number(s, min.min(*max));
                s.push_str(", ");
                number(s, min.max(*max));
                s.push(')');
            }
            NodeKind::Function { func } => {
                if *func == Func::Negate {
                    s.push_str("(0 - ");
                } else {
                    s.push_str(func.name());
                    s.push('(');
                }
                input(0, s, budget, 0.0)?;
                s.push(')');
            }
            NodeKind::Distance { a, b } => {
                let (Some(a), Some(b)) = (a, b) else { return Err("a distance node needs both objects".into()) };
                s.push_str("sqrt(");
                for (k, axis) in ["x", "y", "z"].iter().enumerate() {
                    if k > 0 {
                        s.push_str(" + ");
                    }
                    let _ = write!(s, "pow(@{}.translate.{axis} - @{}.translate.{axis}, 2)", a.0, b.0);
                }
                s.push(')');
            }
            NodeKind::ReadVector { object, path } => {
                let o = object.ok_or_else(|| "a vector reader has no object".to_string())?;
                let axis = AXES.get(output).ok_or_else(|| "no such output".to_string())?;
                let full = format!("{path}.{axis}");
                if !has_attr(o, &full) {
                    return Err(format!("a vector reader reads {full:?}, which its object does not have"));
                }
                let _ = write!(s, "@{}.{full}", o.0);
            }
            NodeKind::VectorMath { op, a, b } => {
                if output > 2 {
                    return Err("no such output".into());
                }
                // Each part is written out of the inputs it needs: `a` is inputs 0..3, `b` 3..6.
                let part = |k: usize, s: &mut String, budget: &mut usize| input(k, s, budget, if k < 3 { a[k] } else { b[k - 3] });
                let (i, j, k) = (output, (output + 1) % 3, (output + 2) % 3);
                match op {
                    VecOp::Add | VecOp::Subtract => {
                        s.push('(');
                        part(i, s, budget)?;
                        s.push_str(if *op == VecOp::Add { " + " } else { " - " });
                        part(3 + i, s, budget)?;
                        s.push(')');
                    }
                    VecOp::Scale => {
                        s.push('(');
                        part(i, s, budget)?;
                        s.push_str(" * ");
                        part(3, s, budget)?;
                        s.push(')');
                    }
                    VecOp::Cross => {
                        // (a × b)_i = a_j b_k - a_k b_j
                        s.push_str("((");
                        part(j, s, budget)?;
                        s.push_str(" * ");
                        part(3 + k, s, budget)?;
                        s.push_str(") - (");
                        part(k, s, budget)?;
                        s.push_str(" * ");
                        part(3 + j, s, budget)?;
                        s.push_str("))");
                    }
                    VecOp::Normalize => {
                        // a_i / max(|a|, tiny), so zero stays zero.
                        s.push('(');
                        part(i, s, budget)?;
                        s.push_str(" / max(sqrt(");
                        for m in 0..3 {
                            if m > 0 {
                                s.push_str(" + ");
                            }
                            s.push_str("pow(");
                            part(m, s, budget)?;
                            s.push_str(", 2)");
                        }
                        s.push_str("), 0.000000001))");
                    }
                }
            }
            NodeKind::VectorMeasure { op, a, b } => {
                let part = |k: usize, s: &mut String, budget: &mut usize| input(k, s, budget, if k < 3 { a[k] } else { b[k - 3] });
                match op {
                    Measure::Length => {
                        s.push_str("sqrt(");
                        for m in 0..3 {
                            if m > 0 {
                                s.push_str(" + ");
                            }
                            s.push_str("pow(");
                            part(m, s, budget)?;
                            s.push_str(", 2)");
                        }
                        s.push(')');
                    }
                    Measure::Dot => {
                        s.push('(');
                        for m in 0..3 {
                            if m > 0 {
                                s.push_str(" + ");
                            }
                            part(m, s, budget)?;
                            s.push_str(" * ");
                            part(3 + m, s, budget)?;
                        }
                        s.push(')');
                    }
                }
            }
            NodeKind::Driven { .. } => return Err("a driven node has no output".into()),
        }
        Ok(())
    }
}

/// The parts of a vector attribute, in output order.
const AXES: [&str; 3] = ["x", "y", "z"];

/// A number as formula text: finite, and in brackets when negative.
fn number(s: &mut String, v: f64) {
    let v = if v.is_finite() { v.clamp(-MAX_VALUE, MAX_VALUE) } else { 0.0 };
    // `{:?}` keeps every digit; very small numbers would come out with an exponent, which the
    // parser reads too, but fixed digits keep the text plain.
    let text = format!("{v:?}");
    let text = if text.contains('e') { format!("{v:.9}") } else { text };
    if v < 0.0 {
        let _ = write!(s, "({text})");
    } else {
        s.push_str(&text);
    }
}

/// The formula a driven node gives its attribute.
#[derive(Clone, Debug, PartialEq)]
pub struct Compiled {
    pub object: ObjectId,
    pub path: String,
    pub expr: String,
}

#[cfg(test)]
#[path = "attr_graph_tests.rs"]
mod tests;
