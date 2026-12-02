//! kittest tests of the spline offset, outline and boolean commands, by keyboard through the
//! palette.

use egui::{Key, Modifiers};
use modelcraft_engine::scene::{ObjectKind, Transform};

use crate::ui_tests::{harness, palette};

#[test]
fn union_two_rectangles_then_outline_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Rectangle Spline");
    let a = h.state().selection[0];
    palette(&mut h, "Add Rectangle Spline");
    let b = h.state().selection[0];
    h.state_mut().run(modelcraft_engine::Command::SetTransform { id: b, transform: Transform { translation: glam::Vec3::X, ..Transform::default() } });
    h.state_mut().selection = vec![b, a];
    let objects = h.state().doc.scene.len();
    palette(&mut h, "Spline Union");
    assert_eq!(h.state().doc.scene.len(), objects + 1);
    let u = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(u).unwrap().kind, ObjectKind::Spline { .. }));
    // Outline the result by the offset distance: a ring of two loops.
    palette(&mut h, "Outline Spline");
    let s = h.state_mut();
    assert_eq!(s.doc.eval.spline(&s.doc.scene, u).unwrap().lines.len(), 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    let s = h.state_mut();
    assert_eq!(s.doc.eval.spline(&s.doc.scene, u).unwrap().lines.len(), 1, "one undo step");
    // With one spline selected, the status says what is needed.
    h.state_mut().selection = vec![a];
    palette(&mut h, "Spline Intersection");
    assert!(h.state().status.contains("two or more"), "{}", h.state().status);
}
