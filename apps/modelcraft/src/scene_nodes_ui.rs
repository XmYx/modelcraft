//! Scene Nodes: the scene's objects in the node editor ([`crate::node_editor`]).
//!
//! Each object is a node with a **Parent** input and a **Children** output; a link from one
//! object's Children to another's Parent puts the second under the first. Linking, unlinking,
//! adding (primitives and groups, from the node browser) and removing are the scene's own
//! commands (`reparent`, `add_primitive`, `add_group`, `delete`), so each is one undo step and is
//! journaled. Where a node sits on the canvas is the pane's view only, like the pan and zoom.

use std::collections::{HashMap, HashSet};

use modelcraft_engine::scene::{ObjectId, ObjectKind, Scene};
use modelcraft_engine::{Command, OrganizeCommand};

use crate::actions::{Action, PRIMITIVES};
use crate::app::ModelApp;
use crate::node_editor::{Category, Edit, Entry, GraphSource, Limits, Link, NodeEditor, NodeInfo, PortType};

/// Most objects the window shows as nodes.
pub const MAX_SCENE_NODES: usize = 256;
const SALT: &str = "scene-nodes";

/// The pane's state.
#[derive(Default)]
pub struct SceneNodesUi {
    /// Whether the pane is in the workspace's arrangement (kept by `crate::node_panes::sync`).
    pub open: bool,
    pub editor: NodeEditor,
    /// Where each object's node sits (view only).
    pub positions: HashMap<ObjectId, [f32; 2]>,
    /// Whether the keyboard focus was in the pane last frame (egui drops it on Esc before the
    /// app sees the key).
    had_focus: bool,
    /// Objects copied on the canvas; a paste duplicates the ones that still exist.
    pub clip: Vec<ObjectId>,
}

/// What an object is, for its node's second line.
pub fn kind_text(k: &ObjectKind) -> String {
    match k {
        ObjectKind::Group => tl!("Group"),
        ObjectKind::Mesh { .. } => tl!("Mesh"),
        ObjectKind::SmoothCage { .. } => tl!("Smooth cage"),
        ObjectKind::Deformer { .. } | ObjectKind::PointDeformer { .. } => tl!("Deformer"),
        ObjectKind::Array { .. } => tl!("Array"),
        ObjectKind::Symmetry { .. } => tl!("Symmetry"),
        ObjectKind::Field { .. } => tl!("Field"),
        ObjectKind::Joint { .. } => tl!("Joint"),
        ObjectKind::Skin { .. } => tl!("Skin"),
        ObjectKind::CloneModifier { .. } => tl!("Clone modifier"),
        ObjectKind::Cloner { .. } => tl!("Cloner"),
        ObjectKind::Instance { .. } => tl!("Instance"),
        ObjectKind::Hair { .. } => tl!("Hair"),
        ObjectKind::Sim { .. } => tl!("Simulation"),
        ObjectKind::Generator { .. } | ObjectKind::SplineGenerator { .. } => tl!("Generator"),
        ObjectKind::Light { .. } => tl!("Light"),
        ObjectKind::Camera { .. } => tl!("Camera"),
        ObjectKind::Spline { .. } => tl!("Spline"),
        ObjectKind::Volume { .. } => tl!("Volume"),
    }
}

/// The scene as the node editor sees it.
struct SceneGraph<'a> {
    scene: &'a Scene,
    positions: &'a HashMap<ObjectId, [f32; 2]>,
    clip: &'a [ObjectId],
}

