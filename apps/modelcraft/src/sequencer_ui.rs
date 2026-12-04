//! The Camera Sequencer window: the shot list, each shot a camera over a range of frames.
//!
//! Add Shot puts the selected camera (else the render camera, else the first camera) on after
//! the last shot. Each row has the shot's name, camera, first and last frame, Look Through and
//! Remove. With View Follows Shots on, the active view looks through whichever shot's camera the
//! current frame is in, so playback and Capture Preview cut as the film will. Renders always
//! follow the shots ([`modelcraft_engine::scene::shots`]). Every change is one `anim` command.

use egui::{Key, RichText};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Most shots listed (the rest stay reachable through the command).
const MAX_ROWS: usize = 500;

#[derive(Default)]
pub struct State {
    pub open: bool,
    /// The active view looks through the current shot's camera.
    pub follow: bool,
    pub focus_pending: bool,
    pub had_focus: bool,
}

pub fn toggle(app: &mut ModelApp) {
    let s = &mut app.sequencer;
    s.open = !s.open;
    s.focus_pending = s.open;
    app.status = if s.open { tl!("Camera Sequencer shown") } else { tl!("Camera Sequencer hidden") };
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let s = &mut app.sequencer;
    if s.open && s.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        s.open = false;
        s.had_focus = false;
        app.status = tl!("Camera Sequencer hidden");
        return true;
    }
    false
}

fn cameras(app: &ModelApp) -> Vec<(ObjectId, String)> {
    app.doc.scene.objects().iter().filter(|o| app.doc.scene.camera_data(o.id).is_some()).take(500).map(|o| (o.id, o.name.clone())).collect()
}

/// Add a shot of the selected camera (else the render camera, else the first camera).
pub fn add_shot(app: &mut ModelApp) {
    let scene = &app.doc.scene;
    let selected = app.active().filter(|id| scene.camera_data(*id).is_some());
    let render = scene.render.camera.filter(|id| scene.camera_data(*id).is_some());
    let Some(camera) = selected.or(render).or_else(|| cameras(app).first().map(|(id, _)| *id)) else {
        app.status = tl!("Add a camera first; a shot looks through one");
        return;
    };
    if app.run(Command::Anim(AnimCommand::AddShot { name: None, camera, start: None, end: None })) {
        app.status = crate::tlf!("Shot added: {summary}", summary = app.status.clone());
    }
}

/// While View Follows Shots is on, keep the active view looking through the current shot.
pub fn tick(app: &mut ModelApp) {
    if !app.sequencer.follow {
        return;
    }
    let frame = app.doc.scene.anim.frame;
    let Some(camera) = app.doc.scene.shot_at(frame).map(|(_, s)| s.camera) else { return };
    let view = app.active_view.min(3);
    if crate::stage_ui::looking_at(app, view) != Some(camera) {
        let status = app.status.clone();
        crate::stage_ui::look_through(app, view, camera);
        // Cutting during playback should not chatter in the status line.
        if app.anim.playback.playing {
            app.status = status;
        }
    }
}

/// A number field that commits once: returns the new value when a drag ends or a value is typed.
fn number(ui: &mut egui::Ui, name: String, current: f64) -> Option<f64> {
    let id = ui.scope_id().with(("shot-number", &name));
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(current);
    let r = ui.add(egui::DragValue::new(&mut v).speed(1.0).range(-1e7..=1e7).max_decimals(2));
    set_name(ui, &r, name);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(id));
    ((r.drag_stopped() || r.changed()) && (v - current).abs() > 1e-9).then_some(v)
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    tick(app);
    if !app.sequencer.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "camera-sequencer",
        egui::Window::new(tl!("Camera Sequencer")).id(egui::Id::unique("camera-sequencer")).open(&mut open).default_width(520.0),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "camera-sequencer", egui::Id::unique("camera-sequencer"));
        body(app, ui);
        let layer = ui.layer_id();
        app.sequencer.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.sequencer.open = false;
        app.sequencer.had_focus = false;
    }
}

fn body(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tl!("Renders look through each shot's camera over its frames; outside the shots, the render camera.")).color(theme::text_dim()).small(),
    );
    ui.horizontal(|ui| {
        let b = ui.button(tl!("Add Shot"));
        if std::mem::take(&mut app.sequencer.focus_pending) {
            b.request_focus();
        }
        if b.clicked() {
            add_shot(app);
        }
        ui.checkbox(&mut app.sequencer.follow, tl!("View Follows Shots"));
    });
    ui.separator();
    let shots: Vec<_> = app.doc.scene.shots.iter().take(MAX_ROWS).cloned().collect();
    if shots.is_empty() {
        ui.label(RichText::new(tl!("No shots yet. Select a camera and add a shot.")).color(theme::text_dim()));
        return;
    }
    let cams = cameras(app);
    let current = app.doc.scene.shot_at(app.doc.scene.anim.frame).map(|(i, _)| i);
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for (i, s) in shots.iter().enumerate() {
            ui.push_id(("shot", i), |ui| {
                ui.horizontal(|ui| {
                    if current == Some(i) {
                        ui.label(RichText::new(tl!("Now")).strong().color(theme::accent()));
                    }
                    let key = ui.scope_id().with("name");
                    let mut text = ui.data_mut(|d| d.get_temp::<String>(key)).unwrap_or_else(|| s.name.clone());
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(110.0));
                    set_name(ui, &r, crate::tlf!("Name of shot {number}", number = i + 1));
                    if r.lost_focus() && text.trim() != s.name && !text.trim().is_empty() {
                        ui.data_mut(|d| d.remove::<String>(key));
                        app.run(Command::Anim(AnimCommand::SetShot { index: i, name: Some(text), camera: None, start: None, end: None }));
                    } else if r.has_focus() {
                        ui.data_mut(|d| d.insert_temp(key, text));
                    } else {
                        ui.data_mut(|d| d.remove::<String>(key));
                    }
                    let label = ui.label(tl!("Camera"));
                    let shown = cams.iter().find(|(id, _)| *id == s.camera).map(|(_, n)| n.clone()).unwrap_or_default();
                    let mut pick = s.camera;
                    egui::ComboBox::from_id_salt("camera")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            for (id, n) in &cams {
                                ui.selectable_value(&mut pick, *id, n.clone());
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    if pick != s.camera {
                        app.run(Command::Anim(AnimCommand::SetShot { index: i, name: None, camera: Some(pick), start: None, end: None }));
                    }
                    for (field, value, is_start) in
                        [(crate::tlf!("{name} first frame", name = s.name), s.start, true), (crate::tlf!("{name} last frame", name = s.name), s.end, false)]
                    {
                        ui.label(field.clone());
                        if let Some(v) = number(ui, field, value) {
                            let (start, end) = if is_start { (Some(v), None) } else { (None, Some(v)) };
                            app.run(Command::Anim(AnimCommand::SetShot { index: i, name: None, camera: None, start, end }));
                        }
                    }
                    if ui.button(crate::tlf!("Look Through {name}", name = s.name)).clicked() {
                        let view = app.active_view.min(3);
                        crate::stage_ui::look_through(app, view, s.camera);
                    }
                    if ui.button(crate::tlf!("Remove {name}", name = s.name)).clicked() {
                        app.run(Command::Anim(AnimCommand::RemoveShot { index: i }));
                    }
                });
            });
        }
    });
}
