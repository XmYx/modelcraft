//! Keyboard and accessibility-tree tests of the GPU solver switch of smoke, fire and liquids in
//! the Simulation panel (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::liquid::LiquidEngine;
use modelcraft_engine::simulation::smoke::GasEngine;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn engine(h: &Harness<'static, ModelApp>, id: ObjectId) -> GasEngine {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Smoke(s) => s.engine,
            _ => panic!("not smoke"),
        },
        _ => panic!("not a simulation"),
    }
}

/// Add a cube, then the simulation `action` on it from the palette, and show the panel.
fn add(action: &str) -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, action);
    let sim = *h.state().selection.first().expect("the simulation is selected");
    palette(&mut h, "Simulation Panel");
    h.run();
    (h, sim)
}

#[test]
fn the_gpu_solver_is_a_named_check_box_switched_with_space_and_undone() {
    for action in ["Add Smoke", "Add Fire"] {
        let (mut h, sim) = add(action);
        assert_eq!(engine(&h, sim), GasEngine::Classic, "{action} starts on the classic solver");
        // Focus moves to the check box and Space switches it: no pointer involved.
        h.get_by_role_and_label(Role::CheckBox, "GPU solver").focus();
        h.run();
        h.key_press(Key::Space);
        h.run();
        assert_eq!(engine(&h, sim), GasEngine::Gpu, "{action}: Space switched the GPU solver on");
        // The other settings are still there, under the same names.
        h.get_by_role_and_label(Role::SpinButton, "Grid resolution");
        h.get_by_role_and_label(Role::Button, "Bake Simulation");
        // One undo step takes it back.
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(engine(&h, sim), GasEngine::Classic, "{action}: undo switched it back");
    }
}

#[test]
fn a_liquids_gpu_solver_is_the_same_named_check_box() {
    let (mut h, sim) = add("Add Liquid");
    let liquid_engine = |h: &Harness<'static, ModelApp>| match &h.state().doc.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Liquid(l) => l.engine,
            _ => panic!("not a liquid"),
        },
        _ => panic!("not a simulation"),
    };
    assert_eq!(liquid_engine(&h), LiquidEngine::Classic);
    h.get_by_role_and_label(Role::CheckBox, "GPU solver").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(liquid_engine(&h), LiquidEngine::Gpu, "Space switched the GPU solver on");
    h.get_by_role_and_label(Role::CheckBox, "Show as a surface");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(liquid_engine(&h), LiquidEngine::Classic, "undo switched it back");
}