impl GraphSource for SceneGraph<'_> {
    fn nodes(&self) -> Vec<NodeInfo> {
        self.scene
            .objects()
            .iter()
            .take(MAX_SCENE_NODES)
            .map(|o| {
                // The header colour groups the kinds as the Scene panel's View filter does.
                let group = crate::tree_menu::kind_of(&o.kind);
                NodeInfo {
                    id: o.id.0,
                    title: o.name.clone(),
                    kind: kind_text(&o.kind),
                    inputs: vec![tl!("Parent")],
                    outputs: vec![tl!("Children")],
                    // Its saved place, or where the pane first put it.
                    pos: o.node_pos.or_else(|| self.positions.get(&o.id).copied()),
                    category: (group != crate::tree_menu::Kind::Other).then(|| Category { name: group.label(), colour: group as usize }),
                    input_types: vec![PortType::Object],
                    output_types: vec![PortType::Object],
                    ..Default::default()
                }
            })
            .collect()
    }

    fn links(&self) -> Vec<Link> {
        let shown: HashSet<u64> = self.scene.objects().iter().take(MAX_SCENE_NODES).map(|o| o.id.0).collect();
        self.scene
            .objects()
            .iter()
            .take(MAX_SCENE_NODES)
            .filter_map(|o| o.parent.filter(|p| shown.contains(&p.0)).map(|p| Link { from: p.0, output: 0, to: o.id.0, input: 0 }))
            .collect()
    }

    fn can_link(&self, l: &Link) -> bool {
        // An object cannot go under itself or under anything inside it.
        let (parent, child) = (ObjectId(l.from), ObjectId(l.to));
        self.scene.get(parent).is_some() && self.scene.get(child).is_some() && !self.scene.subtree(child).contains(&parent)
    }

    fn can_paste(&self) -> bool {
        self.clip.iter().any(|id| self.scene.get(*id).is_some())
    }

    fn why_not(&self, l: &Link) -> Option<String> {
        if self.can_link(l) {
            return None;
        }
        let name = |id: u64| self.scene.get(ObjectId(id)).map(|o| o.name.clone()).unwrap_or_default();
        Some(crate::tlf!("{child} cannot go under {parent}: {parent} is inside it", child = name(l.to), parent = name(l.from)))
    }

    /// A paste duplicates objects that exist, so a cut one could not come back.
    fn can_cut(&self) -> bool {
        false
    }

    fn catalog(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> =
            PRIMITIVES.iter().map(|p| Entry { id: (*p).to_string(), title: Action::AddPrimitive(p).label(), category: tl!("Primitives") }).collect();
        v.push(Entry { id: "group".into(), title: tl!("Empty Group"), category: tl!("Objects") });
        v
    }
}

/// Show the Scene Nodes pane and put the focus on its canvas.
pub fn toggle(app: &mut ModelApp) {
    crate::node_panes::show_pane(app, crate::node_panes::Host::Scene);
}

/// Esc in the pane, when the canvas does not want the key itself (a link being made, the browser
/// open), stops there; the pane stays.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.scene_nodes;
    s.open && crate::node_panes::escape(&mut s.had_focus, s.editor.wants_escape(), ctx)
}

