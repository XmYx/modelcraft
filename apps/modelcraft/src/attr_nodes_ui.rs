//! Attribute Nodes: the scene's attribute graph ([`modelcraft_engine::scene::attr_graph`]) in the
//! node editor ([`crate::node_editor`]).
//!
//! Drivers read an attribute of an object, utility nodes (math, function, clamp, remap,
//! condition, distance, number, time) combine values, and driven nodes write an attribute. Every
//! edit (add, remove, link, unlink, a node's settings) is one `attr_graph` command, so one undo
//! step and journaled. The selected node's settings are in the inspector beside the canvas: combo
//! boxes and number fields with names, so they work from the keyboard. Where a node sits is the
//! pane's view only.

use std::collections::{BTreeMap, HashMap, HashSet};

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::attr_graph::GraphCommand;
use modelcraft_engine::scene::attr_graph::{AttrGraph, Compare, Func, GraphLink, KINDS, MAX_LINKS, MAX_NODES, MathOp, Measure, NodeKind, VecOp};
use modelcraft_engine::scene::{ObjectId, Scene};

use crate::app::ModelApp;
use crate::generator_ui::pick;
use crate::node_editor::{Category, Edit, Entry, GraphSource, GroupInfo, Limits, Link, NodeEditor, NodeInfo, NoteInfo, PortType};
use crate::panels::set_name;

const SALT: &str = "attr-nodes";

/// The pane's state.
#[derive(Default)]
pub struct AttrNodesUi {
    /// Whether the pane is in the workspace's arrangement (kept by `crate::node_panes::sync`).
    pub open: bool,
    pub editor: NodeEditor,
    /// Where each node sits (view only).
    pub positions: HashMap<u64, [f32; 2]>,
    had_focus: bool,
    /// Nodes copied on the canvas: their settings, the links among them and their places.
    pub clip: Option<Clip>,
}

/// Copied nodes, kept to paste.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub nodes: Vec<NodeKind>,
    /// `[from, output, to, input]`, indices into `nodes`.
    pub links: Vec<[usize; 4]>,
    pub places: Vec<Option<[f32; 2]>>,
}

/// Copies of the nodes `ids` of `graph` and the links among them.
fn copy(graph: &AttrGraph, ids: &[u64], positions: &HashMap<u64, [f32; 2]>) -> Clip {
    let kept: Vec<u64> = graph.nodes.iter().map(|n| n.id).filter(|n| ids.contains(n)).collect();
    let index = |id: u64| kept.iter().position(|k| *k == id);
    let links = graph.links.iter().filter_map(|l| Some([index(l.from)?, l.output, index(l.to)?, l.input])).collect();
    Clip {
        nodes: kept.iter().filter_map(|id| graph.node(*id).map(|n| n.kind.clone())).collect(),
        links,
        places: kept.iter().map(|id| graph.node(*id).and_then(|n| n.pos).or_else(|| positions.get(id).copied())).collect(),
    }
}

/// A node kind's label (our own words, `docs/feature-names.md`).
pub fn kind_label(kind: &str) -> String {
    match kind {
        "driver" => tl!("Read Attribute"),
        "driven" => tl!("Drive Attribute"),
        "math" => tl!("Math"),
        "remap" => tl!("Remap"),
        "condition" => tl!("Condition"),
        "clamp" => tl!("Clamp"),
        "function" => tl!("Function"),
        "distance" => tl!("Distance"),
        "number" => tl!("Number"),
        "time" => tl!("Time"),
        "read_vector" => tl!("Read Vector"),
        "vector_math" => tl!("Vector Math"),
        "vector_measure" => tl!("Vector Measure"),
        _ => kind.to_string(),
    }
}

fn op_label(op: MathOp) -> String {
    match op {
        MathOp::Add => tl!("Add"),
        MathOp::Subtract => tl!("Subtract"),
        MathOp::Multiply => tl!("Multiply"),
        MathOp::Divide => tl!("Divide"),
        MathOp::Minimum => tl!("Smaller"),
        MathOp::Maximum => tl!("Larger"),
        MathOp::Power => tl!("Power"),
    }
}

