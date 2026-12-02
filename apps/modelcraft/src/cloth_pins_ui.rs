//! Editing cloth pins: the Paint Pin Weights brush in the viewport, the Cloth Pins window, and
//! pinning from the sculpt mask.
//!
//! The brush paints each vertex's soft-pin weight (how firmly it is held where a pin would hold
//! it) toward 1, or toward 0 with Cmd/Ctrl, less toward the edge of the brush. Dabs are measured
//! on the cloth's rest shape, at the vertex under the pointer, so painting works on a cloth that
//! is playing its cache. A stroke is one batch of `sim paint_pins` dabs: one undo step. While the
//! brush is on, the viewport shows every weighted vertex, stronger where the weight is higher.
//! Escape or the right button turns it off. The Cloth Pins window sets the brush and gives the
//! selected vertices a typed weight, with no drag at all.

use egui::{Pos2, Rect};
use glam::Vec3;
use modelcraft_engine::scene::{ObjectId, ObjectKind, pick};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::{Command, SimCommand};

use crate::app::{ModelApp, SelectMode};

/// Dabs are this far apart along a stroke, as a part of the brush radius.
const SPACING: f32 = 0.25;
/// Most weighted vertices drawn while the brush is on.
const MAX_SHOWN: usize = 50_000;

/// The pin brush and the Cloth Pins window.
pub struct PinUi {
    /// The Paint Pin Weights brush is on.
    pub on: bool,
    /// Brush radius in the mesh's units, and how far one dab moves a weight (0 to 1).
    pub radius: f32,
    pub strength: f32,
    /// The Cloth Pins window is open, with the weight it sets.
    pub window: bool,
    pub weight: f32,
    stroke: Option<Stroke>,
}

impl Default for PinUi {
    fn default() -> Self {
        PinUi { on: false, radius: 0.15, strength: 0.5, window: false, weight: 1.0, stroke: None }
    }
}

/// A stroke in progress: its dabs, and the weights as they will be once it is stored.
struct Stroke {
    sim: ObjectId,
    rest: Vec<Vec3>,
    weights: Vec<f32>,
    dabs: Vec<Command>,
    last: Option<Vec3>,
}

fn weights_of(app: &ModelApp, sim: ObjectId) -> Vec<f32> {
    match app.doc.scene.get(sim).map(|o| &o.kind) {
        Some(ObjectKind::Sim { sim }) => match &sim.kind {
            SimKind::Cloth(c) | SimKind::Soft(c) => c.pin_weights.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Switch the brush off.
pub fn stop(app: &mut ModelApp) {
    app.sim.pins.on = false;
    app.sim.pins.stroke = None;
}

/// Switch the brush on or off.
pub fn toggle(app: &mut ModelApp) {
    if app.sim.pins.on {
        stop(app);
        app.status = tl!("Paint Pin Weights off");
        return;
    }
    if crate::cloth_grab_ui::cloth(app).is_none() {
        app.status = tl!("Select a cloth or soft body first");
        return;
    }
    // One cloth tool at a time.
    crate::cloth_grab_ui::stop(app);
    app.sim.pins.on = true;
    app.sim.pins.window = true;
    app.status = tl!("Paint Pin Weights: drag on the cloth to hold it there; Cmd or Ctrl paints the weight away");
}

/// Escape while the brush is on turns it off, and leaves the selection alone.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if !app.sim.pins.on || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    stop(app);
    app.status = tl!("Paint Pin Weights off");
    true
}

/// The cloth vertex under `at`, on the cloth as it shows now.
fn vertex_under(app: &mut ModelApp, mesh: ObjectId, view: usize, rect: Rect, at: Pos2) -> Option<u32> {
    let cam = app.views.get(view)?.camera;
    let world = app.doc.scene.world_matrix(mesh);
    let ray = crate::viewport::world_ray(&cam, rect, at).transformed(world.inverse());
    let m = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh;
    pick::pick_vertex(&m, &ray)
}

/// The brush's share of the viewport's pointer: true when it took it.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if !app.sim.pins.on {
        return false;
    }
    let Some((sim, mesh)) = crate::cloth_grab_ui::cloth(app) else {
        stop(app);
        return false;
    };
    if resp.clicked_by(egui::PointerButton::Secondary) {
        stop(app);
        app.status = tl!("Paint Pin Weights off");
        return true;
    }
    let erase = ui.input(|i| i.modifiers.command);
    let down =
        resp.drag_started_by(egui::PointerButton::Primary) || resp.dragged_by(egui::PointerButton::Primary) || resp.clicked_by(egui::PointerButton::Primary);
    if down
        && app.sim.pins.stroke.as_ref().is_none_or(|s| s.sim != sim)
        && let Ok(rest) = modelcraft_engine::sim::cloth_points(&mut app.doc, sim)
    {
        let mut weights = weights_of(app, sim);
        weights.resize(rest.len(), 0.0);
        app.sim.pins.stroke = Some(Stroke { sim, rest, weights, dabs: Vec::new(), last: None });
    }
    if down
        && let Some(at) = resp.interact_pointer_pos()
        && let Some(v) = vertex_under(app, mesh, view, rect, at)
    {
        let (radius, strength) = (app.sim.pins.radius, app.sim.pins.strength);
        let value = if erase { 0.0 } else { 1.0 };
        if let Some(s) = app.sim.pins.stroke.as_mut()
            && let Some(center) = s.rest.get(v as usize).copied()
            && s.last.is_none_or(|l| l.distance(center) >= radius * SPACING)
        {
            s.last = Some(center);
            // The same falloff the command applies, so the overlay shows what will be stored.
            for (p, w) in s.rest.iter().zip(s.weights.iter_mut()) {
                let d2 = p.distance_squared(center);
                if d2 < radius * radius {
                    let f = 1.0 - d2 / (radius * radius);
                    *w += (value - *w) * strength * f * f;
                }
            }
            s.dabs.push(Command::Sim(SimCommand::PaintPins { id: sim, center: center.to_array(), radius, value, strength }));
        }
    }
    let finished = resp.drag_stopped() || resp.clicked_by(egui::PointerButton::Primary);
    if finished
        && let Some(s) = app.sim.pins.stroke.take()
        && !s.dabs.is_empty()
        && app.run(Command::Batch { label: Some(tl!("Paint pin weights")), commands: s.dabs })
    {
        app.status = tl!("Pin weights painted; bake the cloth to see them hold");
    }
    draw(ui, app, mesh, view, rect);
    resp.hovered() || down || finished
}

