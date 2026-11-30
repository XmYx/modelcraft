//! Attribute Nodes: the scene's attribute graph ([`modelcraft_engine::scene::attr_graph`]) in the
//! node editor ([`crate::node_editor`]).
//!
//! Drivers read an attribute of an object, utility nodes (math, function, clamp, remap,
//! condition, distance, number, time) combine values, and driven nodes write an attribute. Every
//! edit (add, remove, link, unlink, a node's settings) is one `attr_graph` command, so one undo
//! step and journaled. The selected node's settings are under the canvas: combo boxes and number
//! fields with names, so they work from the keyboard. Where a node sits is the window's view only.

use std::collections::{BTreeMap, HashMap, HashSet};

use egui::RichText;
use modelcraft_engine::Command;
use modelcraft_engine::attr_graph::GraphCommand;
use modelcraft_engine::scene::attr_graph::{AttrGraph, Compare, Func, GraphLink, KINDS, MAX_LINKS, MAX_NODES, MathOp, NodeKind};
use modelcraft_engine::scene::{ObjectId, Scene};

use crate::app::ModelApp;
use crate::generator_ui::pick;
use crate::node_editor::{Edit, Entry, GraphSource, Limits, Link, NodeEditor, NodeInfo, Part};
use crate::panels::set_name;
use crate::theme;

const SALT: &str = "attr-nodes";

/// The window's state.
#[derive(Default)]
pub struct AttrNodesUi {
    pub open: bool,
    pub editor: NodeEditor,
    /// Where each node sits (view only).
    pub positions: HashMap<u64, [f32; 2]>,
    had_focus: bool,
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

/// The names of a node's inputs and outputs.
fn ports(kind: &NodeKind) -> (Vec<String>, Vec<String>) {
    let value = || vec![tl!("Value")];
    match kind {
        NodeKind::Driver { .. } | NodeKind::Number { .. } | NodeKind::Time { .. } | NodeKind::Distance { .. } => (vec![], value()),
        NodeKind::Driven { .. } => (value(), vec![]),
        NodeKind::Math { .. } => (vec![tl!("A"), tl!("B")], value()),
        NodeKind::Remap { .. } | NodeKind::Clamp { .. } | NodeKind::Function { .. } => (vec![tl!("Input")], value()),
        NodeKind::Condition { .. } => (vec![tl!("A"), tl!("B"), tl!("Then"), tl!("Else")], value()),
    }
}

/// The scene's graph as the node editor sees it.
struct Source<'a> {
    graph: &'a AttrGraph,
    names: &'a HashMap<ObjectId, String>,
    problems: &'a BTreeMap<u64, String>,
    positions: &'a HashMap<u64, [f32; 2]>,
}