/// The pane's body: the toolbar and the canvas.
pub fn pane(app: &mut ModelApp, ui: &mut egui::Ui) {
    let area = ui.max_rect();
    let count = app.doc.scene.objects().len();
    {
        let s = &mut app.scene_nodes;
        // Forget the places of objects that are gone (deleted, or undone away).
        if s.positions.len() > count.min(MAX_SCENE_NODES) || s.positions.keys().any(|id| app.doc.scene.get(*id).is_none()) {
            s.positions.retain(|id, _| app.doc.scene.get(*id).is_some());
        }
        // Keep where the editor first placed each node, so nodes stay put as the scene changes;
        // the layout is only worked out on a frame where some object has no place yet.
        if app.doc.scene.objects().iter().take(MAX_SCENE_NODES).any(|o| !s.positions.contains_key(&o.id)) {
            let graph = SceneGraph { scene: &app.doc.scene, positions: &s.positions, clip: &s.clip };
            let placed = crate::node_editor::layout(&graph.nodes(), &graph.links());
            for (id, p) in placed {
                s.positions.entry(ObjectId(id)).or_insert(p);
            }
        }
    }
    let (nodes, links) = {
        let s = &app.scene_nodes;
        let graph = SceneGraph { scene: &app.doc.scene, positions: &s.positions, clip: &s.clip };
        (graph.nodes().len(), graph.links().len())
    };
    crate::node_panes::toolbar(app, ui, crate::node_panes::Host::Scene, nodes, links);
    if count > MAX_SCENE_NODES {
        ui.label(crate::tlf!("Showing the first {n} of {count} objects.", n = MAX_SCENE_NODES, count = count));
    }
    let s = &mut app.scene_nodes;
    let graph = SceneGraph { scene: &app.doc.scene, positions: &s.positions, clip: &s.clip };
    let edits = s.editor.show(ui, SALT, &graph, Limits { max_nodes: MAX_SCENE_NODES, max_links: MAX_SCENE_NODES });
    s.had_focus = crate::node_panes::focus_within(ui, area);
    // One action of the editor (removing a selection, cutting wires, putting a node on a wire)
    // is one undo step.
    let mut removed = Vec::new();
    let mut parents = Vec::new();
    let mut places = Vec::new();
    for e in edits {
        match e {
            Edit::Remove(id) => removed.push(ObjectId(id)),
            Edit::Link(l) => parents.push(Command::Reparent { id: ObjectId(l.to), parent: Some(ObjectId(l.from)) }),
            Edit::Unlink { to, .. } => parents.push(Command::Reparent { id: ObjectId(to), parent: None }),
            // Moves are saved on the objects: one organize command for the whole action.
            Edit::Move { node, pos } => {
                app.scene_nodes.positions.insert(ObjectId(node), pos);
                places.push((ObjectId(node), pos));
            }
            e => apply(app, e),
        }
    }
    if !places.is_empty() {
        app.run(Command::Organize(OrganizeCommand::PlaceNodes { places }));
    }
    if !removed.is_empty() {
        app.run(Command::Delete { ids: removed });
    }
    match parents.len() {
        0 => {}
        1 => {
            if let Some(c) = parents.pop() {
                app.run(c);
            }
        }
        _ => {
            app.run(Command::Batch { label: Some(tl!("Change parents")), commands: parents });
        }
    }
}

/// Duplicate the objects `ids` that still exist as one undo step; their nodes go `at` (canvas
/// units, the top left of their places) or beside the originals, and are selected.
fn duplicate(app: &mut ModelApp, ids: &[ObjectId], at: Option<[f32; 2]>) {
    let ids: Vec<ObjectId> = ids.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect();
    if ids.is_empty() {
        return;
    }
    let before: HashSet<ObjectId> = app.doc.scene.objects().iter().map(|o| o.id).collect();
    let commands = ids.iter().map(|id| Command::Duplicate { id: *id }).collect();
    app.run(Command::Batch { label: Some(tl!("Duplicate")), commands });
    let new: Vec<ObjectId> = app.doc.scene.objects().iter().map(|o| o.id).filter(|id| !before.contains(id)).collect();
    let places: Vec<[f32; 2]> = ids.iter().filter_map(|id| app.scene_nodes.positions.get(id).copied()).collect();
    let corner = places.iter().fold(None, |c: Option<[f32; 2]>, p| Some(c.map_or(*p, |c| [c[0].min(p[0]), c[1].min(p[1])])));
    let shift = match (at, corner) {
        (Some(a), Some(c)) => [a[0] - c[0], a[1] - c[1]],
        _ => [40.0, 40.0],
    };
    // Each duplicate makes one new root (its copied children hang under it), in command order;
    // the children's nodes are placed by the layout.
    let fresh: HashSet<ObjectId> = new.iter().copied().collect();
    let roots: Vec<ObjectId> = new.iter().copied().filter(|n| app.doc.scene.get(*n).and_then(|o| o.parent).is_none_or(|p| !fresh.contains(&p))).collect();
    for (orig, copy) in ids.iter().zip(&roots) {
        if let Some(p) = app.scene_nodes.positions.get(orig).copied() {
            app.scene_nodes.positions.insert(*copy, [p[0] + shift[0], p[1] + shift[1]]);
        }
    }
    app.scene_nodes.editor.selected = new.first().map(|o| o.0);
    app.scene_nodes.editor.selection = new.iter().skip(1).map(|o| o.0).collect();
}