fn vec_op_label(op: VecOp) -> String {
    match op {
        VecOp::Add => tl!("Add"),
        VecOp::Subtract => tl!("Subtract"),
        VecOp::Cross => tl!("Cross product"),
        VecOp::Scale => tl!("Scale by a number"),
        VecOp::Normalize => tl!("Length one"),
    }
}

fn measure_label(m: Measure) -> String {
    match m {
        Measure::Length => tl!("Length"),
        Measure::Dot => tl!("Dot product"),
    }
}

fn compare_label(c: Compare) -> String {
    match c {
        Compare::Less => tl!("Less than"),
        Compare::LessOrEqual => tl!("Less or equal"),
        Compare::Greater => tl!("Greater than"),
        Compare::GreaterOrEqual => tl!("Greater or equal"),
        Compare::Equal => tl!("Equal"),
        Compare::NotEqual => tl!("Not equal"),
    }
}

fn func_label(f: Func) -> String {
    match f {
        Func::Negate => tl!("Negate"),
        Func::Absolute => tl!("Absolute"),
        Func::Sine => tl!("Sine"),
        Func::Cosine => tl!("Cosine"),
        Func::SquareRoot => tl!("Square root"),
        Func::Floor => tl!("Round down"),
        Func::Round => tl!("Round"),
        Func::Sign => tl!("Sign"),
        Func::Degrees => tl!("To degrees"),
        Func::Radians => tl!("To radians"),
    }
}

/// A stored note as the canvas shows it, and back.
pub(crate) fn note_info(n: &modelcraft_engine::scene::attr_graph::Note) -> NoteInfo {
    NoteInfo { id: n.id, title: n.title.clone(), text: n.text.clone(), colour: n.colour, pos: n.pos, size: n.size }
}

pub(crate) fn stored_note(n: NoteInfo) -> modelcraft_engine::scene::attr_graph::Note {
    modelcraft_engine::scene::attr_graph::Note { id: n.id, title: n.title, text: n.text, colour: n.colour, pos: n.pos, size: n.size }
}

/// A node kind's category and the theme data colour of its header.
fn category(kind: &str) -> (String, usize) {
    match kind {
        "driver" | "driven" => (tl!("Attributes"), 4),
        "number" | "time" | "distance" => (tl!("Values"), 1),
        "read_vector" | "vector_math" | "vector_measure" => (tl!("Vectors"), 5),
        _ => (tl!("Utilities"), 3),
    }
}

/// The value each input takes while nothing is linked into it.
fn values(kind: &NodeKind) -> Vec<Option<String>> {
    let t = |v: f64| Some(crate::node_editor::number_text(v));
    match kind {
        NodeKind::Math { a, b, .. } => vec![t(*a), t(*b)],
        NodeKind::Condition { a, b, then_value, else_value, .. } => vec![t(*a), t(*b), t(*then_value), t(*else_value)],
        NodeKind::VectorMath { a, b, .. } | NodeKind::VectorMeasure { a, b, .. } => a.iter().chain(b.iter()).map(|v| t(*v)).collect(),
        _ => Vec::new(),
    }
}

/// The value shown in a node's body: a number node's number, a time node's unit.
fn body(kind: &NodeKind) -> Option<String> {
    match kind {
        NodeKind::Number { value } => Some(crate::node_editor::number_text(*value)),
        NodeKind::Time { frame } => Some(if *frame { tl!("In frames") } else { tl!("In seconds") }),
        _ => None,
    }
}

/// The names of a node's inputs and outputs.
fn ports(kind: &NodeKind) -> (Vec<String>, Vec<String>) {
    let value = || vec![tl!("Value")];
    let six = || vec![tl!("A X"), tl!("A Y"), tl!("A Z"), tl!("B X"), tl!("B Y"), tl!("B Z")];
    match kind {
        NodeKind::Driver { .. } | NodeKind::Number { .. } | NodeKind::Time { .. } | NodeKind::Distance { .. } => (vec![], value()),
        NodeKind::Driven { .. } => (value(), vec![]),
        NodeKind::Math { .. } => (vec![tl!("A"), tl!("B")], value()),
        NodeKind::Remap { .. } | NodeKind::Clamp { .. } | NodeKind::Function { .. } => (vec![tl!("Input")], value()),
        NodeKind::Condition { .. } => (vec![tl!("A"), tl!("B"), tl!("Then"), tl!("Else")], value()),
        NodeKind::ReadVector { .. } => (vec![], vec![tl!("X"), tl!("Y"), tl!("Z")]),
        NodeKind::VectorMath { .. } => (six(), vec![tl!("X"), tl!("Y"), tl!("Z")]),
        NodeKind::VectorMeasure { .. } => (six(), value()),
    }
}

