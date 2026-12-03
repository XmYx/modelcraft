//! Pick Focus: the next click in a viewport focuses a camera on the surface under the pointer.
//! Its focus distance becomes the distance to that point along the camera's view axis, through
//! the `set_focus` stage command (one undo step, keyed by auto-key like any edit). The same value
//! is a number in the camera's Properties, and `set_focus` takes a point or an object from a
//! script or the command line, so nothing here needs a pointer. Escape or a right click cancels.

use egui::Rect;
use glam::Vec3;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::pick::Ray;
use modelcraft_engine::{Command, StageCommand};

use crate::app::ModelApp;

/// The camera Pick Focus works on: the selected camera, else the render camera.
pub fn target_camera(app: &ModelApp) -> Option<ObjectId> {
    app.active().filter(|id| app.doc.scene.camera_data(*id).is_some()).or_else(|| app.doc.scene.render_camera())
}

/// Wait for a click that focuses the selected (or the render) camera; again to cancel.
pub fn start(app: &mut ModelApp) {
    if app.focus_pick.take().is_some() {
        app.status = tl!("Pick Focus cancelled");
        return;
    }
    match target_camera(app) {
        Some(id) => {
            app.focus_pick = Some(id);
            app.status = tl!("Click the surface to focus on. Escape cancels.");
        }
        None => app.status = tl!("Select a camera, or choose a render camera, to pick its focus"),
    }
}

/// Escape while waiting for the click cancels the pick and nothing else (the selection, and so
/// Properties, stay as they are). Returns `true` when it took the key.
pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if app.focus_pick.is_none() || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    app.focus_pick = None;
    app.status = tl!("Pick Focus cancelled");
    true
}

/// Focus camera `camera` on the first surface along `ray` in view `view`: one undo step. `false`
/// (and a message) when the ray meets nothing or the point is behind the camera.
pub fn focus_along(app: &mut ModelApp, view: usize, camera: ObjectId, ray: &Ray) -> bool {
    let Some((distance, _)) = crate::viewport::surface_hit(app, view, ray) else {
        app.status = tl!("Nothing there to focus on");
        return false;
    };
    let point: Vec3 = ray.origin + ray.dir.normalize_or_zero() * distance;
    if modelcraft_engine::stage::focus_distance_to(&app.doc.scene, camera, point).is_none() {
        app.status = tl!("That point is behind the camera");
        return false;
    }
    if !app.run(Command::Stage(StageCommand::SetFocus { id: Some(camera), point: Some(point.to_array()), object: None })) {
        return false;
    }
    let d = app.doc.scene.camera_data(camera).map_or(0.0, |c| c.focus_distance);
    app.status = crate::tlf!("Focus distance set to {distance}", distance = format!("{d:.3}"));
    true
}

/// Pointer input while waiting for the click. Returns `true` when it took the input.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    let Some(camera) = app.focus_pick else { return false };
    if app.doc.scene.camera_data(camera).is_none() {
        app.focus_pick = None;
        return false;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || resp.clicked_by(egui::PointerButton::Secondary) {
        start(app);
        return true;
    }
    if resp.clicked_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
        && let Some(cam) = app.views.get(view).map(|v| v.camera)
    {
        let ray = crate::viewport::world_ray(&cam, rect, at);
        if focus_along(app, view, camera, &ray) {
            app.focus_pick = None;
        }
    }
    true
}
