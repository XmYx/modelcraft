//! UI tests for the morph target and the Restore brush.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::sculpt::BrushKind;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn drag(h: &mut Harness<'static, ModelApp>, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(button(from, true));
    h.step();
    for k in 1..=10 {
        h.event(egui::Event::PointerMoved(from.lerp(to, k as f32 / 10.0)));
        h.step();
    }
    h.event(button(to, false));
    h.run();
}

fn far(h: &Harness<'static, ModelApp>, target: &[glam::Vec3]) -> f32 {
    h.state().doc.sculpt.as_ref().unwrap().mesh.positions.iter().zip(target).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

#[test]
fn store_a_target_sculpt_and_restore_it_with_the_brush() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    // Clear and Switch are off until a target is stored.
    let clear = h.get_by_role_and_label(Role::Button, "Clear Morph Target");
    assert!(clear.accesskit_node().is_disabled());
    palette(&mut h, "Store Morph Target");
    assert_eq!(h.state().status, "Store morph target");
    assert!(!h.get_by_role_and_label(Role::Button, "Switch with Morph Target").accesskit_node().is_disabled());
    let target = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    // Sculpt with the default brush, then restore over the same place.
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    drag(&mut h, c - egui::vec2(15.0, 0.0), c + egui::vec2(15.0, 0.0));
    let sculpted = far(&h, &target);
    assert!(sculpted > 1e-4);
    palette(&mut h, "Restore Brush");
    assert_eq!(h.state().brush.kind, BrushKind::Restore);
    let undo = h.state().doc.undo.len();
    for _ in 0..4 {
        drag(&mut h, c - egui::vec2(15.0, 0.0), c + egui::vec2(15.0, 0.0));
    }
    assert_eq!(h.state().doc.undo.len(), undo + 4, "a step per stroke");
    assert!(far(&h, &target) < sculpted * 0.5, "{} vs {sculpted}", far(&h, &target));
    // Switch swaps the shape for the target; Ctrl+Z takes it back.
    let now = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    palette(&mut h, "Switch with Morph Target");
    assert!(far(&h, &target) < 1e-6);
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(far(&h, &now) < 1e-6);
    palette(&mut h, "Clear Morph Target");
    assert!(!h.state().doc.sculpt.as_ref().unwrap().mesh.has_morph());
}
