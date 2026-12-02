//! UI test for the Cloth brush: picked by the keyboard, one undo step per stroke.

use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::sculpt::BrushKind;

use crate::ui_tests::{harness, palette};

#[test]
fn the_cloth_brush_is_picked_by_keyboard_and_folds_in_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plane");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    // The command palette is the keyboard path to every brush.
    palette(&mut h, "Cloth Brush");
    assert_eq!(h.state().brush.kind, BrushKind::Cloth);
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let before = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    let undo = h.state().doc.undo.len();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c));
    h.step();
    h.event(button(c, true));
    h.step();
    for k in 1..=12 {
        h.event(egui::Event::PointerMoved(c + egui::vec2(4.0 * k as f32, 0.0)));
        h.step();
    }
    h.event(button(c + egui::vec2(48.0, 0.0), false));
    h.run();
    assert_ne!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before);
}
