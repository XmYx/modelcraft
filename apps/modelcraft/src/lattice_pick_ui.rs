//! Picking and dragging a lattice's control points in the viewport. While the tool is on for the
//! selected lattice, every control point is drawn as a handle; a click picks the nearest one
//! (Shift adds or removes it), and dragging a picked point moves every picked point across the
//! view, one `edit_lattice` step when the drag ends. The same points are edited by number in the
//! lattice's Properties section, so nothing here needs a pointer. Escape or a right click ends
//! the tool.

use egui::Rect;
use glam::{Mat4, Vec3};
use modelcraft_engine::scene::pick::Ray;
use modelcraft_engine::scene::point_deform::PointDeformer;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, RigCommand};

use crate::app::ModelApp;
use crate::theme;

/// The tool's state: the lattice, its picked points and a drag in progress (where it started on
/// screen).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LatticeEdit {
    pub id: ObjectId,
    pub picked: Vec<u32>,
    pub drag_from: Option<egui::Pos2>,
}

/// A point counts as under the pointer within this angle of the view ray (about one degree).
const PICK_ANGLE: f32 = 0.02;

/// The control points of lattice `id` in world space.
pub fn world_points(app: &ModelApp, id: ObjectId) -> Option<Vec<Vec3>> {
    let o = app.doc.scene.get(id)?;
    let ObjectKind::PointDeformer { deformer: PointDeformer::Lattice { points, .. } } = &o.kind else { return None };
    let world = app.doc.scene.world_matrix(id);
    Some(points.iter().map(|p| world.transform_point3(*p)).collect())
}

/// Switch the tool on for the selected lattice, or off.
pub fn toggle(app: &mut ModelApp) {
    if app.lattice_edit.take().is_some() {
        app.status = tl!("Lattice point editing off");
        return;
    }
    let Some(id) = app.selection.last().copied().filter(|id| world_points(app, *id).is_some()) else {
        app.status = tl!("Select a lattice to edit its points in the viewport");
        return;
    };
    app.lattice_edit = Some(LatticeEdit { id, picked: Vec::new(), drag_from: None });
    app.status = tl!("Click lattice points to pick them (Shift adds), drag to move them. Escape stops.");
}

/// The control point of lattice `id` nearest a world ray, within a degree of it.
pub fn point_at(app: &ModelApp, id: ObjectId, ray: &Ray) -> Option<u32> {
    let pts = world_points(app, id)?;
    let dir = ray.dir.normalize_or_zero();
    // The closest to the ray's line wins; between points equally close (one behind the other),
    // the nearest to the eye.
    let mut best: Option<(f32, f32, u32)> = None;
    for (i, p) in pts.iter().enumerate() {
        let t = (*p - ray.origin).dot(dir);
        if t <= 0.0 {
            continue;
        }
        let off = (*p - (ray.origin + dir * t)).length() / t;
        let better = |(b, bt, _): (f32, f32, u32)| off < b - 1e-6 || (off <= b + 1e-6 && t < bt);
        if off < PICK_ANGLE && best.is_none_or(better) {
            best = Some((off, t, i as u32));
        }
    }
    best.map(|(_, _, i)| i)
}

/// Pick point `i`: alone, or added to (or taken from) the picked points with `add`.
pub fn pick(edit: &mut LatticeEdit, i: u32, add: bool) {
    if !add {
        edit.picked = vec![i];
    } else if let Some(at) = edit.picked.iter().position(|p| *p == i) {
        edit.picked.remove(at);
    } else {
        edit.picked.push(i);
    }
}

/// Move the picked points of lattice `id` by `world` (a world-space offset): one undo step.
pub fn move_picked(app: &mut ModelApp, id: ObjectId, picked: &[u32], world: Vec3) -> bool {
    if picked.is_empty() || !world.is_finite() {
        return false;
    }
    let to_local: Mat4 = app.doc.scene.world_matrix(id).inverse();
    let local = to_local.transform_vector3(world);
    if !local.is_finite() {
        return false;
    }
    app.run(Command::Rig(RigCommand::EditLattice { id, points: picked.to_vec(), translate: Some(local.to_array()), to: None, reset: false, linear: None }))
}

/// Where the ray through `at` meets the plane through `through` facing the camera.
fn on_view_plane(cam: &modelcraft_render::Camera, rect: Rect, at: egui::Pos2, through: Vec3) -> Option<Vec3> {
    let ray = crate::viewport::world_ray(cam, rect, at);
    let normal = crate::viewport::world_ray(cam, rect, rect.center()).dir.normalize_or_zero();
    let den = ray.dir.dot(normal);
    if den.abs() < 1e-9 {
        return None;
    }
    let t = (through - ray.origin).dot(normal) / den;
    let p = ray.origin + ray.dir * t;
    p.is_finite().then_some(p)
}

/// Pointer input while the tool is on. Returns `true` when it took the input.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    let Some(mut edit) = app.lattice_edit.clone() else { return false };
    let Some(points) = world_points(app, edit.id) else {
        app.lattice_edit = None;
        return false;
    };
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || resp.clicked_by(egui::PointerButton::Secondary) {
        toggle(app);
        return true;
    }
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return true };
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.clicked_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let ray = crate::viewport::world_ray(&cam, rect, at);
        match point_at(app, edit.id, &ray) {
            Some(i) => pick(&mut edit, i, shift),
            None if !shift => edit.picked.clear(),
            None => {}
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let start = at - resp.drag_delta();
        let ray = crate::viewport::world_ray(&cam, rect, start);
        if let Some(i) = point_at(app, edit.id, &ray) {
            if !edit.picked.contains(&i) {
                pick(&mut edit, i, shift);
            }
            edit.drag_from = Some(start);
        }
    }
    // The offset of the drag so far, across the view at the depth of the picked points.
    let centre = {
        let sel: Vec<Vec3> = edit.picked.iter().filter_map(|i| points.get(*i as usize).copied()).collect();
        (!sel.is_empty()).then(|| sel.iter().copied().sum::<Vec3>() / sel.len() as f32)
    };
    let offset = match (edit.drag_from, resp.interact_pointer_pos(), centre) {
        (Some(from), Some(now), Some(c)) => match (on_view_plane(&cam, rect, from, c), on_view_plane(&cam, rect, now, c)) {
            (Some(a), Some(b)) => b - a,
            _ => Vec3::ZERO,
        },
        _ => Vec3::ZERO,
    };
    if resp.drag_stopped() && edit.drag_from.is_some() {
        edit.drag_from = None;
        let (id, picked) = (edit.id, edit.picked.clone());
        app.lattice_edit = Some(edit.clone());
        move_picked(app, id, &picked, offset);
    } else {
        app.lattice_edit = Some(edit.clone());
    }
    // Every control point as a handle; the picked ones filled, and shown where a drag takes them.
    let painter = ui.painter_at(rect);
    for (i, p) in points.iter().enumerate() {
        let on = edit.picked.contains(&(i as u32));
        let at = if on && edit.drag_from.is_some() { *p + offset } else { *p };
        if let Some(s) = crate::viewport::to_screen(&cam, rect, at) {
            if on {
                painter.circle_filled(s, 5.0, theme::accent());
            }
            painter.circle_stroke(s, 5.0, egui::Stroke::new(1.5, if on { theme::accent() } else { theme::text_dim() }));
        }
    }
    true
}