/// The scene's graph as the node editor sees it.
struct Source<'a> {
    graph: &'a AttrGraph,
    names: &'a HashMap<ObjectId, String>,
    problems: &'a BTreeMap<u64, String>,
    positions: &'a HashMap<u64, [f32; 2]>,
    can_paste: bool,
}

impl Source<'_> {
    /// The node's second line: what it reads or writes, or why it does nothing.
    fn summary(&self, id: u64, kind: &NodeKind) -> String {
        if let Some(p) = self.problems.get(&id) {
            return p.clone();
        }
        let name = |o: &Option<ObjectId>| o.and_then(|o| self.names.get(&o).cloned()).unwrap_or_else(|| tl!("no object"));
        match kind {
            NodeKind::Driver { object, path } | NodeKind::Driven { object, path } | NodeKind::ReadVector { object, path } => {
                format!("{}.{path}", name(object))
            }
            NodeKind::Distance { a, b } => format!("{} – {}", name(a), name(b)),
            other => kind_label(other.id()),
        }
    }
}

impl GraphSource for Source<'_> {
    fn nodes(&self) -> Vec<NodeInfo> {
        self.graph
            .nodes
            .iter()
            .map(|n| {
                let (inputs, outputs) = ports(&n.kind);
                let (category, colour) = category(n.kind.id());
                // Every socket carries one number (a vector is three).
                let (ni, no) = (inputs.len(), outputs.len());
                NodeInfo {
                    id: n.id,
                    title: format!("{} {}", kind_label(n.kind.id()), n.id),
                    kind: self.summary(n.id, &n.kind),
                    inputs,
                    outputs,
                    // Its saved place, or where the pane first put it.
                    pos: n.pos.or_else(|| self.positions.get(&n.id).copied()),
                    category: Some(Category { name: category, colour }),
                    input_types: vec![PortType::Number; ni],
                    output_types: vec![PortType::Number; no],
                    values: values(&n.kind),
                    body: body(&n.kind),
                    warning: self.problems.get(&n.id).cloned(),
                    preview: None,
                    colour: n.colour,
                    collapsed: n.collapsed,
                    muted: n.muted,
                }
            })
            .collect()
    }

    fn links(&self) -> Vec<Link> {
        self.graph.links.iter().map(|l| Link { from: l.from, output: l.output, to: l.to, input: l.input }).collect()
    }

    fn can_link(&self, l: &Link) -> bool {
        self.graph.check_link(&GraphLink { from: l.from, output: l.output, to: l.to, input: l.input }).is_ok()
    }

    fn why_not(&self, l: &Link) -> Option<String> {
        self.graph.check_link(&GraphLink { from: l.from, output: l.output, to: l.to, input: l.input }).err().map(|e| e.0)
    }

    fn can_paste(&self) -> bool {
        self.can_paste
    }

    fn groups(&self) -> Vec<GroupInfo> {
        self.graph.groups.iter().map(|g| GroupInfo { id: g.id, title: g.title.clone(), nodes: g.nodes.clone(), collapsed: g.collapsed }).collect()
    }

    fn layout_tools(&self) -> bool {
        true
    }

    fn can_mute(&self, _node: u64) -> bool {
        true
    }

    fn notes(&self) -> Vec<NoteInfo> {
        self.graph.notes.iter().map(note_info).collect()
    }

    fn reroute(&self, l: &Link) -> Vec<[f32; 2]> {
        self.graph.reroute(l.to, l.input).to_vec()
    }

    fn ports_of(&self, kind: &str) -> (usize, usize) {
        NodeKind::default_of(kind).map_or((0, 0), |k| {
            let (i, o) = ports(&k);
            (i.len(), o.len())
        })
    }

    fn catalog(&self) -> Vec<Entry> {
        KINDS.iter().map(|k| Entry { id: (*k).to_string(), title: kind_label(k), category: category(k).0 }).collect()
    }
}

