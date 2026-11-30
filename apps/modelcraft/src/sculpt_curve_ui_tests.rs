//! UI tests for the curve stroke: nothing happens while the line is drawn, the dabs come when
//! the pointer is let go, as one undo step.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::sculpt::StrokeMode;

use crate::ui_tests::{harness, palette};

#[test]
fn a_curve_stroke_sculpts_only_when_the_line_is_finished() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    // Pick the Curve stroke from the Stroke box.
    h.get_by_role_and_label(Role::ComboBox, "Stroke").click();
    h.run();
    h.get_by_label("Curve").click();
    h.run();
    assert_eq!(h.state().brush.stroke, StrokeMode::Curve);
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let before = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    let undo = h.state().doc.undo.len();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let path: Vec<egui::Pos2> = (0..=20).map(|k| c + egui::vec2(-60.0 + 6.0 * k as f32, 20.0 * ((k as f32) * 0.3).sin())).collect();
    h.event(egui::Event::PointerMoved(path[0]));
    h.step();
    h.event(button(path[0], true));
    h.step();
    for p in &path[1..] {
        h.event(egui::Event::PointerMoved(*p));
        h.step();
    }
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before, "drawing the line does not sculpt");
    assert!(h.state().stroke.as_ref().is_some_and(|s| s.maker.curve_points().count() > 5), "the line is being drawn");
    h.event(button(*path.last().unwrap(), false));
    h.run();
    assert_ne!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before, "letting go lays the dabs");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before);
}
