//! Saved views in each view's View menu: Save View keeps the view's camera under a name in the
//! project (one undo step), each saved view is an entry that takes the view there, and Remove
//! Saved View forgets one. Going to a view is navigation, like orbiting: it is not an undo step.

use egui::Ui;
use modelcraft_engine::Command;
use modelcraft_engine::scene::views::{MAX_VIEWS, SavedView};
use modelcraft_engine::stage::StageCommand;
use modelcraft_render::{Camera, Projection};

use crate::app::ModelApp;

fn from_camera(name: String, c: &Camera) -> SavedView {
    SavedView {
        name,
        target: c.target.to_array(),
        yaw: c.yaw,
        pitch: c.pitch,
        distance: c.distance,
        fov_y: c.fov_y,
        orthographic: c.projection == Projection::Orthographic,
    }
}

fn to_camera(v: &SavedView) -> Camera {
    Camera {
        target: glam::Vec3::from_array(v.target),
        yaw: v.yaw,
        pitch: v.pitch,
        distance: v.distance,
        fov_y: v.fov_y,
        projection: if v.orthographic { Projection::Orthographic } else { Projection::Perspective },
        ..Default::default()
    }
}

/// The first free "View N" name.
fn next_name(app: &ModelApp) -> String {
    (1..=MAX_VIEWS + 1).map(|n| crate::tlf!("View {n}", n = n)).find(|name| !app.doc.scene.views.iter().any(|v| v.name == *name)).unwrap_or_else(|| tl!("View"))
}

/// Keep view `i`'s camera under a new name.
pub fn save(app: &mut ModelApp, i: usize) {
    let Some(view) = app.views.get(i) else { return };
    let name = next_name(app);
    let saved = from_camera(name.clone(), &view.camera);
    if app.run(Command::Stage(StageCommand::SaveView { view: saved })) {
        app.status = crate::tlf!("Saved the view as {name}", name = name);
    }
}

/// Take view `i` to a saved view.
pub fn recall(app: &mut ModelApp, i: usize, v: &SavedView) {
    if let Some(view) = app.views.get_mut(i) {
        view.camera = to_camera(v);
        app.active_view = i;
        app.status = crate::tlf!("View: {name}", name = v.name);
    }
}

/// The saved-view entries of view `i`'s View menu.
pub fn menu(ui: &mut Ui, app: &mut ModelApp, i: usize) {
    ui.separator();
    if ui.button(crate::actions::Action::SaveView.label()).clicked() {
        save(app, i);
        ui.close();
    }
    let saved = app.doc.scene.views.clone();
    if saved.is_empty() {
        return;
    }
    for v in &saved {
        let r = ui.button(&v.name);
        crate::panels::set_name(ui, &r, crate::tlf!("Go to saved view {name}", name = v.name));
        if r.clicked() {
            recall(app, i, v);
            ui.close();
        }
    }
    ui.menu_button(tl!("Remove Saved View"), |ui| {
        for v in &saved {
            let r = ui.button(&v.name);
            crate::panels::set_name(ui, &r, crate::tlf!("Remove saved view {name}", name = v.name));
            if r.clicked() {
                app.run(Command::Stage(StageCommand::RemoveView { name: v.name.clone() }));
                ui.close();
            }
        }
    });
}
