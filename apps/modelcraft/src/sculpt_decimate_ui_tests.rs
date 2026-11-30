//! UI test for Decimate keeping detail where the sculpt mask is.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::StepOp;

use crate::ui_tests::{harness, palette};

#[test]
fn decimate_turns_the_mask_into_keep_weights_unless_asked_not_to() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    // Mask a patch with the mask brush.
    palette(&mut h, "Mask Brush");
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c));
    h.step();
    h.event(button(c, true));
    h.step();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(c + egui::vec2(3.0 * k as f32, 0.0)));
        h.step();
    }
    h.event(button(c + egui::vec2(24.0, 0.0), false));
    h.run();
    assert!(h.state().doc.sculpt.as_ref().unwrap().mesh.mask.iter().any(|m| *m > 0.0));
    let id = h.state().doc.sculpt.as_ref().unwrap().id;
    let keep_of = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| {
        h.state().doc.scene.get(id).unwrap().steps().iter().rev().find_map(|s| match &s.op {
            StepOp::Decimate { keep, .. } => Some(keep.clone()),
            _ => None,
        })
    };
    palette(&mut h, "Decimate");
    let keep = keep_of(&h).expect("a decimate step");
    assert!(!keep.is_empty() && keep.chars().any(|c| c != '0'), "the mask went into the step");
    // Off: no weights.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(h.state().doc.sculpt.is_some(), "undo keeps sculpting");
    h.get_by_role_and_label(Role::CheckBox, "Keep detail where masked").scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Keep detail where masked").click();
    h.run();
    assert!(!h.state().sculpt_groups.decimate_keep_masked);
    palette(&mut h, "Decimate");
    assert_eq!(keep_of(&h).as_deref(), Some(""));
}
