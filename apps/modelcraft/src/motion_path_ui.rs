//! Editing motion paths and drawing mesh ghosts.
//!
//! Edit Motion Path (Animate menu, palette) shows the paths of the selected moving objects and
//! opens the Motion Path window, which lists the active object's position keys as world
//! positions: typing a number moves that point of the path. While the window is open, a key
//! mark on a path in the viewport can also be dragged on the plane facing the camera. Both run
//! the `anim set_path_point` command, which keys the position on that frame so the object's
//! origin lands there (through animated parents), one undo step per point moved.
//!
//! Ghosts of meshes show the mesh's edges where the object is a few frames before and after the
//! current one. The edges come from the mesh as it is evaluated now (thinned to
//! [`MAX_GHOST_EDGES`]), placed by the object's transform on each ghost frame: a mesh that also
//! changes shape over time is ghosted in its current shape.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Pos2, Rect, RichText};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::anim::AnimCommand;
use modelcraft_engine::scene::anim::TRANSFORM_PATHS;
use modelcraft_engine::scene::{ObjectId, ObjectKind, Scene};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Most edges one mesh ghost draws.
pub const MAX_GHOST_EDGES: usize = 4000;
/// Most path points the window lists.
const MAX_ROWS: usize = 500;
/// How near (points on screen) a press must be to a key mark to grab it.
const REACH: f32 = 10.0;

/// A point of a path being dragged.
pub struct PointDrag {
    id: ObjectId,
    frame: f64,
    from: Vec3,
    to: Vec3,
    before: Box<Scene>,
}

#[derive(Default)]
pub struct State {
    pub open: bool,
    pub focus_pending: bool,
    pub had_focus: bool,
    pub drag: Option<PointDrag>,
    /// Object-space edges of meshes, by object, for ghosts; kept while the object is unchanged.
    pub ghost_edges: HashMap<ObjectId, (u64, Arc<Vec<(Vec3, Vec3)>>)>,
}

pub fn toggle(app: &mut ModelApp) {
    let s = &mut app.path_edit;
    s.open = !s.open;
    s.focus_pending = s.open;
    if s.open {
        app.anim.show_paths = true;
        app.status = tl!("Motion Path shown: type a point's position, or drag a key mark on the path in the viewport");
    } else {
        app.status = tl!("Motion Path hidden");
    }
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.path_edit;
    if s.open && s.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        s.open = false;
        s.had_focus = false;
        app.status = tl!("Motion Path hidden");
        return true;
    }
    false
}

/// The frames of an object's position keys within the playback range.
pub fn key_frames(scene: &Scene, id: ObjectId) -> Vec<f64> {
    let time = scene.anim.time;
    let mut frames: Vec<f64> = Vec::new();
    for path in TRANSFORM_PATHS.iter().take(3) {
        if let Some(c) = scene.anim.curve(id, path) {
            frames.extend(c.keys.iter().map(|k| k.t).filter(|t| *t >= time.start && *t <= time.end));
        }
    }
    frames.sort_by(f64::total_cmp);
    frames.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    frames.truncate(MAX_ROWS);
    frames
}

fn world_at(scene: &Scene, id: ObjectId, frame: f64) -> Vec3 {
    scene.world_matrix_at(id, frame).transform_point3(Vec3::ZERO)
}

fn move_point(app: &mut ModelApp, id: ObjectId, frame: f64, to: Vec3) -> bool {
    app.run(Command::Anim(AnimCommand::SetPathPoint { id, frame, position: to.to_array() }))
}

/// Keep the ghost edges of the selected moving meshes up to date (needs the evaluator).
pub fn prepare(app: &mut ModelApp) {
    if !app.anim.ghosts {
        if !app.path_edit.ghost_edges.is_empty() {
            app.path_edit.ghost_edges.clear();
        }
        return;
    }
    let wanted: Vec<(ObjectId, u64)> = app
        .selection
        .iter()
        .copied()
        .filter(|id| app.doc.scene.moves(*id))
        .filter_map(|id| app.doc.scene.get(id).filter(|o| matches!(o.kind, ObjectKind::Mesh { .. })).map(|o| (id, o.rev)))
        .take(16)
        .collect();
    app.path_edit.ghost_edges.retain(|id, _| wanted.iter().any(|(w, _)| w == id));
    for (id, rev) in wanted {
        if app.path_edit.ghost_edges.get(&id).is_some_and(|(r, _)| *r == rev) {
            continue;
        }
        let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
        let n = mesh.edge_count();
        let every = n.div_ceil(MAX_GHOST_EDGES).max(1);
        let edges: Vec<(Vec3, Vec3)> = (0..n as u32)
            .step_by(every)
            .map(|e| {
                let (a, b) = mesh.edge_vertices(e);
                (mesh.position(a), mesh.position(b))
            })
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .take(MAX_GHOST_EDGES)
            .collect();
        app.path_edit.ghost_edges.insert(id, (rev, Arc::new(edges)));
    }
}

/// The ghost of a mesh at one frame: its edges placed by the object's transform then.
pub fn mesh_ghost(app: &ModelApp, id: ObjectId, frame: f64, color: [f32; 4], out: &mut Vec<([f32; 3], [f32; 3], [f32; 4])>) -> bool {
    let Some((_, edges)) = app.path_edit.ghost_edges.get(&id) else { return false };
    let world = app.doc.scene.world_matrix_at(id, frame);
    out.extend(edges.iter().map(|(a, b)| (world.transform_point3(*a).to_array(), world.transform_point3(*b).to_array(), color)));
    true
}