impl Source<'_> {
    /// The node's second line: what it reads or writes, or why it does nothing.
    fn summary(&self, id: u64, kind: &NodeKind) -> String {
        if let Some(p) = self.problems.get(&id) {
            return p.clone();
        }
        let name = |o: &Option<ObjectId>| o.and_then(|o| self.names.get(&o).cloned()).unwrap_or_else(|| tl!("no object"));
        match kind {
            NodeKind::Driver { object, path } | NodeKind::Driven { object, path } => format!("{}.{path}", name(object)),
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
                NodeInfo {
                    id: n.id,
                    title: format!("{} {}", kind_label(n.kind.id()), n.id),
                    kind: self.summary(n.id, &n.kind),
                    inputs,
                    outputs,
                    pos: self.positions.get(&n.id).copied(),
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

    fn catalog(&self) -> Vec<Entry> {
        KINDS
            .iter()
            .map(|k| {
                let category = match *k {
                    "driver" | "driven" => tl!("Attributes"),
                    "number" | "time" | "distance" => tl!("Values"),
                    _ => tl!("Utilities"),
                };
                Entry { id: (*k).to_string(), title: kind_label(k), category }
            })
            .collect()
    }
}

/// Open or close the window; opening puts the focus on its canvas.
pub fn toggle(app: &mut ModelApp) {
    let s = &mut app.attr_nodes;
    s.open = !s.open;
    if s.open {
        s.editor.focus(Part::Canvas);
    }
}

/// Esc closes the window when its canvas or a node has the focus and the editor does not want
/// the key itself.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.attr_nodes;
    if !s.open || s.editor.wants_escape() {
        return false;
    }
    if s.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        s.open = false;
        s.had_focus = false;
        return true;
    }
    false
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.attr_nodes.open {
        return;
    }
    let mut open = true;
    let mut edits = Vec::new();
    let mut settings: Option<Command> = None;
    egui::Window::new(tl!("Attribute Nodes")).id(egui::Id::unique("attr-nodes")).open(&mut open).default_size([820.0, 560.0]).show(ctx, |ui| {
        let names: HashMap<ObjectId, String> = app.doc.scene.objects().iter().map(|o| (o.id, o.name.clone())).collect();
        let problems = modelcraft_engine::attr_graph::problems(&app.doc);
        let s = &mut app.attr_nodes;
        // Keep where the editor first placed each node, and forget nodes that are gone.
        let live: HashSet<u64> = app.doc.scene.attr_graph.nodes.iter().map(|n| n.id).collect();
        s.positions.retain(|id, _| live.contains(id));
        let placed = {
            let src = Source { graph: &app.doc.scene.attr_graph, names: &names, problems: &problems, positions: &s.positions };
            let nodes = src.nodes();
            if nodes.iter().any(|n| n.pos.is_none()) { crate::node_editor::layout(&nodes, &src.links()) } else { HashMap::new() }
        };
        for (id, p) in placed {
            s.positions.entry(id).or_insert(p);
        }
        egui::TopBottomPanel::bottom(egui::Id::unique("attr-node-settings")).resizable(false).show_inside(ui, |ui| {
            settings = node_settings(&app.doc.scene, ui, s.editor.selected);
        });
        let src = Source { graph: &app.doc.scene.attr_graph, names: &names, problems: &problems, positions: &s.positions };
        edits = s.editor.show(ui, SALT, &src, Limits { max_nodes: MAX_NODES, max_links: MAX_LINKS });
        let layer = ui.layer_id();
        s.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.attr_nodes.open = false;
    }
    if let Some(c) = settings {
        app.run(c);
    }
    for e in edits {
        apply(app, e);
    }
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
    let Some(node) = selected.and_then(|id| scene.attr_graph.node(id)) else {
        ui.label(RichText::new(tl!("Select a node to change its settings. Shift+A adds a node.")).color(theme::TEXT_DIM).small());
        return None;
    };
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
    });
    (done && k != node.kind).then(|| Command::AttrGraph(GraphCommand::Set { id, node: k }))
}

/// Apply one editor edit as an `attr_graph` command.
fn apply(app: &mut ModelApp, e: Edit) {
    match e {
        Edit::Add { kind, pos } => {
            let before: HashSet<u64> = app.doc.scene.attr_graph.nodes.iter().map(|n| n.id).collect();
            app.run(Command::AttrGraph(GraphCommand::Add { kind, node: None }));
            if let Some(new) = app.doc.scene.attr_graph.nodes.iter().map(|n| n.id).find(|id| !before.contains(id)) {
                app.attr_nodes.positions.insert(new, pos);
                app.attr_nodes.editor.selected = Some(new);
            }
        }
        Edit::Remove(id) => {
            app.run(Command::AttrGraph(GraphCommand::Remove { id }));
        }
        Edit::Link(l) => {
            app.run(Command::AttrGraph(GraphCommand::Link { from: l.from, output: l.output, to: l.to, input: l.input }));
        }
        Edit::Unlink { to, input } => {
            app.run(Command::AttrGraph(GraphCommand::Unlink { to, input }));
        }
        Edit::Move { node, pos } => {
            app.attr_nodes.positions.insert(node, pos);
        }
    }
}
