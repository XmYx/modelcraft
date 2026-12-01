//! UI tests for deforming while sculpting: Deform by Numbers from the keyboard, and the Deform
//! tool's drag with its preview, commit and Esc.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;

use crate::app::ModelApp;
use crate::sculpt_groups_ui::RegionTool;
use crate::ui_tests::{harness, palette};

fn sculpting() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    h
}

fn positions(h: &Harness<'static, ModelApp>) -> Vec<Vec3> {
    h.state().doc.sculpt.as_ref().expect("sculpting").mesh.positions.clone()
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run();
    h.get_by_role_and_label(role, label).click();
    h.run();
}

#[test]
fn deform_by_numbers_takes_the_focus_and_bends_in_one_undo_step() {
    let mut h = sculpting();
    let before = positions(&h);
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Deform by Numbers");
    h.run();
    assert!(h.state().sculpt_groups.deform.dialog.is_some());
    assert!(h.get_by_role_and_label(Role::ComboBox, "Deform").is_focused(), "the dialog takes the focus");
    h.get_by_role_and_label(Role::SpinButton, "Amount").set_value_accesskit(90.0);
    h.run();
    press(&mut h, Role::RadioButton, "X axis of the deform");
    press(&mut h, Role::Button, "Apply");
    assert!(h.state().sculpt_groups.deform.dialog.is_none());
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert!(h.state().status.starts_with("Bend: 90"), "{}", h.state().status);
    let after = positions(&h);
    assert!(before.iter().zip(&after).any(|(p, q)| p.distance(*q) > 0.1), "the sphere bent");
    // Undo by the keyboard puts it back exactly.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(positions(&h), before);
    assert!(h.state().doc.sculpt.is_some(), "undo keeps sculpting");
    // Esc closes the dialog without changing anything.
    palette(&mut h, "Deform by Numbers");
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().sculpt_groups.deform.dialog.is_none());
    assert_eq!(positions(&h), before);
}

#[test]
fn the_deform_tool_previews_while_dragging_commits_on_release_and_esc_puts_it_back() {
    let mut h = sculpting();
    palette(&mut h, "Deform Tool");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::Deform);
    h.state_mut().sculpt_groups.deform.kind = crate::sculpt_deform_ui::Kind::Twist;
    let before = positions(&h);
    let undo = h.state().doc.undo.len();
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let press_and_move = |h: &mut Harness<'static, ModelApp>| {
        h.event(egui::Event::PointerMoved(c));
        h.step();
        h.event(button(c, true));
        h.step();
        for k in 1..=10 {
            h.event(egui::Event::PointerMoved(c + egui::vec2(12.0 * k as f32, 0.0)));
            h.step();
        }
    };
    press_and_move(&mut h);
    // The preview moves the mesh but makes no step yet.
    assert!(h.state().sculpt_groups.deform.dragging());
    assert!(before.iter().zip(&positions(&h)).any(|(p, q)| p.distance(*q) > 0.05), "the preview shows");
    assert_eq!(h.state().doc.undo.len(), undo);
    let shown = positions(&h);
    h.event(button(c + egui::vec2(120.0, 0.0), false));
    h.run();
    assert!(!h.state().sculpt_groups.deform.dragging());
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one step on release");
    let committed = positions(&h);
    assert!(shown.iter().zip(&committed).all(|(p, q)| p.distance(*q) < 1e-4), "the step is what the preview showed");
    assert!(h.state().status.starts_with("Twist: 60"), "{}", h.state().status);
    // Esc while dragging puts the mesh back and makes no step.
    press_and_move(&mut h);
    assert!(h.state().sculpt_groups.deform.dragging());
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().sculpt_groups.deform.dragging());
    assert_eq!(positions(&h), committed);
    h.event(button(c + egui::vec2(120.0, 0.0), false));
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert_eq!(positions(&h), committed);
    assert_eq!(h.state().status, "Deform cancelled");
}
