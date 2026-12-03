//! A deformer's weights per point: the Properties section (fill, set on the selected points,
//! invert, smooth, clear, all from the keyboard) and a brush that paints them in the viewport.
//!
//! A brush stroke is previewed on the scene as it is painted and then run as one batch of
//! `deformer_weights` paint commands, so the whole stroke is one undo step and is journaled (the
//! way the skin weight brush works). While the brush is on, the mesh's points are drawn in the
//! colour of their weight.

use egui::{Pos2, Rect, RichText};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::deformer_weights::{WeightsOp, paint};
use modelcraft_engine::scene::{ObjectId, ObjectKind, Scene};

use crate::app::{ModelApp, SelectMode};
use crate::panels::set_name;
use crate::theme;

/// Most points drawn with their weight while painting.
const MAX_MARKS: usize = 30_000;

/// The weight brush while it is on.
pub struct Brush {
    pub deformer: ObjectId,
    pub radius: f32,
    pub strength: f32,
    /// Whether the stroke under way takes weight away.
    subtract: bool,
    stroke: Option<Stroke>,
}

struct Stroke {
    before: Box<Scene>,
    dabs: Vec<[f32; 3]>,
    last: Vec3,
}

fn mesh_of(scene: &Scene, deformer: ObjectId) -> Option<ObjectId> {
    let o = scene.get(deformer)?;
    matches!(o.kind, ObjectKind::Deformer { .. }).then_some(())?;
    o.parent.filter(|m| matches!(scene.get(*m).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })))
}

fn weights_of(scene: &Scene, deformer: ObjectId) -> Option<std::sync::Arc<Vec<f32>>> {
    match scene.get(deformer).map(|o| &o.kind) {
        Some(ObjectKind::Deformer { weights, .. }) => weights.clone(),
        _ => None,
    }
}

/// Switch the brush on for `deformer`, or off.
pub fn toggle(app: &mut ModelApp, deformer: Option<ObjectId>) {
    if app.deform_brush.is_some() {
        finish_stroke(app);
        app.deform_brush = None;
        app.status = tl!("Weight brush off");
        return;
    }
    let Some(d) = deformer.filter(|d| mesh_of(&app.doc.scene, *d).is_some()) else {
        app.status = tl!("Select a deformer inside a mesh to paint its weights");
        return;
    };
    let radius = mesh_of(&app.doc.scene, d)
        .map(|m| {
            let (lo, hi) = app.doc.eval.steps_output(&app.doc.scene, m, usize::MAX).mesh.bounds();
            ((hi - lo).length() * 0.1).max(1e-3)
        })
        .filter(|r| r.is_finite())
        .unwrap_or(0.25);
    app.deform_brush = Some(Brush { deformer: d, radius, strength: 0.25, subtract: false, stroke: None });
    app.status = tl!("Painting deformer weights: drag on the mesh, hold the command key to take weight away. Escape stops.");
}

/// Run the stroke's dabs as one batch command (one undo step) after taking the preview back.
fn finish_stroke(app: &mut ModelApp) {
    let Some(b) = app.deform_brush.as_mut() else { return };
    let Some(s) = b.stroke.take() else { return };
    let (id, radius, strength) = (b.deformer, b.radius, if b.subtract { -b.strength } else { b.strength });
    app.doc.scene = *s.before;
    if s.dabs.is_empty() {
        return;
    }
    let commands = s.dabs.into_iter().map(|center| Command::DeformerWeights { id, op: WeightsOp::Paint { center, radius, strength } }).collect();
    app.run(Command::Batch { label: Some("Paint deformer weights".into()), commands });
}

/// One dab at a viewport position: the mesh point under the pointer, measured before the
/// deformers, is the centre. Returns whether the mesh was hit.
fn dab(app: &mut ModelApp, view: usize, rect: Rect, at: Pos2, subtract: bool) -> bool {
    let Some(b) = app.deform_brush.as_ref() else { return false };
    let (id, radius, strength) = (b.deformer, b.radius, if subtract { -b.strength } else { b.strength });
    let Some(mesh) = mesh_of(&app.doc.scene, id) else { return false };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    let world = app.doc.scene.world_matrix(mesh);
    let ray = crate::viewport::world_ray(&cam, rect, at).transformed(world.inverse());
    let shown = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh;
    let Some(hit) = modelcraft_engine::scene::pick::pick_face(&shown, &ray) else { return false };
    let nearest = shown.face_vertices(hit.face).min_by(|a, b| shown.position(*a).distance(hit.point).total_cmp(&shown.position(*b).distance(hit.point)));
    let base = app.doc.eval.steps_output(&app.doc.scene, mesh, usize::MAX).mesh;
    let Some(center) = nearest.and_then(|v| base.positions().get(v as usize)).copied() else { return false };
    let before = app.doc.scene.clone();
    let Some(b) = app.deform_brush.as_mut() else { return false };
    b.subtract = subtract;
    let s = b.stroke.get_or_insert_with(|| Stroke { before: Box::new(before), dabs: Vec::new(), last: Vec3::splat(f32::MAX) });
    // Dabs a quarter of the radius apart, however fast the pointer moves.
    if !s.dabs.is_empty() && s.last.distance(center) < radius * 0.25 {
        return true;
    }
    s.last = center;
    s.dabs.push(center.to_array());
    // Preview on the scene, without an undo step.
    let n = base.vertex_count();
    let mut w = weights_of(&app.doc.scene, id).filter(|w| w.len() == n).map_or_else(|| vec![1.0; n], |w| (*w).clone());
    paint(&mut w, base.positions(), center, radius, strength);
    if let Ok(o) = app.doc.scene.edit(id)
        && let ObjectKind::Deformer { weights, .. } = &mut o.kind
    {
        *weights = Some(std::sync::Arc::new(w));
    }
    true
}

