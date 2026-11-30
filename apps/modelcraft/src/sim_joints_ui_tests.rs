//! Keyboard and accessibility-tree tests of rigid-body joints and collision groups in the
//! Simulation panel (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::rigid::{JointKind, RigidSettings};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn rigid(h: &Harness<'static, ModelApp>, sim: ObjectId) -> RigidSettings {
    match &h.state().doc.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Rigid(r) => r.clone(),
            other => panic!("not a rigid body: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

/// A cube with a rigid body, the body selected and the Simulation panel shown.
fn body() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Rigid Body");
    let sim = *h.state().selection.first().expect("the rigid body is selected");
    palette(&mut h, "Simulation Panel");
    h.run();
    (h, sim)
}

#[test]
fn a_joint_is_added_given_a_motor_and_removed_from_the_panel() {
    let (mut h, sim) = body();
    assert!(rigid(&h, sim).joints.is_empty());
    h.get_by_role_and_label(Role::Button, "Add Joint").click();
    h.run();
    assert_eq!(rigid(&h, sim).joints.len(), 1);
    assert_eq!(rigid(&h, sim).joints[0].kind, JointKind::Hinge);
    // Its fields are named with the joint's number.
    h.get_by_role_and_label(Role::ComboBox, "Joint 1 kind");
    h.get_by_role_and_label(Role::ComboBox, "Joint 1 joins");
    for name in ["Joint 1 anchor X", "Joint 1 anchor Y", "Joint 1 anchor Z", "Joint 1 axis X"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    // A motor: a check box, then its speed typed.
    h.get_by_role_and_label(Role::CheckBox, "Joint 1 motor").click();
    h.run();
    assert!(rigid(&h, sim).joints[0].motor.is_some());
    h.get_by_role_and_label(Role::SpinButton, "Joint 1 motor speed").set_value_accesskit(45.0);
    h.run();
    h.run();
    assert_eq!(rigid(&h, sim).joints[0].motor.unwrap().speed, 45.0);
    // A spring replaces the motor.
    h.get_by_role_and_label(Role::CheckBox, "Joint 1 spring").click();
    h.run();
    let j = rigid(&h, sim).joints[0];
    assert!(j.spring.is_some() && j.motor.is_none());
    // The viewport shows it.
    assert!(!crate::sim_joints_ui::joint_lines(h.state()).is_empty());
    // Undo by keyboard steps back through the edits.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(rigid(&h, sim).joints[0].motor.is_some());
    h.get_by_role_and_label(Role::Button, "Remove joint 1").click();
    h.run();
    assert!(rigid(&h, sim).joints.is_empty());
}

#[test]
fn collision_groups_are_check_boxes_by_name() {
    let (mut h, sim) = body();
    h.get_by_label("Groups").click();
    h.run();
    assert_eq!((rigid(&h, sim).groups, rigid(&h, sim).collides_with), (1, u16::MAX));
    h.get_by_role_and_label(Role::CheckBox, "In group 3").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Collides with group 1").click();
    h.run();
    let r = rigid(&h, sim);
    assert_eq!(r.groups, 0b101);
    assert_eq!(r.collides_with, u16::MAX & !1);
    h.get_by_role_and_label(Role::CheckBox, "In group 16");
}
