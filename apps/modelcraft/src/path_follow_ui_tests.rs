//! Keyboard and accessibility-tree tests of Follow Spline (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use modelcraft_engine::curves::{Segment, Spline};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::constraint::ConstraintKind;
use modelcraft_engine::{AnimCommand, Command, SplineCommand};

use crate::app::ModelApp;
use crate::args::Cli;

/// A ten-unit spline along X and a cube, selected in that order.
fn harness() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let s = app.doc.execute(Command::Spline(SplineCommand::Add { kind: "empty".into(), parent: None, name: Some("Road".into()) })).unwrap().created[0];
    let line = Spline::single(Segment::polyline(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], false));
    app.doc.execute(Command::Spline(SplineCommand::SetCurve { id: s, spline: line })).unwrap();
    let c = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Car".into()), parent: None }).unwrap().created[0];
    app.doc.execute(Command::Anim(AnimCommand::SetTimeRange { start: Some(0.0), end: Some(20.0), fps: None })).unwrap();
    app.select_only(s);
    app.selection.push(c);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    (h, s, c)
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

fn pos(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec3 {
    h.state().doc.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

#[test]
fn follow_spline_from_the_palette_moves_the_object_along_the_curve_over_the_range() {
    let (mut h, _, car) = harness();
    palette(&mut h, "Follow Spline");
    assert!(h.state().status.contains("Follows the spline"), "{}", h.state().status);
    let c = h.state().doc.scene.constraints.list()[0].clone();
    assert!(matches!(c.kind, ConstraintKind::Path { .. }));
    assert_eq!(c.target, car);
    // Frame 10 of 0..20 is halfway along.
    h.state_mut().doc.set_frame(10.0);
    h.run();
    h.run();
    assert!(pos(&h, car).distance(Vec3::new(5.0, 0.0, 0.0)) < 1e-3, "{:?}", pos(&h, car));
    // Properties names what it follows and its field after the constraint.
    h.get_by_label("Follows the spline Road");
    let field = h.get_by_role_and_label(Role::SpinButton, "Follow spline position along the spline");
    assert!((field.accesskit_node().numeric_value().unwrap_or(0.0) - 0.5).abs() < 1e-3);
}

#[test]
fn the_switches_and_the_position_work_without_a_pointer() {
    let (mut h, _, car) = harness();
    palette(&mut h, "Follow Spline");
    let id = h.state().doc.scene.constraints.list()[0].id;
    // Remove the keys so the field's value holds.
    let path = modelcraft_engine::scene::constraint::position_path(id);
    assert!(h.state_mut().run(Command::Anim(AnimCommand::RemoveTrack { id: car, path: Some(path) })));
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Follow spline position along the spline").set_value_accesskit(0.3);
    h.run();
    h.run();
    assert!(pos(&h, car).distance(Vec3::new(3.0, 0.0, 0.0)) < 1e-3, "{:?}", pos(&h, car));
    let n = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "Follow spline: loop").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(matches!(h.state().doc.scene.constraints.list()[0].kind, ConstraintKind::Path { loops: true, .. }));
    assert_eq!(h.state().doc.undo.len(), n + 1);
    h.get_by_role_and_label(Role::CheckBox, "Follow spline: turn along the curve").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(matches!(h.state().doc.scene.constraints.list()[0].kind, ConstraintKind::Path { follow: false, .. }));
}

#[test]
fn without_a_spline_selected_it_says_what_to_select() {
    let (mut h, _, car) = harness();
    h.state_mut().select_only(car);
    h.run();
    palette(&mut h, "Follow Spline");
    assert!(h.state().doc.scene.constraints.list().is_empty());
    assert!(h.state().status.contains("Select the spline"), "{}", h.state().status);
}