/// Every weighted vertex as a dot, stronger where the weight is higher.
fn draw(ui: &egui::Ui, app: &mut ModelApp, mesh: ObjectId, view: usize, rect: Rect) {
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let weights = match &app.sim.pins.stroke {
        Some(s) => s.weights.clone(),
        None => crate::cloth_grab_ui::cloth(app).map(|(sim, _)| weights_of(app, sim)).unwrap_or_default(),
    };
    let world = app.doc.scene.world_matrix(mesh);
    let m = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh;
    let colour = ui.visuals().selection.stroke.color;
    let painter = ui.painter_at(rect);
    for (p, w) in m.positions().iter().zip(&weights).filter(|(_, w)| **w > 0.0).take(MAX_SHOWN) {
        if let Some(s) = crate::viewport::to_screen(&cam, rect, world.transform_point3(*p)) {
            painter.circle_filled(s, 2.0 + 3.0 * w, colour.gamma_multiply(0.25 + 0.75 * w));
        }
    }
}

/// The Cloth Pins window: the brush's radius and strength, and a typed weight for the selected
/// vertices.
pub fn window(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.sim.pins.window {
        return;
    }
    let mut open = true;
    let mut set = false;
    egui::Window::new(tl!("Cloth Pins")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
        let p = &mut app.sim.pins;
        ui.horizontal(|ui| {
            crate::panels::drag(ui, &mut p.radius, 0.005, 0.001..=100.0, tl!("Brush radius"));
            crate::panels::drag(ui, &mut p.strength, 0.01, 0.0..=1.0, tl!("Brush strength"));
        });
        ui.horizontal(|ui| {
            crate::panels::drag(ui, &mut p.weight, 0.01, 0.0..=1.0, tl!("Pin weight"));
            set = ui.button(tl!("Set Weight of Selected Vertices")).clicked();
        });
    });
    if !open {
        app.sim.pins.window = false;
    }
    if set {
        set_selected(app);
    }
}

/// Open the Cloth Pins window.
pub fn open_window(app: &mut ModelApp) {
    app.sim.pins.window = true;
}

/// Give the selected cloth vertices the window's pin weight.
pub fn set_selected(app: &mut ModelApp) {
    let Some((sim, _)) = crate::cloth_grab_ui::cloth(app) else {
        app.status = tl!("Select a cloth or soft body first");
        return;
    };
    if app.mode != SelectMode::Vertex || app.components.is_empty() {
        app.status = tl!("Select cloth vertices in vertex mode first");
        return;
    }
    let vertices: Vec<u32> = app.components.iter().copied().collect();
    app.run(Command::Sim(SimCommand::PinWeights { id: sim, vertices, weight: app.sim.pins.weight }));
}

/// Pin, or release, the vertices the sculpt mask covers.
pub fn pin_masked(app: &mut ModelApp, pin: bool) {
    let Some((sim, _)) = crate::cloth_grab_ui::cloth(app) else {
        app.status = tl!("Select a cloth or soft body first");
        return;
    };
    app.run(Command::Sim(SimCommand::PinMasked { id: sim, pin }));
}
