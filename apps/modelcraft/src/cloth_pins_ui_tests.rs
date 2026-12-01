//! Editing cloth pins in the app (egui_kittest): the pin brush paints weights in one undo step
//! and Escape turns it off without losing the selection; the Cloth Pins window sets the
//! selected vertices' weight from the keyboard; pinning from the sculpt mask says when there is
//! no mask.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;

use crate::app::{ModelApp, SelectMode};
use crate::sim_ui::SimAction;
use crate::ui_tests::{harness, palette};

/// A plane with a cloth on it, the cloth selected: (harness, cloth).
fn cloth() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plane");
    palette(&mut h, "Add Cloth");
    let sim = *h.state().selection.first().expect("the cloth is selected");
    assert!(matches!(h.state().doc.scene.get(sim).unwrap().kind, ObjectKind::Sim { .. }), "{}", h.state().status);
    (h, sim)
}

fn weights(h: &Harness<'static, ModelApp>, sim: ObjectId) -> Vec<f32> {
    match &h.state().doc.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Cloth(c) => c.pin_weights.clone(),
            other => panic!("not cloth: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

#[test]
fn the_pin_brush_paints_weights_in_one_undo_step_and_escape_keeps_the_selection() {
    let (mut h, sim) = cloth();
    palette(&mut h, "Paint Pin Weights");
    assert!(h.state().sim.pins.on, "{}", h.state().status);
    // The brush's settings are named fields of the Cloth Pins window.
    h.get_by_role_and_label(Role::SpinButton, "Brush radius").set_value_accesskit(0.5);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Brush strength").set_value_accesskit(1.0);
    h.run();
    assert_eq!((h.state().sim.pins.radius, h.state().sim.pins.strength), (0.5, 1.0));
    let undo = h.state().doc.undo.len();
    let rect = h.get_by_label_contains("Viewport").rect();
    let (a, b) = (rect.center() - egui::vec2(30.0, 0.0), rect.center() + egui::vec2(30.0, 0.0));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(button(a, true));
    h.step();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(a.lerp(b, k as f32 / 8.0)));
        h.step();
    }
    h.event(button(b, false));
    h.step();
    h.step();
    assert_eq!(h.state().doc.undo.len(), undo + 1, "a stroke is one undo step: {}", h.state().status);
    let w = weights(&h, sim);
    assert!(w.iter().any(|x| *x > 0.9), "the stroke painted full weight under it: {w:?}");
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().sim.pins.on);
    assert_eq!(h.state().selection, vec![sim], "Escape is the brush's, not the selection's");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(weights(&h, sim).is_empty());
}

#[test]
fn the_cloth_pins_window_sets_the_selected_vertices_weight_by_keyboard() {
    let (mut h, sim) = cloth();
    {
        let app = h.state_mut();
        app.mode = SelectMode::Vertex;
        app.components.extend([0u32, 1]);
    }
    palette(&mut h, "Cloth Pins");
    h.get_by_role_and_label(Role::SpinButton, "Pin weight").set_value_accesskit(0.75);
    h.run();
    h.get_by_role_and_label(Role::Button, "Set Weight of Selected Vertices").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(weights(&h, sim), vec![0.75, 0.75], "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(weights(&h, sim).is_empty());
}

#[test]
fn pinning_from_the_sculpt_mask_needs_a_mask_and_every_pin_action_is_listed() {
    for a in [SimAction::PaintPins, SimAction::ClothPinsWindow, SimAction::PinMasked, SimAction::ReleaseMasked] {
        assert!(SimAction::ALL.contains(&a));
    }
    let (mut h, _) = cloth();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Pin Sculpt-Masked Cloth Vertices");
    assert_eq!(h.state().doc.undo.len(), undo);
    assert!(h.state().status.contains("sculpt mask"), "{}", h.state().status);
}
