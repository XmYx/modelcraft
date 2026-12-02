//! kittest test of Bake to Mesh from the palette: a boolean generator becomes a mesh, its inputs
//! go, and Undo brings it back; a plain mesh is refused with a reason in the status bar.

use egui::{Key, Modifiers};
use modelcraft_engine::scene::ObjectKind;

use crate::ui_tests::{harness, palette};

#[test]
fn bake_to_mesh_from_the_palette_is_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Boolean");
    let id = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Generator { .. })));
    let inputs = h.state().doc.scene.children(id);
    assert!(!inputs.is_empty());
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Bake to Mesh");
    assert!(matches!(h.state().doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })), "{}", h.state().status);
    assert!(inputs.iter().all(|i| h.state().doc.scene.get(*i).is_none()));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(h.state().doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Generator { .. })));
    // A mesh has nothing to bake: the status bar says what to use instead.
    palette(&mut h, "Add Cube");
    palette(&mut h, "Bake to Mesh");
    assert!(h.state().status.contains("Collapse History"), "{}", h.state().status);
}