/// Show the Attribute Nodes pane and put the focus on its canvas.
pub fn toggle(app: &mut ModelApp) {
    crate::node_panes::show_pane(app, crate::node_panes::Host::Attribute);
}

/// Esc in the pane, when the canvas does not want the key itself, stops there; the pane stays.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.attr_nodes;
    s.open && crate::node_panes::escape(&mut s.had_focus, s.editor.wants_escape(), ctx)
}

/// The pane's body: the toolbar, the inspector with the selected node's settings, and the canvas.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    let area = ui.max_rect();
    let names: HashMap<ObjectId, String> = app.doc.scene.objects().iter().map(|o| (o.id, o.name.clone())).collect();
    let problems = modelcraft_engine::attr_graph::problems(&app.doc);
    // Keep where the editor first placed each node, and forget nodes that are gone.
    let live: HashSet<u64> = app.doc.scene.attr_graph.nodes.iter().map(|n| n.id).collect();
    app.attr_nodes.positions.retain(|id, _| live.contains(id));
    let (placed, nodes, links) = {
        let s = &app.attr_nodes;
        let src = Source { graph: &app.doc.scene.attr_graph, names: &names, problems: &problems, positions: &s.positions, can_paste: s.clip.is_some() };
        let nodes = src.nodes();
        let links = src.links();
        let placed = if nodes.iter().any(|n| n.pos.is_none()) { crate::node_editor::layout(&nodes, &links) } else { HashMap::new() };
        (placed, nodes, links.len())
    };
    for (id, p) in placed {
        app.attr_nodes.positions.entry(id).or_insert(p);
    }
    crate::node_panes::toolbar(app, ui, crate::node_panes::Host::Attribute, nodes.len(), links);
    // The selected node's settings, beside the canvas.
    let mut settings: Option<Command> = None;
    crate::node_panes::inspector(app, ui, crate::node_panes::Host::Attribute, |app, ui| {
        let chosen = app.attr_nodes.editor.chosen();
        if chosen.len() > 1 {
            crate::node_panes::shared_facts(ui, &nodes, &chosen);
        } else if let Some(id) = app.attr_nodes.editor.selected {
            settings = node_settings(&app.doc.scene, ui, Some(id));
            if let Some(n) = app.doc.scene.attr_graph.node(id) {
                let (colour, collapsed) = crate::node_panes::look_row(ui, n.colour, n.collapsed);
                if colour.is_some() || collapsed.is_some() {
                    settings = Some(Command::AttrGraph(GraphCommand::Look { id, colour, collapsed }));
                }
            }
        } else {
            let g = &app.doc.scene.attr_graph;
            crate::node_panes::graph_facts(ui, g.nodes.len(), g.links.len(), g.groups.len());
        }
    });
    let s = &mut app.attr_nodes;
    let src = Source { graph: &app.doc.scene.attr_graph, names: &names, problems: &problems, positions: &s.positions, can_paste: s.clip.is_some() };
    let edits = s.editor.show(ui, SALT, &src, Limits { max_nodes: MAX_NODES, max_links: MAX_LINKS });
    s.had_focus = crate::node_panes::focus_within(ui, area);
    if let Some(c) = settings {
        app.run(c);
    }
    // One action of the editor (removing a selection, a cut) is one undo step.
    let mut batch = Vec::new();
    for e in edits {
        apply(app, e, &mut batch);
    }
    match batch.len() {
        0 => {}
        1 => {
            if let Some(c) = batch.pop() {
                app.run(c);
            }
        }
        _ => {
            app.run(Command::Batch { label: Some(tl!("Edit graph nodes")), commands: batch });
        }
    }
}

