//! Retopology mode: draw a new low-poly mesh on top of a reference object (any mesh, a sculpt
//! included). Every point lands on the reference's surface, lifted a little so the new mesh draws
//! above it.
//!
//! With the mode on, a click places a point on the surface (snapped to the new mesh's vertices
//! and edges when near them); four points make a quad, Enter makes a triangle of three. Shift+click
//! beyond a border edge pulls that edge out into a quad; Ctrl+click on a face of the new mesh
//! deletes it. Without the pointer: Retopology Face by Numbers… takes typed points or vertex
//! numbers, Quads from Border Edges extends the selected border edges (a run makes a strip), and
//! Relax on Surface and Snap Points to Surface work on the selected vertices or all of them.
//! Symmetry mirrors everything across X. Each is one `retopo` command, so one undo step.
//!
//! The Polygon Pen (`cut_ui`) also places points one by one; it adds a polygon to the mesh being
//! edited and snaps to that mesh, whereas this mode builds a separate mesh on another object's
//! surface. The by-numbers text format is the pen's (`cut_ui::parse_points`).

use egui::{Color32, Pos2, Rect, Stroke};
use glam::Vec3;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::cut::PenPoint;
use modelcraft_engine::ops::retopo::{self, Corner};
use modelcraft_engine::scene::{ObjectId, ObjectKind, StepOp, pick};
use modelcraft_engine::{Command, RetopoCommand};

use crate::app::{ModelApp, SelectMode};
use crate::panels::set_name;
use crate::theme;
use crate::viewport::{to_screen, world_ray};

/// How near (points on screen) a click snaps to a vertex or an edge of the new mesh.
const SNAP_REACH: f32 = 10.0;
/// How near (points on screen) Shift+click looks for a border edge to extend.
const EDGE_REACH: f32 = 120.0;
/// Most edges the overlay draws.
const MAX_OVERLAY_EDGES: usize = 200_000;
/// Passes of Relax on Surface.
pub const RELAX_PASSES: u32 = 10;

/// The commands of this module (Mesh menu, palette, shortcuts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Turn the mode on (on the selected object) or off.
    Mode,
    /// A face of the points placed so far.
    Face,
    Numbers,
    Extend,
    Relax,
    Project,
    Symmetry,
}

pub const ALL: [Op; 7] = [Op::Mode, Op::Face, Op::Numbers, Op::Extend, Op::Relax, Op::Project, Op::Symmetry];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::Mode => tl!("Retopology Mode"),
            Op::Face => tl!("Retopology Face from Points"),
            Op::Numbers => tl!("Retopology Face by Numbers…"),
            Op::Extend => tl!("Quads from Border Edges"),
            Op::Relax => tl!("Relax on Surface"),
            Op::Project => tl!("Snap Points to Surface"),
            Op::Symmetry => tl!("Retopology Symmetry X"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::Mode => "mesh.retopo",
            Op::Face => "mesh.retopo_face",
            Op::Numbers => "mesh.retopo_numbers",
            Op::Extend => "mesh.retopo_extend",
            Op::Relax => "mesh.retopo_relax",
            Op::Project => "mesh.retopo_project",
            Op::Symmetry => "mesh.retopo_symmetry",
        }
    }
    pub fn default_binding(self) -> Option<&'static str> {
        match self {
            Op::Mode => Some("Model: Alt+Shift+R"),
            _ => None,
        }
    }
}

pub struct NumbersWindow {
    text: String,
    focus_pending: bool,
}

#[derive(Default)]
pub struct State {
    /// The mode has the viewport's pointer.
    pub on: bool,
    /// The object drawn on.
    pub reference: Option<ObjectId>,
    /// The mesh being drawn (made by the first face).
    pub target: Option<ObjectId>,
    /// Corners placed for the next face (points in world space) and where they are.
    pub points: Vec<(Corner, Vec3)>,
    pub symmetry: bool,
    pub numbers: Option<NumbersWindow>,
}

impl State {
    pub fn is_open(&self) -> bool {
        self.on || self.numbers.is_some()
    }
}

fn exists(app: &ModelApp, id: Option<ObjectId>) -> Option<ObjectId> {
    id.filter(|id| app.doc.scene.get(*id).is_some())
}