/// The key marks the viewport can grab: (object, frame, world position).
fn marks(app: &ModelApp) -> Vec<(ObjectId, f64, Vec3)> {
    let scene = &app.doc.scene;
    let mut out = Vec::new();
    for id in app.selection.iter().copied().filter(|id| scene.moves(*id)).take(16) {
        for f in key_frames(scene, id) {
            out.push((id, f, world_at(scene, id, f)));
        }
    }
    out
}

/// Where the pointer is on the plane through `through` that faces the camera.
fn on_plane(app: &ModelApp, view: usize, rect: Rect, at: Pos2, through: Vec3) -> Option<Vec3> {
    let cam = app.views.get(view)?.camera;
    let ray = crate::viewport::world_ray(&cam, rect, at);
    let facing = crate::viewport::world_ray(&cam, rect, rect.center()).dir.normalize_or_zero();
    let along = ray.dir.dot(facing);
    if along.abs() < 1e-6 {
        return None;
    }
    let t = (through - ray.origin).dot(facing) / along;
    let p = ray.origin + ray.dir * t;
    (t.is_finite() && p.is_finite()).then_some(p)
}

/// The viewport's pointer while the Motion Path window is open: grab a key mark and drag it.
/// Returns whether the pointer was used.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if !app.path_edit.open || !app.anim.show_paths {
        return false;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let press = at - resp.drag_delta();
        let hit = marks(app)
            .into_iter()
            .filter_map(|(id, f, p)| crate::viewport::to_screen(&cam, rect, p).map(|s| (s.distance(press), id, f, p)))
            .filter(|(d, ..)| *d <= REACH)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, id, frame, from)) = hit else { return false };
        app.path_edit.drag = Some(PointDrag { id, frame, from, to: from, before: Box::new(app.doc.scene.clone()) });
    }
    let Some(drag) = app.path_edit.drag.as_ref() else {
        // Show which marks can be grabbed.
        let painter = ui.painter_at(rect);
        for (_, _, p) in marks(app) {
            if let Some(s) = crate::viewport::to_screen(&cam, rect, p) {
                painter.circle_stroke(s, 5.0, egui::Stroke::new(1.5, theme::accent()));
            }
        }
        return false;
    };
    let (id, frame, from) = (drag.id, drag.frame, drag.from);
    if resp.dragged_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
        && let Some(to) = on_plane(app, view, rect, at, from)
    {
        // Preview from the scene as it was before the drag.
        let mut scene = app.path_edit.drag.as_ref().map(|d| (*d.before).clone()).unwrap_or_else(|| app.doc.scene.clone());
        let mut out = modelcraft_engine::Outcome::default();
        if modelcraft_engine::anim::apply(&mut scene, &AnimCommand::SetPathPoint { id, frame, position: to.to_array() }, &mut out).is_ok() {
            app.doc.scene = scene;
            if let Some(d) = app.path_edit.drag.as_mut() {
                d.to = to;
            }
        }
    }
    if resp.drag_stopped()
        && let Some(d) = app.path_edit.drag.take()
    {
        app.doc.scene = *d.before;
        if (d.to - d.from).length() > 1e-6 && move_point(app, d.id, d.frame, d.to) {
            app.status = crate::tlf!("Path point at frame {frame} moved", frame = d.frame);
        }
    }
    if let Some(s) = crate::viewport::to_screen(&cam, rect, app.path_edit.drag.as_ref().map_or(from, |d| d.to)) {
        ui.painter_at(rect).circle_filled(s, 5.0, theme::accent());
    }
    true
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    prepare(app);
    if !app.path_edit.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "motion-path",
        egui::Window::new(tl!("Motion Path")).id(egui::Id::unique("motion-path")).open(&mut open).default_width(360.0),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "motion-path", egui::Id::unique("motion-path"));
        body(app, ui);
        let layer = ui.layer_id();
        app.path_edit.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.path_edit.open = false;
        app.path_edit.had_focus = false;
    }
}

fn body(app: &mut ModelApp, ui: &mut egui::Ui) {
    let Some(id) = app.active().filter(|id| app.doc.scene.moves(*id)) else {
        ui.label(RichText::new(tl!("Select an object with position keys to edit its path.")).color(theme::text_dim()));
        return;
    };
    let name = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
    ui.label(
        RichText::new(crate::tlf!("Points of the path of {name}, in world space; drag a mark in the viewport or type a position.", name = name))
            .color(theme::text_dim())
            .small(),
    );
    let frames = key_frames(&app.doc.scene, id);
    if frames.is_empty() {
        ui.label(RichText::new(tl!("It moves with a parent but has no position keys of its own.")).color(theme::text_dim()));
        return;
    }
    let mut first = std::mem::take(&mut app.path_edit.focus_pending);
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for f in frames {
            let at = world_at(&app.doc.scene, id, f);
            ui.horizontal(|ui| {
                ui.label(crate::tlf!("Frame {frame}", frame = f));
                for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                    let field = crate::tlf!("Frame {frame} path point {axis}", frame = f, axis = label);
                    let key = ui.scope_id().with(("path-point", id.0, f.to_bits(), axis));
                    let mut v = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(at[axis]);
                    let r = ui.add(egui::DragValue::new(&mut v).speed(0.01).max_decimals(3));
                    set_name(ui, &r, field);
                    if std::mem::take(&mut first) {
                        r.request_focus();
                    }
                    if r.dragged() {
                        ui.data_mut(|d| d.insert_temp(key, v));
                        continue;
                    }
                    ui.data_mut(|d| d.remove::<f32>(key));
                    if (r.drag_stopped() || r.changed()) && v.is_finite() && (v - at[axis]).abs() > 1e-6 {
                        let mut to = at;
                        to[axis] = v;
                        if move_point(app, id, f, to) {
                            app.status = crate::tlf!("Path point at frame {frame} moved", frame = f);
                        }
                    }
                }
            });
        }
    });
}