/// Paste `clip` as one step, its top left at `at` (or beside where it was), and select the new
/// nodes.
fn paste(app: &mut ModelApp, clip: Clip, at: Option<[f32; 2]>) {
    // New ids are handed out in order from the next one, so the copies are placed in the same
    // step as they are added.
    let first = app.doc.scene.attr_graph.next_node_id();
    let new: Vec<u64> = (0..clip.nodes.len() as u64).map(|k| first + k).collect();
    let corner = clip.places.iter().flatten().fold(None, |c: Option<[f32; 2]>, p| Some(c.map_or(*p, |c| [c[0].min(p[0]), c[1].min(p[1])])));
    let shift = match (at, corner) {
        (Some(a), Some(c)) => [a[0] - c[0], a[1] - c[1]],
        _ => [40.0, 40.0],
    };
    let places: Vec<(u64, [f32; 2])> = new.iter().zip(&clip.places).filter_map(|(id, p)| p.map(|p| (*id, [p[0] + shift[0], p[1] + shift[1]]))).collect();
    let mut commands = vec![Command::AttrGraph(GraphCommand::Paste { nodes: clip.nodes.clone(), links: clip.links.clone() })];
    if !places.is_empty() {
        commands.push(Command::AttrGraph(GraphCommand::Place { places }));
    }
    if !app.run(Command::Batch { label: Some(tl!("Paste graph nodes")), commands }) {
        return;
    }
    app.attr_nodes.editor.selected = new.first().copied();
    app.attr_nodes.editor.selection = new.iter().skip(1).copied().collect();
}

/// A number field that reports a finished edit (released or typed), not every drag step.
fn number(ui: &mut egui::Ui, v: &mut f64, name: String, done: &mut bool) {
    ui.label(name.clone());
    let r = ui.add(egui::DragValue::new(v).speed(0.01));
    set_name(ui, &r, name);
    *done |= r.drag_stopped() || (r.changed() && !r.dragged());
}

/// Pick an object by name, `None` first. True when the choice changed.
fn object_pick(ui: &mut egui::Ui, salt: (&str, u64), name: String, objects: &[(ObjectId, String)], current: &mut Option<ObjectId>) -> bool {
    let mut options = vec![tl!("None")];
    options.extend(objects.iter().map(|(_, n)| n.clone()));
    let cur = current.and_then(|c| objects.iter().position(|(i, _)| *i == c)).map_or(0, |p| p + 1);
    match pick(ui, salt, name, cur, &options) {
        Some(0) => *current = None,
        Some(i) => *current = objects.get(i - 1).map(|(o, _)| *o),
        None => return false,
    }
    true
}