fn target(app: &ModelApp) -> Option<ObjectId> {
    exists(app, app.modeling.retopo.target).filter(|id| matches!(app.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })))
}

fn reference(app: &ModelApp) -> Option<ObjectId> {
    exists(app, app.modeling.retopo.reference)
}

fn target_mesh(app: &mut ModelApp, id: ObjectId) -> std::sync::Arc<PolyMesh> {
    app.doc.eval.steps_output(&app.doc.scene, id, usize::MAX).mesh
}

/// Pick the reference (and the mesh to continue) from the selection: one object is the
/// reference; with two or more, the first is the retopology mesh and the last the reference.
fn start(app: &mut ModelApp) {
    let sel = app.selection.clone();
    let st = &app.modeling.retopo;
    let (reference, target) = match sel.as_slice() {
        [] => match reference(app) {
            Some(r) => (r, target(app)),
            None => {
                app.status = tl!("Select the object to draw on first");
                return;
            }
        },
        [one] if Some(*one) == st.target && reference(app).is_some() => (st.reference.unwrap_or(*one), Some(*one)),
        [one] if Some(*one) == st.reference => (*one, target(app)),
        [one] => (*one, None),
        [first, .., last] => (*last, Some(*first)),
    };
    if app.doc.eval.evaluate(&app.doc.scene, reference).mesh.face_count() == 0 {
        app.status = tl!("The reference has no faces to draw on");
        return;
    }
    if let Some(t) = target
        && !matches!(app.doc.scene.get(t).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))
    {
        app.status = tl!("The retopology mesh must be a mesh object");
        return;
    }
    // One pointer tool at a time.
    app.modeling.cut.tool = crate::cut_ui::Tool::None;
    let st = &mut app.modeling.retopo;
    st.reference = Some(reference);
    st.target = target;
    st.points.clear();
    st.on = true;
    let name = app.doc.scene.get(reference).map(|o| o.name.clone()).unwrap_or_default();
    app.status = crate::tlf!(
        "Retopology on {name}: click points on the surface (four make a quad, Enter makes a triangle), Shift+click beyond a border edge extends it, Ctrl+click deletes a face. Esc stops.",
        name = name
    );
}

fn stop(app: &mut ModelApp) {
    let st = &mut app.modeling.retopo;
    st.on = false;
    st.points.clear();
    app.status = tl!("Retopology off");
}

/// Run one retopology command; on success the retopology mesh is selected.
fn send(app: &mut ModelApp, cmd: RetopoCommand) -> bool {
    let had = cmd.target();
    if !app.run(Command::Retopo(cmd)) {
        return false;
    }
    let t = if had.is_some() { had } else { app.selection.first().copied() };
    app.modeling.retopo.target = t;
    if let Some(t) = t {
        app.selection = vec![t];
    }
    app.components.clear();
    true
}

/// Run a command of this module.
pub fn run(app: &mut ModelApp, op: Op) {
    match op {
        Op::Mode => {
            if app.modeling.retopo.on {
                stop(app);
            } else {
                start(app);
            }
        }
        Op::Symmetry => {
            let st = &mut app.modeling.retopo;
            st.symmetry = !st.symmetry;
            app.status = if st.symmetry { tl!("Retopology symmetry across X on") } else { tl!("Retopology symmetry off") };
        }
        Op::Face => finish(app),
        Op::Numbers => {
            if reference(app).is_none() {
                start(app);
                if reference(app).is_none() {
                    return;
                }
            }
            app.modeling.retopo.numbers = Some(NumbersWindow { text: String::new(), focus_pending: true });
        }
        Op::Extend | Op::Relax | Op::Project => {
            let (Some(reference), Some(id)) = (reference(app), target(app)) else {
                app.status = tl!("Draw a retopology face first (Retopology Mode)");
                return;
            };
            let symmetry = app.modeling.retopo.symmetry;
            let ids: Vec<u32> = if app.edit_target() == Some(id) { app.components.iter().copied().collect() } else { Vec::new() };
            let cmd = match op {
                Op::Extend => {
                    if app.mode != SelectMode::Edge || ids.is_empty() || app.edit_target() != Some(id) {
                        app.status = tl!("Select border edges of the retopology mesh (edge mode)");
                        return;
                    }
                    RetopoCommand::Extend { id, reference, edges: ids, distance: None, to: None, symmetry, offset: None }
                }
                Op::Relax => {
                    let verts = if app.mode == SelectMode::Vertex { ids } else { Vec::new() };
                    RetopoCommand::Relax { id, reference, verts, iterations: RELAX_PASSES, symmetry, offset: None }
                }
                _ => {
                    let verts = if app.mode == SelectMode::Vertex { ids } else { Vec::new() };
                    RetopoCommand::Project { id, reference, verts, symmetry, offset: None }
                }
            };
            let mode = app.mode;
            if send(app, cmd) {
                // Stay in the mode the command was given in.
                app.mode = mode;
            }
        }
    }
}

