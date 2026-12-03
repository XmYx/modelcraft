//! UI tests for Reconstruct Lower Levels: from the command palette on a dense quad mesh, the
//! level control shows the reconstructed levels, Page Down and Page Up walk through them, and a
//! mesh with nothing below it says why in the status bar.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::StepOp;

use crate::ui_tests::{harness, palette};

#[test]
fn reconstructing_lower_levels_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    // A cube subdivided twice: a dense mesh of 96 quads with two levels under it.
    assert!(h.state_mut().run(Command::AddStep { id, op: StepOp::Subdivide { levels: 2 } }));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    let dense = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    h.get_by_label_contains("Level 0,");
    // The level control offers it as a button, named by its label.
    h.get_by_role_and_label(Role::Button, "Reconstruct Lower Levels");
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Reconstruct Lower Levels");
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 2);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.get_by_label_contains("Level 2,");
    assert!(h.state().status.contains("Reconstructed 2 lower levels"), "the status bar (a live region) says so: {}", h.state().status);
    let top = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    // Step down to the base cube and back up again.
    h.key_press(Key::PageDown);
    h.run();
    h.key_press(Key::PageDown);
    h.run();
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 0);
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.vertex_count(), 8);
    h.get_by_label("2 finer levels kept");
    h.key_press(Key::PageUp);
    h.run();
    h.key_press(Key::PageUp);
    h.run();
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 2);
    let back = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    assert!(back.iter().zip(&top).all(|(a, b)| a.distance(*b) < 1e-4), "the dense mesh comes back");
    // Undo all the way to the single dense level.
    for _ in 0..5 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 0);
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, dense);
}

#[test]
fn a_mesh_with_nothing_below_it_is_refused_with_a_reason() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Reconstruct Lower Levels");
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 0);
    assert_eq!(h.state().doc.undo.len(), undo, "nothing to undo");
    assert!(h.state().status.contains("of the 6 quads do not fit"), "{}", h.state().status);
}