/// Apply one editor edit as a scene command.
fn apply(app: &mut ModelApp, e: Edit) {
    match e {
        // The object and its node's place in one step.
        Edit::Add { kind, pos } => {
            let new = ObjectId(app.doc.scene.fresh_id_peek());
            let cmd = if kind == "group" { Command::AddGroup { name: None } } else { Command::AddPrimitive { kind, name: None, parent: None } };
            let place = Command::Organize(OrganizeCommand::PlaceNodes { places: vec![(new, pos)] });
            app.run(Command::Batch { label: Some(tl!("Add object")), commands: vec![cmd, place] });
            if app.doc.scene.get(new).is_some() {
                app.scene_nodes.positions.insert(new, pos);
            }
        }
        // A new object under the wire's object, and over the object the wire went to, in one step.
        Edit::AddLinked { kind, pos, from, into } => {
            let new = ObjectId(app.doc.scene.fresh_id_peek());
            let add = if kind == "group" { Command::AddGroup { name: None } } else { Command::AddPrimitive { kind, name: None, parent: None } };
            let mut commands = vec![add];
            if let Some((f, _)) = from {
                commands.push(Command::Reparent { id: new, parent: Some(ObjectId(f)) });
            }
            if let Some((t, _)) = into {
                commands.push(Command::Reparent { id: ObjectId(t), parent: Some(new) });
            }
            commands.push(Command::Organize(OrganizeCommand::PlaceNodes { places: vec![(new, pos)] }));
            app.run(Command::Batch { label: Some(tl!("Add linked object")), commands });
            if app.doc.scene.get(new).is_some() {
                app.scene_nodes.positions.insert(new, pos);
                app.scene_nodes.editor.selected = Some(new.0);
            }
        }
        Edit::Remove(id) => {
            app.run(Command::Delete { ids: vec![ObjectId(id)] });
        }
        // In the scene, a group is a group object: the nodes go under a new one, in one step.
        Edit::Group(ids) => {
            let group = ObjectId(app.doc.scene.fresh_id_peek());
            let mut commands = vec![Command::AddGroup { name: None }];
            commands.extend(ids.into_iter().map(|id| Command::Reparent { id: ObjectId(id), parent: Some(group) }));
            app.run(Command::Batch { label: Some(tl!("Group objects")), commands });
        }
        // Scene Nodes shows no frames (`groups` is empty) and keeps no layout tools
        // (`layout_tools` is false), so these never come.
        Edit::Ungroup(_)
        | Edit::Collapse { .. }
        | Edit::RenameGroup { .. }
        | Edit::Look { .. }
        | Edit::Note(_)
        | Edit::RemoveNote(_)
        | Edit::Reroute { .. }
        | Edit::Mute { .. } => {}
        Edit::Copy(ids) => app.scene_nodes.clip = ids.into_iter().map(ObjectId).collect(),
        Edit::Paste { pos } => {
            let clip = app.scene_nodes.clip.clone();
            duplicate(app, &clip, Some(pos));
        }
        Edit::Duplicate(ids) => {
            let ids: Vec<ObjectId> = ids.into_iter().map(ObjectId).collect();
            duplicate(app, &ids, None);
        }
        Edit::Link(l) => {
            app.run(Command::Reparent { id: ObjectId(l.to), parent: Some(ObjectId(l.from)) });
        }
        Edit::Unlink { to, .. } => {
            app.run(Command::Reparent { id: ObjectId(to), parent: None });
        }
        Edit::Move { node, pos } => {
            app.scene_nodes.positions.insert(ObjectId(node), pos);
        }
    }
}
