//! Keyboard and accessibility-tree tests of spline IK, IK stretch and joint limits (egui_kittest).

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use modelcraft_engine::curves::{Segment, Spline};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::constraint::ConstraintKind;
use modelcraft_engine::{Command, SplineCommand};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1200.0))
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

fn pos(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec3 {
    h.state().doc.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn set(h: &mut Harness<'static, ModelApp>, field: &str, v: f64) {
    h.get_by_role_and_label(Role::SpinButton, field).set_value_accesskit(v);
    h.run();
}

/// Joints up the Y axis by pressing J `n` times; returns them root first.
fn chain(h: &mut Harness<'static, ModelApp>, n: usize) -> Vec<ObjectId> {
    h.state_mut().selection.clear();
    let mut ids = Vec::new();
    for _ in 0..n {
        h.key_press(Key::J);
        h.run();
        ids.push(h.state().selection[0]);
    }
    ids
}

/// Press Space on the checkbox named `name`.
fn toggle(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
}

#[test]
fn spline_ik_from_the_palette_lays_a_chain_and_its_fields_change_it() {
    let mut h = harness();
    h.run();
    let j = chain(&mut h, 4);
    let line = {
        let app = h.state_mut();
        app.run(Command::Spline(SplineCommand::Add { kind: "empty".into(), parent: None, name: Some("Track".into()) }));
        let id = app.selection[0];
        let seg = Segment::polyline(&[Vec3::new(2.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 0.0)], false);
        app.run(Command::Spline(SplineCommand::SetCurve { id, spline: Spline::single(seg) }));
        id
    };
    // Spline first, then the end joint (the active object), as the status line asks.
    h.state_mut().selection = vec![line, j[3]];
    h.run();
    palette(&mut h, "Add Spline IK to Joint Chain");
    assert!(h.state().status.contains("3 bones laid along the spline"), "{}", h.state().status);
    assert!((pos(&h, j[0]) - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-2, "{:?}", pos(&h, j[0]));
    assert!((pos(&h, j[3]) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-2, "{:?}", pos(&h, j[3]));
    h.state_mut().select_only(j[3]);
    h.run();
    let switch = h.get_by_role_and_label(Role::CheckBox, "Spline IK (Spline IK)");
    assert_eq!(switch.accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label("3 bones along Track");
    // Stretch by keyboard: the end reaches the curve's end.
    toggle(&mut h, "Spline IK: stretch to the end of the spline");
    assert!((pos(&h, j[3]) - Vec3::new(8.0, 0.0, 0.0)).length() < 1e-2, "{:?}", pos(&h, j[3]));
    // Start and twist are numbers; each change is one undo step.
    let steps = h.state().doc.undo.len();
    set(&mut h, "Spline IK start along the spline", 0.5);
    assert!((pos(&h, j[0]) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-2, "{:?}", pos(&h, j[0]));
    set(&mut h, "Spline IK twist", 90.0);
    assert!(matches!(h.state().doc.scene.constraints.list()[0].kind, ConstraintKind::SplineIk { twist, .. } if (twist - 90.0).abs() < 1e-4));
    assert_eq!(h.state().doc.undo.len(), steps + 2);
    // Without a spline selected the action says what to do and changes nothing.
    h.state_mut().select_only(j[2]);
    let n = h.state().doc.scene.constraints.list().len();
    palette(&mut h, "Add Spline IK to Joint Chain");
    assert!(h.state().status.contains("Select the spline"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.constraints.list().len(), n);
}

#[test]
fn ik_stretch_and_joint_limits_work_from_properties_by_keyboard() {
    let mut h = harness();
    h.run();
    let j = chain(&mut h, 3);
    palette(&mut h, "Add IK to Joint Chain");
    let goal = h.state().selection[0];
    set(&mut h, "Position X", 4.0);
    set(&mut h, "Position Y", 0.0);
    assert!((pos(&h, j[2]) - Vec3::new(4.0, 0.0, 0.0)).length() > 1.0, "out of reach");
    h.state_mut().select_only(j[2]);
    h.run();
    toggle(&mut h, "IK: stretch to reach");
    assert!((pos(&h, j[2]) - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-2, "stretched: {:?}", pos(&h, j[2]));
    // Open the limits and limit the root's turn about Z to 30 degrees.
    let header = h.get_by_label("IK: joint limits (0)");
    header.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let root = h.state().doc.scene.get(j[0]).map(|o| o.name.clone()).unwrap_or_default();
    toggle(&mut h, &format!("Limit {root}"));
    set(&mut h, &format!("{root} least turn about Z"), -30.0);
    set(&mut h, &format!("{root} most turn about Z"), 30.0);
    let z = h.state().doc.scene.get(j[0]).unwrap().transform.rotation.to_euler(glam::EulerRot::XYZ).2.to_degrees();
    assert!(z.abs() <= 30.0 + 1e-3, "{z}");
    let id = h.state().doc.scene.constraints.list()[0].id;
    assert!(matches!(&h.state().doc.scene.constraints.get(id).unwrap().kind, ConstraintKind::Ik { limits, stretch: true, .. } if limits.len() == 1));
    // Undo takes the limit away again; the goal is still where it was typed.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(&h.state().doc.scene.constraints.get(id).unwrap().kind, ConstraintKind::Ik { limits, .. } if limits.is_empty()));
    assert!((pos(&h, goal) - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-4);
}
