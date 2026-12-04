//! Attribute graph commands. One command, `attr_graph`, with the operation in `op`:
//! `{"cmd":"attr_graph","op":"link","from":1,"to":2,"input":0}` ([`modelcraft_scene::attr_graph`]).
//!
//! Every operation is one undo step and is journaled. After each, [`sync`] compiles the graph and
//! keeps one expression constraint per driven node (named `Node graph <id>`) in step with it, so
//! the graph is solved, ordered, cycle-checked and capped like any other formula. A driven node
//! that cannot compile (no object, nothing linked, a chain too long for one formula) has no
//! constraint and its reason is reported in the command's warnings and by [`problems`].

use std::collections::{BTreeMap, BTreeSet};

use modelcraft_scene::ObjectId;
use modelcraft_scene::attr_graph::{CONSTRAINT_PREFIX, GraphLink, NodeKind};
use modelcraft_scene::constraint::ConstraintKind;
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GraphCommand {
    /// Add a node of `kind` (driver, driven, math, remap, condition, clamp, function, distance,
    /// number, time), with its settings in
    /// `node` when given.
    Add {
        kind: String,
        #[serde(default)]
        node: Option<NodeKind>,
    },
    Remove {
        id: u64,
    },
    /// Replace a node's settings (`node` has the same `kind`).
    Set {
        id: u64,
        node: NodeKind,
    },
    /// Link output `output` of `from` to input `input` of `to`, replacing any link into it.
    Link {
        from: u64,
        #[serde(default)]
        output: usize,
        to: u64,
        #[serde(default)]
        input: usize,
    },
    Unlink {
        to: u64,
        #[serde(default)]
        input: usize,
    },
    /// Add several nodes and the links between them in one step (paste and duplicate): `links`
    /// are `[from, output, to, input]` with `from` and `to` indices into `nodes`.
    Paste {
        nodes: Vec<NodeKind>,
        #[serde(default)]
        links: Vec<[usize; 4]>,
    },
    /// Put `nodes` in a new group called `title` (in the editor; nothing is computed differently).
    Group {
        nodes: Vec<u64>,
        #[serde(default)]
        title: String,
    },
    Ungroup {
        id: u64,
    },
    /// Collapse or open a group, or rename it.
    SetGroup {
        id: u64,
        #[serde(default)]
        collapsed: Option<bool>,
        #[serde(default)]
        title: Option<String>,
    },
    /// A node's look in the editor (nothing is computed differently): its header colour (0 for
    /// none, 1 to 8) and whether it is collapsed to its header.
    Look {
        id: u64,
        #[serde(default)]
        colour: Option<u8>,
        #[serde(default)]
        collapsed: Option<bool>,
    },
    /// Add a note to the editor's canvas (`id` 0) or replace one.
    Note {
        note: modelcraft_scene::attr_graph::Note,
    },
    RemoveNote {
        id: u32,
    },
    /// Mute a node (it passes its input through) or turn it back on.
    Mute {
        id: u64,
        muted: bool,
    },
    /// Put nodes where they sit in the editor: `[id, [x, y]]` each (layout only).
    Place {
        places: Vec<(u64, [f32; 2])>,
    },
    /// The points the wire into `input` of `to` passes through in the editor; empty for none.
    Reroute {
        to: u64,
        #[serde(default)]
        input: usize,
        #[serde(default)]
        points: Vec<[f32; 2]>,
    },
}