/// Make a face of the placed points.
fn finish(app: &mut ModelApp) {
    let Some(reference) = reference(app) else {
        app.status = tl!("Start Retopology Mode on the object to draw on first");
        return;
    };
    let n = app.modeling.retopo.points.len();
    if n < 3 {
        app.status = tl!("A face needs three or four points");
        return;
    }
    let corners: Vec<Corner> = app.modeling.retopo.points.iter().map(|(c, _)| *c).collect();
    let (id, symmetry) = (target(app), app.modeling.retopo.symmetry);
    if send(app, RetopoCommand::Face { id, reference, corners, symmetry, offset: None }) {
        app.modeling.retopo.points.clear();
    }
}

/// The mode's keys, taken before the shortcuts: Escape closes the window, then forgets the placed
/// points, then stops the mode; from the viewport, Enter makes a face of the placed points and
/// Backspace takes the last one back.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if !app.modeling.retopo.is_open() || ctx.text_edit_focused() {
        return false;
    }
    let pressed = |k: egui::Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    if pressed(egui::Key::Escape) {
        let st = &mut app.modeling.retopo;
        if st.numbers.take().is_some() {
            return true;
        }
        if !st.points.is_empty() {
            st.points.clear();
            return true;
        }
        stop(app);
        return true;
    }
    // Enter and Backspace belong to a focused control; the mode takes them only from the viewport.
    let on_viewport = ctx.memory(|m| m.focused()).is_none_or(|f| (0..4usize).any(|i| f == egui::Id::unique(("viewport", i))));
    if !app.modeling.retopo.on || app.modeling.retopo.points.is_empty() || !on_viewport {
        return false;
    }
    if pressed(egui::Key::Enter) {
        finish(app);
        return true;
    }
    if pressed(egui::Key::Backspace) {
        app.modeling.retopo.points.pop();
        return true;
    }
    false
}

// ---------------------------------------------------------------- the pointer

/// Where the view ray under `at` meets the reference, in world space.
fn surface_hit(app: &mut ModelApp, reference: ObjectId, view: usize, rect: Rect, at: Pos2) -> Option<Vec3> {
    let cam = app.views.get(view)?.camera;
    let w = app.doc.scene.world_matrix(reference);
    let inv = w.inverse();
    if !inv.is_finite() {
        return None;
    }
    let m = app.doc.eval.evaluate(&app.doc.scene, reference).mesh;
    let local = world_ray(&cam, rect, at).transformed(inv);
    pick::pick_face(&m, &local).map(|h| w.transform_point3(h.point))
}

/// How far, in world space at `p`, `px` points on screen reach.
fn world_reach(app: &ModelApp, view: usize, rect: Rect, at: Pos2, p: Vec3, px: f32) -> f32 {
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return 0.0 };
    let r = world_ray(&cam, rect, at + egui::vec2(px, 0.0));
    let d = r.dir.normalize_or_zero();
    (p - r.origin).cross(d).length()
}

