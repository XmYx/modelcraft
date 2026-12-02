//! Grabbing cloth: the Grab Cloth viewport tool and the Move Cloth Vertices window.
//!
//! A drag on the cloth takes hold of the vertex under the pointer (and its neighbours within the
//! falloff radius) at the current frame. While the timeline plays, every frame it passes records
//! where the pointer pulls them; otherwise the pull is spread over [`DRAG_FRAMES`] frames. On
//! release the drag becomes one `sim grab` command (one undo step), and the cloth is baked again
//! so it plays the grab back: it falls freely after the grab, or stays held where it ended when
//! Shift is down at release. Escape or the right button drops a drag. Move Cloth Vertices does
//! the same from typed numbers, for the selected vertices.

use egui::{Pos2, Rect};
use glam::Vec3;
use modelcraft_engine::scene::{ObjectId, ObjectKind, pick};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::cloth::{ClothGrab, MAX_GRAB_FRAMES, MAX_GRAB_OFFSET, MAX_GRAB_RADIUS};
use modelcraft_engine::{Command, SimCommand};

use crate::app::{ModelApp, SelectMode};

/// Frames a drag made while the timeline is stopped is spread over.
pub const DRAG_FRAMES: u32 = 12;

/// The grab tool and the move window.
pub struct GrabUi {
    /// The Grab Cloth tool is on.
    pub on: bool,
    /// Falloff radius of drags and typed moves, metres.
    pub radius: f32,
    /// The Move Cloth Vertices window is open, with its fields.
    pub window: bool,
    pub offset: [f32; 3],
    pub frames: u32,
    pub hold: bool,
    drag: Option<Drag>,
}

impl Default for GrabUi {
    fn default() -> Self {
        GrabUi { on: false, radius: 0.1, window: false, offset: [0.0, 0.5, 0.0], frames: DRAG_FRAMES, hold: false, drag: None }
    }
}

/// A drag in progress.
struct Drag {
    sim: ObjectId,
    vertex: u32,
    /// Where the vertex was when the drag took hold, world space.
    anchor: Vec3,
    start: f64,
    /// The frame the last offset was recorded at, and the offsets so far (one per frame).
    last_frame: f64,
    path: Vec<[f32; 3]>,
    /// The latest pull.
    offset: Vec3,
    played: bool,
}

/// The cloth or soft body of the active object: (simulation, its mesh).
pub(crate) fn cloth(app: &ModelApp) -> Option<(ObjectId, ObjectId)> {
    let sim = crate::sim_ui::current(app)?;
    let o = app.doc.scene.get(sim)?;
    match &o.kind {
        ObjectKind::Sim { sim: s } if matches!(s.kind, SimKind::Cloth(_) | SimKind::Soft(_)) => Some((sim, o.parent?)),
        _ => None,
    }
}

/// Switch the Grab Cloth tool off.
pub fn stop(app: &mut ModelApp) {
    app.sim.grab.on = false;
    app.sim.grab.drag = None;
}

/// Switch the Grab Cloth tool on or off.
pub fn toggle(app: &mut ModelApp) {
    if app.sim.grab.on {
        app.sim.grab.on = false;
        app.sim.grab.drag = None;
        app.status = tl!("Grab Cloth off");
        return;
    }
    if cloth(app).is_none() {
        app.status = tl!("Select a cloth or soft body first");
        return;
    }
    // One cloth tool at a time.
    crate::cloth_pins_ui::stop(app);
    app.sim.grab.on = true;
    app.status = tl!("Grab Cloth: drag the cloth to pull it, while the timeline plays or not; hold Shift when letting go to pin it there");
}

/// Open the Move Cloth Vertices window.
pub fn open_window(app: &mut ModelApp) {
    app.sim.grab.window = true;
}