/// The `op` names of the `attr_graph` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "add",
        "Add a node (driver, driven, math, remap, condition, clamp, function, distance, number, time): kind, node? {object, path, op, a, b, in_min, in_max, out_min, out_max, clamp, compare, then_value, else_value, min, max, func, value, frame}",
    ),
    ("remove", "Remove a node and its links: id"),
    ("set", "Change a node's settings (same kind): id, node"),
    ("link", "Link an output to an input (no loops; replaces the input's link): from, output?, to, input?"),
    ("unlink", "Remove the link into an input: to, input?"),
    ("group", "Put nodes in a new group in the editor: nodes, title?"),
    ("ungroup", "Dissolve a group (its nodes stay): id"),
    ("set_group", "Collapse or open a group, or rename it: id, collapsed?, title?"),
    ("paste", "Add several nodes and the links between them in one step: nodes [node…], links? [[from, output, to, input]…] (indices into nodes)"),
    ("look", "A node's look in the editor: id, colour? (0 none, 1-8), collapsed?"),
    ("mute", "Mute a node (it passes its input through) or turn it back on: id, muted"),
    ("place", "Put nodes in the editor (layout only): places [[id, [x, y]]…]"),
    ("note", "Add (id 0) or replace a note on the editor's canvas: note {id, title, text, colour?, pos, size?}"),
    ("remove_note", "Remove a note: id"),
    ("reroute", "The points a wire passes through in the editor: to, input?, points [[x, y]…] (empty for none)"),
];

impl GraphCommand {
    pub fn label(&self) -> String {
        match self {
            GraphCommand::Add { .. } => "Add graph node",
            GraphCommand::Remove { .. } => "Remove graph node",
            GraphCommand::Set { .. } => "Graph node settings",
            GraphCommand::Link { .. } => "Link graph nodes",
            GraphCommand::Unlink { .. } => "Unlink graph nodes",
            GraphCommand::Paste { .. } => "Paste graph nodes",
            GraphCommand::Group { .. } => "Group graph nodes",
            GraphCommand::Ungroup { .. } => "Ungroup graph nodes",
            GraphCommand::SetGroup { .. } => "Change a node group",
            GraphCommand::Look { .. } => "Change a node's look",
            GraphCommand::Mute { muted: true, .. } => "Mute graph node",
            GraphCommand::Mute { .. } => "Unmute graph node",
            GraphCommand::Place { .. } => "Move graph nodes",
            GraphCommand::Note { .. } => "Edit a note",
            GraphCommand::RemoveNote { .. } => "Remove a note",
            GraphCommand::Reroute { .. } => "Reroute a wire",
        }
        .into()
    }
}

fn invalid(e: modelcraft_scene::attr_graph::GraphError) -> EngineError {
    EngineError::Invalid(e.0)
}

pub fn apply(doc: &mut Document, cmd: &GraphCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let g = &mut doc.scene.attr_graph;
    match cmd {
        GraphCommand::Add { kind, node } => {
            let k = match node {
                Some(n) if n.id() == kind => n.clone(),
                Some(_) => return Err(EngineError::Invalid("the node's settings are of another kind".into())),
                None => NodeKind::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown node kind {kind:?}")))?,
            };
            let id = g.add(k).map_err(invalid)?;
            out.warnings.push(format!("node {id}"));
        }
        GraphCommand::Remove { id } => g.remove(*id).map_err(invalid)?,
        GraphCommand::Set { id, node } => g.set(*id, node.clone()).map_err(invalid)?,
        GraphCommand::Link { from, output, to, input } => g.link(GraphLink { from: *from, output: *output, to: *to, input: *input }).map_err(invalid)?,
        GraphCommand::Unlink { to, input } => g.unlink(*to, *input).map_err(invalid)?,
        GraphCommand::Group { nodes, title } => {
            let title = if title.trim().is_empty() { format!("Group {}", g.groups.len() + 1) } else { title.trim().to_string() };
            let id = g.group(nodes, &title).map_err(invalid)?;
            out.warnings.push(format!("group {id}"));
        }
        GraphCommand::Ungroup { id } => g.ungroup(*id).map_err(invalid)?,
        GraphCommand::SetGroup { id, collapsed, title } => g.set_group(*id, *collapsed, title.as_deref()).map_err(invalid)?,
        GraphCommand::Look { id, colour, collapsed } => g.set_look(*id, *colour, *collapsed).map_err(invalid)?,
        GraphCommand::Mute { id, muted } => g.set_mute(*id, *muted).map_err(invalid)?,
        GraphCommand::Place { places } => {
            if places.len() > modelcraft_scene::attr_graph::MAX_NODES {
                return Err(EngineError::Invalid("too many places".into()));
            }
            g.place(places).map_err(invalid)?
        }
        GraphCommand::Note { note } => {
            let id = g.set_note(note.clone()).map_err(invalid)?;
            out.warnings.push(format!("note {id}"));
        }
        GraphCommand::RemoveNote { id } => g.remove_note(*id).map_err(invalid)?,
        GraphCommand::Reroute { to, input, points } => g.set_reroute(*to, *input, points.clone()).map_err(invalid)?,
        GraphCommand::Paste { nodes, links } => {
            let links: Vec<(usize, usize, usize, usize)> = links.iter().map(|l| (l[0], l[1], l[2], l[3])).collect();
            for id in g.paste(nodes, &links).map_err(invalid)? {
                out.warnings.push(format!("node {id}"));
            }
        }
    }
    out.warnings.extend(sync(doc));
    Ok(())
}

