//! UI tests for Close Holes while sculpting.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::StepOp;

use crate::ui_tests::{harness, palette};

#[test]
fn close_holes_from_the_palette_closes_the_mesh_in_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    let id = h.state().selection[0];
    // Open two holes, then sculpt.
    h.state_mut().run(Command::AddStep { id, op: StepOp::DeleteFaces { faces: vec![0, 40] } });
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    let boundary = |h: &mut egui_kittest::Harness<'static, crate::app::ModelApp>| {
        let app = h.state_mut();
        let doc = &mut app.doc;
        let m = doc.eval.evaluate(&doc.scene, id).mesh;
        (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count()
    };
    assert!(boundary(&mut h) > 0);
    assert!(h.state().doc.sculpt.is_some());
    // The button is in the Sculpt panel; the palette runs the same command.
    h.get_by_role_and_label(Role::Button, "Close Holes");
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Close Holes");
    assert_eq!(h.state().status, "Close holes: 2 filled");
    assert_eq!(boundary(&mut h), 0, "closed");
    assert!(h.state().doc.scene.get(id).unwrap().steps().iter().any(|s| matches!(s.op, StepOp::CloseHoles { max_edges: 0 })));
    assert!(h.state().doc.sculpt.is_some(), "sculpting goes on");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    // Nothing left to fill.
    palette(&mut h, "Close Holes");
    assert_eq!(h.state().status, "The mesh has no holes");
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // One Ctrl+Z opens the holes again and keeps sculpting.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(boundary(&mut h) > 0);
    assert!(!h.state().doc.scene.get(id).unwrap().steps().iter().any(|s| matches!(s.op, StepOp::CloseHoles { .. })));
}