fn add_point(app: &mut ModelApp, reference: ObjectId, view: usize, rect: Rect, at: Pos2) {
    let Some(p) = surface_hit(app, reference, view, rect, at) else {
        app.status = tl!("Click on the reference's surface");
        return;
    };
    let mut corner = (Corner::Point { p }, p);
    if let Some(t) = target(app) {
        let w = app.doc.scene.world_matrix(t);
        let inv = w.inverse();
        let scale = w.transform_vector3(Vec3::X).length();
        if inv.is_finite() && scale > 0.0 {
            let m = target_mesh(app, t);
            let reach = world_reach(app, view, rect, at, p, SNAP_REACH) / scale;
            corner = match retopo::snap(&m, inv.transform_point3(p), reach) {
                Corner::Vertex { v } => (Corner::Vertex { v }, w.transform_point3(m.position(v))),
                Corner::Point { p: q } => {
                    let q = w.transform_point3(q);
                    (Corner::Point { p: q }, q)
                }
            };
        }
    }
    let st = &mut app.modeling.retopo;
    // A click on the first point closes a face of three.
    if st.points.len() >= 3 && st.points.first().map(|c| c.0) == Some(corner.0) {
        finish(app);
        return;
    }
    if st.points.iter().any(|c| c.0 == corner.0) {
        return;
    }
    st.points.push(corner);
    if st.points.len() >= retopo::MAX_FACE_CORNERS {
        finish(app);
    }
}

/// Shift+click: the border edge of the retopology mesh nearest the click (on screen) is pulled
/// out to where the click lands on the surface.
fn extend_toward(app: &mut ModelApp, reference: ObjectId, view: usize, rect: Rect, at: Pos2) {
    let Some(t) = target(app) else {
        app.status = tl!("Draw a retopology face first");
        return;
    };
    let Some(p) = surface_hit(app, reference, view, rect, at) else {
        app.status = tl!("Click on the reference's surface");
        return;
    };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let m = target_mesh(app, t);
    let w = app.doc.scene.world_matrix(t);
    let mut best: Option<(f32, u32)> = None;
    for e in 0..m.edge_count() as u32 {
        if !m.is_boundary_edge(e) {
            continue;
        }
        let (a, b) = m.edge_vertices(e);
        let (Some(pa), Some(pb)) = (to_screen(&cam, rect, w.transform_point3(m.position(a))), to_screen(&cam, rect, w.transform_point3(m.position(b)))) else {
            continue;
        };
        let ab = pb - pa;
        let s = if ab.length_sq() > 1e-6 { ((at - pa).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        let d = (pa + ab * s).distance(at);
        if d <= EDGE_REACH && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, e));
        }
    }
    let Some((_, e)) = best else {
        app.status = tl!("No border edge of the retopology mesh near the click");
        return;
    };
    let symmetry = app.modeling.retopo.symmetry;
    send(app, RetopoCommand::Extend { id: t, reference, edges: vec![e], distance: None, to: Some(p), symmetry, offset: None });
}

/// Ctrl+click: delete the face of the retopology mesh under the pointer.
fn delete_at(app: &mut ModelApp, view: usize, rect: Rect, at: Pos2) {
    let Some(t) = target(app) else { return };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let inv = app.doc.scene.world_matrix(t).inverse();
    if !inv.is_finite() {
        return;
    }
    let m = target_mesh(app, t);
    let Some(h) = pick::pick_face(&m, &world_ray(&cam, rect, at).transformed(inv)) else {
        app.status = tl!("No retopology face under the pointer");
        return;
    };
    if m.face_count() <= 1 {
        app.status = tl!("The last face stays (delete the object to start again)");
        return;
    }
    if app.run(Command::AddStep { id: t, op: StepOp::DeleteFaces { faces: vec![h.face] } }) {
        app.selection = vec![t];
        app.components.clear();
    }
}

/// Give the mode the pointer. Returns true when it took it.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if !app.modeling.retopo.on {
        return false;
    }
    if resp.clicked_by(egui::PointerButton::Secondary) {
        stop(app);
        return true;
    }
    let Some(reference) = reference(app) else {
        stop(app);
        return false;
    };
    if resp.clicked_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let mods = ui.input(|i| i.modifiers);
        if mods.command {
            delete_at(app, view, rect, at);
        } else if mods.shift {
            extend_toward(app, reference, view, rect, at);
        } else {
            add_point(app, reference, view, rect, at);
        }
    }
    true
}

