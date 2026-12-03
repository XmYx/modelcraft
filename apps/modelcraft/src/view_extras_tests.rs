//! kittest tests of isolation, hiding and showing, the camera picker in each view's header and
//! the safe frames, all driven by the keyboard.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::stage::StageCommand;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> (Harness<'static, ModelApp>, Vec<ObjectId>) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let mut ids = Vec::new();
    for kind in ["cube", "sphere", "torus"] {
        ids.push(app.doc.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]);
    }
    app.select_only(ids[0]);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    (h, ids)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn press(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

fn visible(h: &Harness<'static, ModelApp>, id: ObjectId) -> bool {
    h.state().doc.scene.get(id).is_some_and(|o| o.visible)
}

#[test]
fn isolation_shows_only_the_selection_and_changes_nothing_in_the_scene() {
    let (mut h, ids) = harness();
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Isolate Selection");
    let app = h.state();
    assert!(crate::view_extras::shown(app, ids[0]));
    assert!(!crate::view_extras::shown(app, ids[1]) && !crate::view_extras::shown(app, ids[2]));
    assert!(ids.iter().all(|id| visible(&h, *id)), "the scene's visibility is untouched");
    assert_eq!(h.state().doc.undo.len(), steps, "nothing to undo");
    assert!(h.state().status.contains("Isolated 1"), "{}", h.state().status);
    h.run();
    let listed = |h: &Harness<'static, ModelApp>, name: &str| h.query_all_by_role_and_label(Role::ListItem, name).count();
    assert_eq!(listed(&h, "Cube"), 1, "the view lists what it shows");
    assert_eq!(listed(&h, "Sphere"), 0, "and not what isolation hides");
    // The same command again ends it.
    palette(&mut h, "Isolate Selection");
    assert!(ids.iter().all(|id| crate::view_extras::shown(h.state(), *id)));
}

#[test]
fn isolation_takes_the_children_along() {
    let (mut h, ids) = harness();
    h.state_mut().run(Command::Reparent { id: ids[1], parent: Some(ids[0]) });
    h.run();
    palette(&mut h, "Isolate Selection");
    assert!(crate::view_extras::shown(h.state(), ids[1]), "a child of the isolated object");
    assert!(!crate::view_extras::shown(h.state(), ids[2]));
}

#[test]
fn hide_selected_hide_unselected_and_show_all_are_one_undo_step_each() {
    let (mut h, ids) = harness();
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Hide Selected");
    assert!(!visible(&h, ids[0]) && visible(&h, ids[1]) && visible(&h, ids[2]));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    palette(&mut h, "Unhide All");
    assert!(ids.iter().all(|id| visible(&h, *id)));
    palette(&mut h, "Hide Unselected");
    assert!(visible(&h, ids[0]) && !visible(&h, ids[1]) && !visible(&h, ids[2]));
    assert_eq!(h.state().doc.undo.len(), steps + 3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(ids.iter().all(|id| visible(&h, *id)), "one undo brings both back");
    // With nothing selected there is nothing to hide.
    h.state_mut().selection.clear();
    palette(&mut h, "Hide Selected");
    assert_eq!(h.state().status, "Select objects first");
}

#[test]
fn the_camera_menu_lists_camera_objects_and_looks_through_one_by_keyboard() {
    let (mut h, _) = harness();
    let cam =
        h.state_mut().doc.execute(Command::Stage(StageCommand::AddCamera { name: Some("Shot cam".into()), parent: None, transform: None })).unwrap().created[0];
    h.run();
    assert!(!crate::view_extras::safe_frames_of(h.state(), 0), "no safe frames in the editor camera");
    press(&mut h, "Camera menu of the Perspective view", Key::Enter);
    h.get_by_role_and_label(Role::RadioButton, "Editor Camera");
    h.get_by_role_and_label(Role::RadioButton, "Shot cam").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().stage.looking_through(0), Some(cam));
    assert!(crate::view_extras::safe_frames_of(h.state(), 0), "safe frames follow looking through");
    // Safe Frames can be turned off for the view from its Options menu.
    press(&mut h, "Options menu of the Perspective view", Key::Enter);
    press(&mut h, "Safe Frames", Key::Space);
    assert!(!crate::view_extras::safe_frames_of(h.state(), 0));
    h.key_press(Key::Escape);
    h.run();
    // Back to the editor camera.
    press(&mut h, "Camera menu of the Perspective view", Key::Enter);
    h.get_by_role_and_label(Role::RadioButton, "Editor Camera").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().stage.looking_through(0), None);
}

#[test]
fn the_gate_keeps_the_render_aspect_inside_the_view() {
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 500.0));
    let g = crate::view_extras::gate(rect, 16.0 / 9.0);
    assert!((g.width() / g.height() - 16.0 / 9.0).abs() < 1e-4);
    assert_eq!(g.center(), rect.center());
    let bad = crate::view_extras::gate(rect, f32::NAN);
    assert_eq!(bad.width(), bad.height(), "a broken aspect falls back to square");
}