/// The settings of the selected node; returns the command for a finished change.
fn node_settings(scene: &Scene, ui: &mut egui::Ui, selected: Option<u64>) -> Option<Command> {
    let node = selected.and_then(|id| scene.attr_graph.node(id))?;
    let objects: Vec<(ObjectId, String)> = scene.objects().iter().map(|o| (o.id, o.name.clone())).collect();
    let id = node.id;
    let mut k = node.kind.clone();
    let mut done = false;
    ui.label(RichText::new(crate::tlf!("{kind} {id}", kind = kind_label(k.id()), id = id)).strong());
    ui.horizontal_wrapped(|ui| match &mut k {
        NodeKind::Driver { object, path } | NodeKind::Driven { object, path } => {
            done |= object_pick(ui, ("attr-node-object", id), tl!("Object"), &objects, object);
            // The attribute list is built only for the chosen object.
            let paths: Vec<String> =
                object.and_then(|o| scene.get(o)).map(|o| modelcraft_engine::scene::attr::list(o).into_iter().map(|(p, _)| p).collect()).unwrap_or_default();
            if !paths.is_empty() {
                let cur = paths.iter().position(|p| p == path).unwrap_or(0);
                if let Some(i) = pick(ui, ("attr-node-path", id), tl!("Attribute"), cur, &paths) {
                    *path = paths[i].clone();
                    done = true;
                }
            }
        }
        NodeKind::Math { op, a, b } => {
            let labels: Vec<String> = MathOp::ALL.iter().map(|o| op_label(*o)).collect();
            let cur = MathOp::ALL.iter().position(|o| o == op).unwrap_or(0);
            if let Some(i) = pick(ui, ("attr-node-op", id), tl!("Operation"), cur, &labels) {
                *op = MathOp::ALL[i];
                done = true;
            }
            number(ui, a, tl!("A when not linked"), &mut done);
            number(ui, b, tl!("B when not linked"), &mut done);
        }
        NodeKind::Remap { in_min, in_max, out_min, out_max, clamp } => {
            number(ui, in_min, tl!("From low"), &mut done);
            number(ui, in_max, tl!("From high"), &mut done);
            number(ui, out_min, tl!("To low"), &mut done);
            number(ui, out_max, tl!("To high"), &mut done);
            done |= ui.checkbox(clamp, tl!("Hold at the ends")).changed();
        }
        NodeKind::Condition { compare, a, b, then_value, else_value } => {
            let labels: Vec<String> = Compare::ALL.iter().map(|c| compare_label(*c)).collect();
            let cur = Compare::ALL.iter().position(|c| c == compare).unwrap_or(0);
            if let Some(i) = pick(ui, ("attr-node-compare", id), tl!("Test"), cur, &labels) {
                *compare = Compare::ALL[i];
                done = true;
            }
            number(ui, a, tl!("A when not linked"), &mut done);
            number(ui, b, tl!("B when not linked"), &mut done);
            number(ui, then_value, tl!("Then"), &mut done);
            number(ui, else_value, tl!("Else"), &mut done);
        }
        NodeKind::Clamp { min, max } => {
            number(ui, min, tl!("Lowest"), &mut done);
            number(ui, max, tl!("Highest"), &mut done);
        }
        NodeKind::Function { func } => {
            let labels: Vec<String> = Func::ALL.iter().map(|f| func_label(*f)).collect();
            let cur = Func::ALL.iter().position(|f| f == func).unwrap_or(0);
            if let Some(i) = pick(ui, ("attr-node-func", id), tl!("Function"), cur, &labels) {
                *func = Func::ALL[i];
                done = true;
            }
        }
        NodeKind::Distance { a, b } => {
            done |= object_pick(ui, ("attr-node-a", id), tl!("From object"), &objects, a);
            done |= object_pick(ui, ("attr-node-b", id), tl!("To object"), &objects, b);
        }
        NodeKind::Number { value } => number(ui, value, tl!("Value"), &mut done),
        NodeKind::Time { frame } => done |= ui.checkbox(frame, tl!("In frames")).changed(),
        NodeKind::ReadVector { object, path } => {
            done |= object_pick(ui, ("attr-node-object", id), tl!("Object"), &objects, object);
            // The vectors the chosen object has: attributes whose last part is x, y or z.
            let mut bases: Vec<String> = object
                .and_then(|o| scene.get(o))
                .map(|o| modelcraft_engine::scene::attr::list(o).into_iter().filter_map(|(p, _)| p.strip_suffix(".x").map(str::to_string)).collect())
                .unwrap_or_default();
            bases.dedup();
            if !bases.is_empty() {
                let cur = bases.iter().position(|p| p == path).unwrap_or(0);
                if let Some(i) = pick(ui, ("attr-node-vector", id), tl!("Vector"), cur, &bases) {
                    *path = bases[i].clone();
                    done = true;
                }
            }
        }
        NodeKind::VectorMath { op, a, b } => {
            let labels: Vec<String> = VecOp::ALL.iter().map(|o| vec_op_label(*o)).collect();
            let cur = VecOp::ALL.iter().position(|o| o == op).unwrap_or(0);
            if let Some(i) = pick(ui, ("attr-node-vecop", id), tl!("Operation"), cur, &labels) {
                *op = VecOp::ALL[i];
                done = true;
            }
            for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                number(ui, &mut a[k], crate::tlf!("A {axis} when not linked", axis = axis), &mut done);
            }
            for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                number(ui, &mut b[k], crate::tlf!("B {axis} when not linked", axis = axis), &mut done);
            }
        }
        NodeKind::VectorMeasure { op, a, b } => {
            let labels: Vec<String> = Measure::ALL.iter().map(|o| measure_label(*o)).collect();
            let cur = Measure::ALL.iter().position(|o| o == op).unwrap_or(0);
            if let Some(i) = pick(ui, ("attr-node-measure", id), tl!("Measure"), cur, &labels) {
                *op = Measure::ALL[i];
                done = true;
            }
            for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                number(ui, &mut a[k], crate::tlf!("A {axis} when not linked", axis = axis), &mut done);
            }
            for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                number(ui, &mut b[k], crate::tlf!("B {axis} when not linked", axis = axis), &mut done);
            }
        }
    });
    (done && k != node.kind).then_some(Command::AttrGraph(GraphCommand::Set { id, node: k }))
}