/// Record the grab and bake the cloth again so it plays it back.
fn commit(app: &mut ModelApp, sim: ObjectId, grab: ClothGrab) {
    if app.run(Command::Sim(SimCommand::Grab { id: sim, grab })) {
        crate::sim_ui::act(app, crate::sim_ui::SimAction::Bake);
    }
}

/// A point on the plane facing the camera through `through`, under `at`.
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

/// The cloth vertex under `at` and where it is now, world space.
fn pick_vertex(app: &mut ModelApp, mesh: ObjectId, view: usize, rect: Rect, at: Pos2) -> Option<(u32, Vec3)> {
    let cam = app.views.get(view)?.camera;
    let world = app.doc.scene.world_matrix(mesh);
    let ray = crate::viewport::world_ray(&cam, rect, at).transformed(world.inverse());
    let m = app.doc.eval.evaluate(&app.doc.scene, mesh).mesh;
    let v = pick::pick_vertex(&m, &ray)?;
    let p = world.transform_point3(*m.positions().get(v as usize)?);
    p.is_finite().then_some((v, p))
}

/// The right button or Escape: drop the drag in progress, or switch the tool off.
fn drop_or_stop(app: &mut ModelApp) {
    if app.sim.grab.drag.take().is_some() {
        app.status = tl!("Grab dropped");
    } else {
        app.sim.grab.on = false;
        app.status = tl!("Grab Cloth off");
    }
}

/// Escape while the tool is on is the tool's: it drops the drag or the tool, not the selection.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if !app.sim.grab.on || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    drop_or_stop(app);
    true
}

/// The tool's share of the viewport's pointer: true when it took it.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    if !app.sim.grab.on {
        return false;
    }
    let Some((sim, mesh)) = cloth(app) else {
        app.sim.grab.on = false;
        app.sim.grab.drag = None;
        return false;
    };
    if resp.clicked_by(egui::PointerButton::Secondary) {
        drop_or_stop(app);
        return true;
    }
    let frame = app.doc.scene.anim.frame;
    let playing = app.anim.playback.playing;
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        app.sim.grab.drag = pick_vertex(app, mesh, view, rect, at).map(|(vertex, anchor)| Drag {
            sim,
            vertex,
            anchor,
            start: frame,
            last_frame: frame,
            path: vec![[0.0; 3]],
            offset: Vec3::ZERO,
            played: false,
        });
        if app.sim.grab.drag.is_none() {
            app.status = tl!("Drag on the cloth itself to grab it");
        }
        return true;
    }
    let Some(mut drag) = app.sim.grab.drag.take() else { return resp.hovered() || resp.dragged() };
    if drag.sim != sim {
        return false;
    }
    if let Some(at) = resp.interact_pointer_pos()
        && let Some(p) = on_plane(app, view, rect, at, drag.anchor)
    {
        drag.offset = (p - drag.anchor).clamp_length_max(MAX_GRAB_OFFSET);
    }
    // One offset for every frame the timeline has passed since the last one.
    if playing && frame > drag.last_frame {
        let frames = ((frame - drag.last_frame).round() as usize).min(MAX_GRAB_FRAMES);
        for _ in 0..frames {
            if drag.path.len() < MAX_GRAB_FRAMES {
                drag.path.push(drag.offset.to_array());
            }
        }
        drag.last_frame = frame;
        drag.played = true;
    }
    draw(ui, app, view, rect, &drag);
    if resp.drag_stopped() {
        // Shift down as the button comes up holds the grab there.
        let hold = ui.input(|i| {
            i.modifiers.shift || i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: false, modifiers, .. } if modifiers.shift))
        });
        let radius = app.sim.grab.radius;
        let grab = if drag.played {
            if drag.path.len() < MAX_GRAB_FRAMES {
                drag.path.push(drag.offset.to_array());
            }
            ClothGrab { vertices: vec![drag.vertex], radius, start: drag.start, path: drag.path, hold }
        } else {
            ClothGrab::linear(vec![drag.vertex], radius, drag.start, drag.offset.to_array(), DRAG_FRAMES, hold)
        };
        commit(app, sim, grab);
        return true;
    }
    app.sim.grab.drag = Some(drag);
    true
}

