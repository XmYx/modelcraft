//! Keyboard and accessibility-tree tests of soft bodies in the Simulation panel (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::simulation::SimKind;

use crate::ui_tests::{harness, palette};

#[test]
fn a_soft_body_is_added_from_the_palette_and_its_settings_are_named() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    palette(&mut h, "Add Soft Body");
    let sim = *h.state().selection.first().expect("the soft body is selected");
    assert!(matches!(&h.state().doc.scene.get(sim).unwrap().kind, ObjectKind::Sim { sim } if matches!(sim.kind, SimKind::Soft(_))), "{}", h.state().status);
    palette(&mut h, "Simulation Panel");
    h.run();
    // The panel heading names the simulation and its kind ("Soft body: Soft body").
    h.get_by_label("Soft body: Soft body");
    for name in ["Keep volume", "Keep shape", "Inflate", "Stretch stiffness", "Bend stiffness"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::Button, "Bake Simulation");
    h.get_by_role_and_label(Role::SpinButton, "Inflate").set_value_accesskit(1.5);
    h.run();
    h.run();
    let inflate = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| match &h.state().doc.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Soft(c) => c.inflate,
            _ => panic!(),
        },
        _ => panic!(),
    };
    assert_eq!(inflate(&h), 1.5);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(inflate(&h), 1.0);
}