/// The node id a graph constraint belongs to.
fn node_of(name: &str) -> Option<u64> {
    name.strip_prefix(CONSTRAINT_PREFIX)?.parse().ok()
}

/// Bring the graph's constraints in step with the graph. Returns why driven nodes have none.
pub fn sync(doc: &mut Document) -> Vec<String> {
    let scene = &doc.scene;
    let compiled = scene.attr_graph.compile(&|o, p| scene.attr(o, p).is_some());
    let mut problems = Vec::new();
    // What each driven node should have.
    let mut want: BTreeMap<u64, (ObjectId, String, String)> = BTreeMap::new();
    let mut claimed: BTreeSet<(ObjectId, String)> = BTreeSet::new();
    for (id, r) in &compiled {
        match r {
            Ok(c) => {
                let other = scene.constraints.formula(c.object, &c.path).is_some_and(|k| node_of(&k.name) != Some(*id));
                if other || !claimed.insert((c.object, c.path.clone())) {
                    problems.push(format!("driven node {id}: {} already has a formula", c.path));
                } else {
                    want.insert(*id, (c.object, c.path.clone(), c.expr.clone()));
                }
            }
            Err(e) => problems.push(format!("driven node {id}: {e}")),
        }
    }
    // Drop graph constraints that no longer match, then add or update the rest.
    let stale: Vec<u32> = scene
        .constraints
        .list()
        .iter()
        .filter(|c| c.name.starts_with(CONSTRAINT_PREFIX))
        .filter(|c| match (node_of(&c.name).and_then(|n| want.get(&n)), &c.kind) {
            (Some((o, p, _)), ConstraintKind::Expression { path, .. }) => c.target != *o || path != p,
            _ => true,
        })
        .map(|c| c.id)
        .collect();
    let cons = &mut doc.scene.constraints;
    for id in stale {
        cons.remove(id);
    }
    for (node, (object, path, expr)) in want {
        let existing = cons.list().iter().find(|c| node_of(&c.name) == Some(node)).map(|c| (c.id, c.kind.clone()));
        match existing {
            Some((_, ConstraintKind::Expression { expr: e, .. })) if e == expr => {}
            Some((cid, _)) => {
                if let Some(ConstraintKind::Expression { expr: e, .. }) = cons.get_mut(cid).map(|c| &mut c.kind) {
                    *e = expr;
                }
            }
            None => {
                if let Err(e) = cons.add(&format!("{CONSTRAINT_PREFIX}{node}"), object, ConstraintKind::Expression { path, expr }) {
                    problems.push(format!("driven node {node}: {e}"));
                }
            }
        }
    }
    problems
}

/// Why each driven node drives nothing, by node id (for the window).
pub fn problems(doc: &Document) -> BTreeMap<u64, String> {
    let scene = &doc.scene;
    let mut out: BTreeMap<u64, String> =
        scene.attr_graph.compile(&|o, p| scene.attr(o, p).is_some()).into_iter().filter_map(|(id, r)| r.err().map(|e| (id, e))).collect();
    // What the solve reported about the constraints that exist (a cycle through attributes).
    for p in scene.constraints.problems() {
        if let Some(node) = scene.constraints.get(p.constraint).and_then(|c| node_of(&c.name)) {
            out.insert(node, p.message.clone());
        }
    }
    out
}