/// The pull: a line from where the vertex was taken to where it is pulled, and the falloff ring.
fn draw(ui: &egui::Ui, app: &ModelApp, view: usize, rect: Rect, drag: &Drag) {
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let colour = ui.visuals().selection.stroke.color;
    let end = drag.anchor + drag.offset;
    let (Some(a), Some(b)) = (crate::viewport::to_screen(&cam, rect, drag.anchor), crate::viewport::to_screen(&cam, rect, end)) else { return };
    let painter = ui.painter_at(rect);
    painter.line_segment([a, b], egui::Stroke::new(2.0, colour));
    painter.circle_filled(b, 4.0, colour);
    let side = (cam.eye() - end).cross(Vec3::Y).normalize_or_zero() * app.sim.grab.radius;
    if let Some(r) = crate::viewport::to_screen(&cam, rect, end + side).map(|p| p.distance(b))
        && r > 1.0
    {
        painter.circle_stroke(b, r, egui::Stroke::new(1.0, colour));
    }
}

/// The Move Cloth Vertices window: offset, frames, falloff and hold for the selected vertices,
/// from the current frame.
pub fn window(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.sim.grab.window {
        return;
    }
    let mut open = true;
    let mut go = false;
    egui::Window::new(tl!("Move Cloth Vertices")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
        let g = &mut app.sim.grab;
        ui.label(tl!("Pulls the selected cloth vertices from the current frame; the cloth is baked again."));
        ui.horizontal(|ui| {
            for (k, name) in [tl!("Offset X"), tl!("Offset Y"), tl!("Offset Z")].into_iter().enumerate() {
                crate::panels::drag(ui, &mut g.offset[k], 0.01, -MAX_GRAB_OFFSET..=MAX_GRAB_OFFSET, name);
            }
        });
        ui.horizontal(|ui| {
            crate::sim_ui::count(ui, &mut g.frames, 1..=(MAX_GRAB_FRAMES - 1) as u32, tl!("Over frames"));
        });
        ui.horizontal(|ui| {
            crate::panels::drag(ui, &mut g.radius, 0.01, 0.0..=MAX_GRAB_RADIUS, tl!("Falloff radius"));
        });
        ui.checkbox(&mut g.hold, tl!("Hold at the end"));
        ui.horizontal(|ui| {
            go = ui.button(tl!("Pull Vertices")).clicked();
            if ui.button(tl!("Cancel")).clicked() {
                g.window = false;
            }
        });
    });
    if !open {
        app.sim.grab.window = false;
    }
    if go {
        move_selected(app);
    }
}

/// Pull the selected cloth vertices by the window's numbers.
pub fn move_selected(app: &mut ModelApp) {
    let Some((sim, _)) = cloth(app) else {
        app.status = tl!("Select a cloth or soft body first");
        return;
    };
    if app.mode != SelectMode::Vertex || app.components.is_empty() {
        app.status = tl!("Select cloth vertices in vertex mode first");
        return;
    }
    let g = &app.sim.grab;
    let vertices: Vec<u32> = app.components.iter().copied().collect();
    let grab = ClothGrab::linear(vertices, g.radius, app.doc.scene.anim.frame, g.offset, g.frames, g.hold);
    app.sim.grab.window = false;
    commit(app, sim, grab);
}

/// Remove every grab of the selected cloth.
pub fn clear(app: &mut ModelApp) {
    let Some((sim, _)) = cloth(app) else {
        app.status = tl!("Select a cloth or soft body first");
        return;
    };
    if app.run(Command::Sim(SimCommand::ClearGrabs { id: sim })) {
        app.status = tl!("Grabs cleared; bake the cloth again to drop them from the cache");
    }
}