/// Apply one editor edit: removing and linking go into `batch`, the rest run at once.
fn apply(app: &mut ModelApp, e: Edit, batch: &mut Vec<Command>) {
    match e {
        // The node and its place in one step.
        Edit::Add { kind, pos } => {
            let new = app.doc.scene.attr_graph.next_node_id();
            batch.push(Command::AttrGraph(GraphCommand::Add { kind, node: None }));
            batch.push(Command::AttrGraph(GraphCommand::Place { places: vec![(new, pos)] }));
            app.attr_nodes.editor.selected = Some(new);
        }
        // The node and its links in the same step: its id is known before it is added.
        Edit::AddLinked { kind, pos, from, into } => {
            let new = app.doc.scene.attr_graph.next_node_id();
            batch.push(Command::AttrGraph(GraphCommand::Add { kind, node: None }));
            if let Some((f, o)) = from {
                batch.push(Command::AttrGraph(GraphCommand::Link { from: f, output: o, to: new, input: 0 }));
            }
            if let Some((t, i)) = into {
                batch.push(Command::AttrGraph(GraphCommand::Link { from: new, output: 0, to: t, input: i }));
            }
            batch.push(Command::AttrGraph(GraphCommand::Place { places: vec![(new, pos)] }));
            app.attr_nodes.editor.selected = Some(new);
        }
        Edit::Remove(id) => batch.push(Command::AttrGraph(GraphCommand::Remove { id })),
        Edit::Link(l) => batch.push(Command::AttrGraph(GraphCommand::Link { from: l.from, output: l.output, to: l.to, input: l.input })),
        Edit::Unlink { to, input } => batch.push(Command::AttrGraph(GraphCommand::Unlink { to, input })),
        // Saved with the graph, so a reload and undo keep it.
        Edit::Move { node, pos } => {
            app.attr_nodes.positions.insert(node, pos);
            batch.push(Command::AttrGraph(GraphCommand::Place { places: vec![(node, pos)] }));
        }
        Edit::Mute { node, muted } => batch.push(Command::AttrGraph(GraphCommand::Mute { id: node, muted })),
        Edit::Group(nodes) => batch.push(Command::AttrGraph(GraphCommand::Group { nodes, title: String::new() })),
        Edit::Ungroup(id) => batch.push(Command::AttrGraph(GraphCommand::Ungroup { id })),
        Edit::Look { node, colour, collapsed } => batch.push(Command::AttrGraph(GraphCommand::Look { id: node, colour, collapsed })),
        Edit::Note(n) => batch.push(Command::AttrGraph(GraphCommand::Note { note: stored_note(n) })),
        Edit::RemoveNote(id) => batch.push(Command::AttrGraph(GraphCommand::RemoveNote { id })),
        Edit::Reroute { link, points } => batch.push(Command::AttrGraph(GraphCommand::Reroute { to: link.to, input: link.input, points })),
        Edit::Collapse { group, collapsed } => batch.push(Command::AttrGraph(GraphCommand::SetGroup { id: group, collapsed: Some(collapsed), title: None })),
        Edit::RenameGroup { group, title } => batch.push(Command::AttrGraph(GraphCommand::SetGroup { id: group, collapsed: None, title: Some(title) })),
        Edit::Copy(ids) => app.attr_nodes.clip = Some(copy(&app.doc.scene.attr_graph, &ids, &app.attr_nodes.positions)),
        Edit::Paste { pos } => {
            if let Some(clip) = app.attr_nodes.clip.clone() {
                paste(app, clip, Some(pos));
            }
        }
        Edit::Duplicate(ids) => {
            let clip = copy(&app.doc.scene.attr_graph, &ids, &app.attr_nodes.positions);
            paste(app, clip, None);
        }
    }
}
