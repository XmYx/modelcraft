//! kittest tests of Pick Focus (the palette action, the camera's Properties button and the click
//! ray that sets the focus distance in one undo step) and of the motion blur settings in Render
//! Settings, driven by the keyboard and read back through the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::pick::Ray;
use modelcraft_engine::scene::stage::{RenderConfig, ShutterOffset};
use modelcraft_engine::{Command, StageCommand};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::focus_pick_ui::focus_along;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn pick_focus_sets_the_cameras_focus_on_the_surface_under_the_click() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Camera");
    let cam = h.state().selection[0];
    assert!(h.state().doc.scene.camera_data(cam).is_some());
    // The palette action waits for a click on the selected camera; the Properties button says so.
    palette(&mut h, "Pick Focus");
    assert_eq!(h.state().focus_pick, Some(cam));
    h.run();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel Pick Focus");
    cancel.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().focus_pick, None, "the button cancels by keyboard");
    h.get_by_role_and_label(Role::Button, "Pick Focus").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().focus_pick, Some(cam), "and starts again");
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(h.state().focus_pick, None, "Escape cancels the pick");
    assert_eq!(h.state().selection, vec![cam], "and keeps the selection, so Properties still shows the camera");
    // A click along the camera's own axis meets the cube's front face: the focus is that depth.
    let (p, _) = h.state().doc.scene.camera_view(cam).unwrap();
    let (_, hi) = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, cube).mesh.bounds()
    };
    let forward = p.forward.normalize();
    let want = (hi.z - p.eye.z) / forward.z;
    let undo = h.state().doc.undo.len();
    assert!(focus_along(h.state_mut(), 0, cam, &Ray { origin: p.eye, dir: forward }));
    let got = h.state().doc.scene.camera_data(cam).unwrap().focus_distance;
    assert!((got - want).abs() < 1e-3 * want, "focus {got}, the face is {want} away");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    // The numeric path shows it.
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Focus distance");
    // Into empty space: nothing changes.
    assert!(!focus_along(h.state_mut(), 0, cam, &Ray { origin: p.eye, dir: -forward }));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!((h.state().doc.scene.camera_data(cam).unwrap().focus_distance - got).abs() > 1e-3, "undone");
    // Without any camera chosen, the action says what to do.
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Pick Focus");
    assert_eq!(h.state().focus_pick, None);
    assert_eq!(crate::focus_pick_ui::target_camera(h.state()), None);
}

#[test]
fn the_shutter_and_its_offset_are_set_by_keyboard_and_saved() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Render Settings");
    h.run();
    h.get_by_role_and_label(Role::Button, "Sampling").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let name = "Shutter (frames, 0 for no motion blur)";
    assert!(h.get_by_role_and_label(Role::ComboBox, "Shutter opens").accesskit_node().is_disabled(), "off until there is a shutter");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, name).focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, name).is_focused());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text("0.5".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.shutter, 0.5);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.get_by_role_and_label(Role::ComboBox, "Shutter opens").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("Opening at the frame").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.shutter_offset, ShutterOffset::Opening);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Shutter opens").is_focused());
    // Out of range is held at the longest shutter; the project keeps it.
    let config = RenderConfig { shutter: 9.0, ..h.state().doc.scene.render.clone() };
    h.state_mut().run(Command::Stage(StageCommand::SetRenderSettings { config }));
    assert_eq!(h.state().doc.scene.render.shutter, 1.0);
    let json = serde_json::to_string(&h.state().doc.scene.render).unwrap();
    let back: RenderConfig = serde_json::from_str(&json).unwrap();
    assert_eq!((back.shutter, back.shutter_offset), (1.0, ShutterOffset::Opening));
}
