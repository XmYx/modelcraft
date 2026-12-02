//! Grabbing cloth in the app (egui_kittest): the Grab Cloth tool records a drag as one grab and
//! bakes it, Shift at release holds it, Escape drops the tool, and Move Cloth Vertices does the
//! same from typed numbers, all from the keyboard and the palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::cloth::ClothGrab;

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

fn grabs(h: &Harness<'static, ModelApp>, sim: ObjectId) -> Vec<ClothGrab> {
    match &h.state().doc.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Cloth(c) => c.grabs.clone(),
            other => panic!("not cloth: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

/// Let the bake the grab started finish and be stored.
fn settle(h: &mut Harness<'static, ModelApp>) {
    for _ in 0..1000 {
        h.run();
        if !h.state().sim.busy() {
            h.run();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the bake did not finish");
}

/// Drag in the viewport from its centre upwards by `up` pixels, letting go with `release` held.
fn drag(h: &mut Harness<'static, ModelApp>, up: f32, release: Modifiers) {
    let rect = h.get_by_label_contains("Viewport").rect();
    let (a, b) = (rect.center(), rect.center() - egui::vec2(0.0, up));
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(button(a, true, Modifiers::NONE));
    h.step();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(a.lerp(b, k as f32 / 8.0)));
        h.step();
    }
    h.event(button(b, false, release));
    h.step();
    h.step();
}

#[test]
fn a_drag_with_grab_cloth_records_one_grab_and_bakes_it() {
    let (mut h, sim) = cloth();
    palette(&mut h, "Grab Cloth");
    assert!(h.state().sim.grab.on, "{}", h.state().status);
    let undo = h.state().doc.undo.len();
    drag(&mut h, 80.0, Modifiers::NONE);
    let g = grabs(&h, sim);
    assert_eq!(g.len(), 1, "{}", h.state().status);
    // The grab is one undo step and the bake it starts another. The bake runs on its own thread
    // and may already be stored by now, so wait for it before counting: two steps, and undoing
    // the bake leaves the grab.
    settle(&mut h);
    assert_eq!(h.state().doc.undo.len(), undo + 2, "the grab and its bake are one undo step each");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(grabs(&h, sim).len(), 1, "undoing the bake keeps the grab");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(grabs(&h, sim).is_empty(), "the next undo removes the grab");
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.run();
    assert_eq!(grabs(&h, sim).len(), 1, "redo brings the grab and its bake back");
    // Stopped timeline: the pull is spread over the tool's frames from the current frame.
    assert_eq!(g[0].path.len(), crate::cloth_grab_ui::DRAG_FRAMES as usize + 1);
    assert_eq!(g[0].start, h.state().doc.scene.anim.frame);
    let pulled = glam::Vec3::from_array(*g[0].path.last().unwrap());
    assert!(pulled.length() > 0.05 && pulled.y > 0.0, "pulled up the screen: {pulled}");
    assert!(!g[0].hold);
    settle(&mut h);
    // Shift as the button comes up holds the second grab where it ended.
    drag(&mut h, 40.0, Modifiers::SHIFT);
    let g = grabs(&h, sim);
    assert_eq!(g.len(), 2);
    assert!(g[1].hold);
    settle(&mut h);
    // Escape switches the tool off; Clear Cloth Grabs removes both in one step.
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().sim.grab.on);
    palette(&mut h, "Clear Cloth Grabs");
    assert!(grabs(&h, sim).is_empty(), "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(grabs(&h, sim).len(), 2);
}

#[test]
fn move_cloth_vertices_pulls_the_selected_vertices_by_typed_numbers() {
    let (mut h, sim) = cloth();
    {
        let app = h.state_mut();
        app.mode = SelectMode::Vertex;
        app.components.extend([0u32, 1]);
    }
    palette(&mut h, "Move Cloth Vertices");
    for name in ["Offset X", "Offset Y", "Offset Z", "Over frames", "Falloff radius"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Offset Y").set_value_accesskit(1.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Over frames").set_value_accesskit(6.0);
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Hold at the end").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_role_and_label(Role::Button, "Pull Vertices").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let g = grabs(&h, sim);
    assert_eq!(g.len(), 1, "{}", h.state().status);
    assert_eq!(g[0].vertices, vec![0, 1]);
    assert_eq!(g[0].path.len(), 7);
    assert_eq!(g[0].path[6], [0.0, 1.0, 0.0]);
    assert!(g[0].hold);
    assert!(h.query_by_role_and_label(Role::Button, "Pull Vertices").is_none(), "the window closed");
    settle(&mut h);
    // Undo the bake, then the grab.
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    assert!(grabs(&h, sim).is_empty());
}

#[test]
fn the_grab_actions_are_in_the_palette_and_the_menu() {
    for a in [SimAction::GrabCloth, SimAction::MoveClothVertices, SimAction::ClearGrabs] {
        assert!(SimAction::ALL.contains(&a));
    }
}
