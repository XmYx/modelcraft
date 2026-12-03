//! kittest tests of the Pose Library window, driven by the keyboard and read from the
//! accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{AnimCommand, Command, RigCommand};

use crate::app::ModelApp;
use crate::args::Cli;

fn rz(h: &Harness<'static, ModelApp>, id: ObjectId) -> f64 {
    h.state().doc.scene.attr(id, "rotate.z").unwrap()
}

fn set_rz(h: &mut Harness<'static, ModelApp>, id: ObjectId, v: f64) {
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetAttr { id, path: "rotate.z".into(), value: v })));
    h.run();
}

/// Two joints, both selected, the second turned 40°; the Pose Library opened from the palette.
fn harness() -> (Harness<'static, ModelApp>, [ObjectId; 2]) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let a = app.doc.execute(Command::Rig(RigCommand::AddJoint { parent: None, position: None, name: Some("Hip".into()) })).unwrap().created[0];
    let b = app.doc.execute(Command::Rig(RigCommand::AddJoint { parent: Some(a), position: None, name: Some("Knee".into()) })).unwrap().created[0];
    app.select_only(a);
    app.selection.push(b);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    set_rz(&mut h, b, 40.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Pose Library".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    (h, [a, b])
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

fn type_text(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run();
}

#[test]
fn a_pose_is_saved_and_applied_by_keyboard() {
    let (mut h, [_, knee]) = harness();
    assert!(h.state().poses.open);
    assert!(h.get_by_role_and_label(Role::TextInput, "Pose name").is_focused(), "the name field takes focus when the window opens");
    type_text(&mut h, "Kneel");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.poses.len(), 1);
    assert!(h.state().status.contains("Pose Kneel saved"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.poses[0].entries.len(), 2, "both selected joints are in it");
    h.get_by_role_and_label(Role::RadioButton, "Kneel");
    set_rz(&mut h, knee, 0.0);
    press(&mut h, Role::Button, "Apply Kneel", Key::Enter);
    assert!((rz(&h, knee) - 40.0).abs() < 1e-3);
    assert!(h.state().status.contains("Pose Kneel applied"), "{}", h.state().status);
    // Undo by keyboard takes the whole pose back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(rz(&h, knee).abs() < 1e-3);
}

#[test]
fn blend_and_key_change_what_apply_does() {
    let (mut h, [_, knee]) = harness();
    press(&mut h, Role::Button, "Save Pose", Key::Enter);
    let name = h.state().doc.scene.poses[0].name.clone();
    assert_eq!(name, "Pose 1", "an unnamed pose gets a numbered name");
    set_rz(&mut h, knee, 0.0);
    // The slider steps down with the arrow keys.
    h.get_by_role_and_label(Role::Slider, "Blend").focus();
    h.run();
    for _ in 0..50 {
        h.key_press(Key::ArrowLeft);
    }
    h.run();
    let blend = h.state().poses.blend;
    assert!((0.0..1.0).contains(&blend), "{blend}");
    press(&mut h, Role::CheckBox, "Key when applying", Key::Space);
    assert!(h.state().poses.key);
    press(&mut h, Role::Button, "Apply Pose 1", Key::Enter);
    assert!((rz(&h, knee) - 40.0 * f64::from(blend)).abs() < 0.05, "{} vs {}", rz(&h, knee), 40.0 * blend);
    assert!(h.state().doc.scene.anim.curve(knee, "rotate.z").is_some(), "keyed");
    assert!(h.state().status.contains("applied and keyed"), "{}", h.state().status);
}

#[test]
fn choose_rename_apply_to_selected_and_remove_by_keyboard() {
    let (mut h, [hip, knee]) = harness();
    set_rz(&mut h, hip, 10.0);
    type_text(&mut h, "Stand");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    set_rz(&mut h, hip, 0.0);
    set_rz(&mut h, knee, 0.0);
    // Only the hip is selected: Apply to Selected leaves the knee alone.
    h.state_mut().select_only(hip);
    h.run();
    press(&mut h, Role::Button, "Apply to Selected", Key::Enter);
    assert!((rz(&h, hip) - 10.0).abs() < 1e-3 && rz(&h, knee).abs() < 1e-3);
    // Rename through the field and Enter.
    h.get_by_role_and_label(Role::TextInput, "New name of the pose").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    type_text(&mut h, "Idle");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.poses[0].name, "Idle");
    h.get_by_role_and_label(Role::RadioButton, "Idle");
    press(&mut h, Role::Button, "Remove Pose", Key::Enter);
    assert!(h.state().doc.scene.poses.is_empty());
    h.get_by_label("No poses yet. Select objects and save one.");
}

#[test]
fn esc_closes_the_window_and_the_library_goes_through_a_file() {
    let (mut h, _) = harness();
    type_text(&mut h, "Out");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let dir = std::env::temp_dir().join(format!("mc-pose-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lib.mcposes");
    crate::pose_ui::export_to(h.state_mut(), &path);
    assert!(h.state().status.contains("1 poses written"), "{}", h.state().status);
    crate::pose_ui::import_from(h.state_mut(), &path);
    assert_eq!(h.state().doc.scene.poses.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Out", "Out 2"]);
    std::fs::write(&path, b"{nope").unwrap();
    crate::pose_ui::import_from(h.state_mut(), &path);
    assert!(h.state().status.contains("Could not read the poses"), "{}", h.state().status);
    let _ = std::fs::remove_dir_all(&dir);
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Pose name").focus();
    h.run();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(!h.state().poses.open, "Esc closes the window");
    assert!(h.query_by_label("Save Pose").is_none());
}