/// The retopology mesh's edges, the placed points and the line to the pointer.
pub fn overlay(app: &mut ModelApp, painter: &egui::Painter, view: usize, rect: Rect, hover: Option<Pos2>) {
    if !app.modeling.retopo.on {
        return;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    if let Some(t) = target(app) {
        let m = target_mesh(app, t);
        let w = app.doc.scene.world_matrix(t);
        for e in 0..m.edge_count().min(MAX_OVERLAY_EDGES) as u32 {
            let (a, b) = m.edge_vertices(e);
            if let (Some(pa), Some(pb)) = (to_screen(&cam, rect, w.transform_point3(m.position(a))), to_screen(&cam, rect, w.transform_point3(m.position(b)))) {
                let colour = if m.is_boundary_edge(e) { theme::accent() } else { theme::select() };
                painter.line_segment([pa, pb], Stroke::new(1.2, colour));
            }
        }
    }
    let pts: Vec<Pos2> = app.modeling.retopo.points.iter().filter_map(|(_, p)| to_screen(&cam, rect, *p)).collect();
    for w in pts.windows(2) {
        if let [a, b] = w {
            painter.line_segment([*a, *b], Stroke::new(1.5, theme::accent()));
        }
    }
    if let (Some(last), Some(at)) = (pts.last(), hover) {
        painter.line_segment([*last, at], Stroke::new(1.0, theme::text_dim()));
    }
    for p in &pts {
        painter.circle_filled(*p, 3.5, theme::select());
    }
}

// ---------------------------------------------------------------- by numbers

/// Corners from the pen's point text: `v 12` for vertex 12 of the retopology mesh, `x y z` for a
/// point in world space.
pub fn parse_corners(text: &str) -> Result<Vec<Corner>, String> {
    let points = crate::cut_ui::parse_points(text)?;
    if points.len() > retopo::MAX_FACE_CORNERS {
        return Err(crate::tlf!("A face has at most {n} corners", n = retopo::MAX_FACE_CORNERS));
    }
    points
        .into_iter()
        .map(|p| match p {
            PenPoint::Vertex { v } => Ok(Corner::Vertex { v }),
            PenPoint::Position { p } => Ok(Corner::Point { p }),
            PenPoint::Edge { .. } => Err(tl!("Write v 12 for a vertex or x y z for a point")),
        })
        .collect()
}

/// Draw the window of this module.
pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut w) = app.modeling.retopo.numbers.take() else { return };
    let (mut apply, mut cancel) = (false, false);
    egui::Window::new(tl!("Retopology Face by Numbers")).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_TOP, [-12.0, 60.0]).show(ctx, |ui| {
        ui.label(tl!("Three or four corners, one per line (or separated by ;): v 12 for vertex 12 of the retopology mesh, or x y z for a point, which goes onto the surface."));
        let r = ui.add(egui::TextEdit::multiline(&mut w.text).desired_rows(4).desired_width(260.0));
        set_name(ui, &r, tl!("Corners"));
        if w.focus_pending {
            r.request_focus();
            w.focus_pending = false;
        }
        if let Err(e) = parse_corners(&w.text)
            && !w.text.trim().is_empty()
        {
            ui.colored_label(Color32::from_rgb(240, 180, 60), &e);
        }
        let mut sym = app.modeling.retopo.symmetry;
        let r = ui.checkbox(&mut sym, tl!("Symmetry across X"));
        set_name(ui, &r, tl!("Symmetry across X"));
        app.modeling.retopo.symmetry = sym;
        ui.horizontal(|ui| {
            apply |= ui.button(tl!("Apply")).clicked();
            cancel |= ui.button(tl!("Cancel")).clicked();
        });
    });
    if cancel {
        return;
    }
    if apply {
        let Some(reference) = reference(app) else {
            app.status = tl!("Start Retopology Mode on the object to draw on first");
            return;
        };
        match parse_corners(&w.text) {
            Ok(corners) => {
                let (id, symmetry) = (target(app), app.modeling.retopo.symmetry);
                if send(app, RetopoCommand::Face { id, reference, corners, symmetry, offset: None }) {
                    // The window stays for the next face.
                    w.text.clear();
                    w.focus_pending = true;
                }
            }
            Err(e) => app.status = e,
        }
    }
    app.modeling.retopo.numbers = Some(w);
}