/// Pointer input while the brush is on. Returns `true` when it took the input.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    let Some(b) = app.deform_brush.as_ref() else { return false };
    if mesh_of(&app.doc.scene, b.deformer).is_none() {
        app.deform_brush = None;
        return false;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || resp.clicked_by(egui::PointerButton::Secondary) {
        toggle(app, None);
        return true;
    }
    let subtract = ui.input(|i| i.modifiers.command);
    let down =
        resp.dragged_by(egui::PointerButton::Primary) || resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked_by(egui::PointerButton::Primary);
    if down && let Some(at) = resp.interact_pointer_pos() {
        dab(app, view, rect, at, subtract);
    }
    if resp.drag_stopped() || resp.clicked_by(egui::PointerButton::Primary) {
        finish_stroke(app);
    }
    draw(app, ui, view, rect);
    if let Some(at) = resp.hover_pos() {
        ui.painter_at(rect).circle_stroke(at, 14.0, egui::Stroke::new(1.5, if subtract { theme::axis_z() } else { theme::accent() }));
    }
    true
}

/// The mesh's points in the colour of their weight.
fn draw(app: &mut ModelApp, ui: &egui::Ui, view: usize, rect: Rect) {
    let Some(b) = app.deform_brush.as_ref() else { return };
    let id = b.deformer;
    let Some(mesh) = mesh_of(&app.doc.scene, id) else { return };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let world = app.doc.scene.world_matrix(mesh);
    let shown = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh;
    let w = weights_of(&app.doc.scene, id);
    let painter = ui.painter_at(rect);
    let n = shown.vertex_count();
    let step = n.div_ceil(MAX_MARKS).max(1);
    for v in (0..n).step_by(step) {
        let weight = w.as_ref().filter(|w| w.len() == n).and_then(|w| w.get(v).copied()).unwrap_or(1.0);
        if let Some(p) = crate::viewport::to_screen(&cam, rect, world.transform_point3(shown.position(v as u32))) {
            painter.circle_filled(p, 2.5, crate::soft_ui::weight_color(weight.max(0.02)));
        }
    }
}

/// The weights section of a deformer's Properties.
pub fn section(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    if mesh_of(&app.doc.scene, id).is_none() {
        return;
    }
    egui::CollapsingHeader::new(tl!("Point weights")).id_salt(("deformer-weights", id.0)).show(ui, |ui| {
        let w = weights_of(&app.doc.scene, id);
        let note = match &w {
            None => tl!("Every point takes the full move."),
            Some(w) => crate::tlf!("Weights painted for {count} points.", count = w.len()),
        };
        ui.label(RichText::new(note).color(theme::text_dim()).small());
        let key = egui::Id::unique(("deformer-weights-value", id.0));
        let mut value = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(1.0);
        ui.horizontal(|ui| {
            let name = tl!("Weight");
            ui.label(name.clone());
            let r = ui.add(egui::DragValue::new(&mut value).speed(0.01).range(0.0..=1.0));
            set_name(ui, &r, name);
        });
        ui.data_mut(|d| d.insert_temp(key, value));
        let on_points = app.mode != SelectMode::Object && !app.components.is_empty();
        let mut run: Option<WeightsOp> = None;
        let mut set_points = false;
        ui.horizontal_wrapped(|ui| {
            let button = |ui: &mut egui::Ui, label: String, enabled: bool| -> bool {
                let r = ui.add_enabled(enabled, egui::Button::new(label.clone()));
                set_name(ui, &r, label);
                r.clicked()
            };
            if button(ui, tl!("Fill"), true) {
                run = Some(WeightsOp::Fill { value });
            }
            set_points = button(ui, tl!("Set on Selected Points"), on_points);
            if button(ui, tl!("Invert"), w.is_some()) {
                run = Some(WeightsOp::Invert);
            }
            if button(ui, tl!("Smooth"), w.is_some()) {
                run = Some(WeightsOp::Smooth { passes: 2 });
            }
            if button(ui, tl!("Clear"), w.is_some()) {
                run = Some(WeightsOp::Clear);
            }
        });
        if set_points {
            run = Some(WeightsOp::Set { points: app.component_vertices(), value });
        }
        let painting = app.deform_brush.as_ref().is_some_and(|b| b.deformer == id);
        let label = if painting { tl!("Stop Painting") } else { tl!("Paint Weights") };
        let r = ui.button(label.clone());
        set_name(ui, &r, label);
        if r.clicked() {
            toggle(app, Some(id));
        }
        if let Some(b) = app.deform_brush.as_mut().filter(|b| b.deformer == id) {
            ui.horizontal(|ui| {
                for (v, name, max) in [(&mut b.radius, tl!("Brush radius"), 1e5), (&mut b.strength, tl!("Brush strength"), 1.0)] {
                    ui.label(name.clone());
                    let r = ui.add(egui::DragValue::new(v).speed(0.005).range(0.001..=max));
                    set_name(ui, &r, name);
                }
            });
        }
        if let Some(op) = run {
            app.run(Command::DeformerWeights { id, op });
        }
    });
}
