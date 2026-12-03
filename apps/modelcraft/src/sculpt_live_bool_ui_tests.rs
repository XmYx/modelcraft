//! kittest tests of boolean parts while sculpting: make the parts, pick a part and its role by
//! keyboard, sculpt it, undo, and make the result real, with the Sculpt menu entries checked in the
//! accessibility tree.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::ops::boolean::BoolOp;
use modelcraft_engine::ops::primitives::Primitive;
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn volume(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> f64 {
    let s = h.state_mut();
    let e = s.doc.eval.evaluate(&s.doc.scene, id);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    modelcraft_engine::ops::remesh::volume(&e.mesh)
}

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

fn press(h: &mut Harness<'static, ModelApp>, label: &str, key: Key) {
    h.get_by_label(label).focus();
    h.run();
    h.key_press(key);
    h.run();
}

fn role(h: &Harness<'static, ModelApp>, id: ObjectId) -> Option<BoolOp> {
    h.state().doc.scene.get(id).and_then(|o| o.bool_role)
}

#[test]
fn boolean_parts_by_keyboard_sculpt_a_part_undo_and_make_it_real() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let ball = h.state().selection[0];
    // Wider than the box's faces, smaller than its corners: it pokes out of all six faces.
    h.state_mut().run(Command::SetPrimitive { id: ball, primitive: Primitive::Sphere { radius: 1.25, segments: 48, rings: 24 } });
    h.state_mut().selection = vec![cube, ball];
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Boolean Parts");
    let g = h.state().selection[0];
    assert_eq!(h.state().doc.scene.boolean_of(cube), Some(g));
    assert_eq!(h.state().doc.scene.boolean_of(ball), Some(g));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    // The Sculpt workspace sculpts the first part.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    assert_eq!(h.state().doc.sculpt.as_ref().map(|s| s.id), Some(cube));
    // Pick the sphere in the panel's part list, by keyboard.
    press(&mut h, "Sphere (Union)", Key::Enter);
    assert_eq!(h.state().doc.sculpt.as_ref().map(|s| s.id), Some(ball));
    // Its role from the palette, then from the panel's role buttons.
    palette(&mut h, "Part Role: Subtract");
    assert_eq!(role(&h, ball), Some(BoolOp::Subtract));
    assert_eq!(h.state().status, "Part role: Subtract");
    let subtract = h.get_by_label("Subtract, part role");
    assert_eq!(subtract.accesskit_node().role(), Role::RadioButton);
    assert_eq!(subtract.accesskit_node().toggled(), Some(Toggled::True));
    press(&mut h, "Intersect, part role", Key::Space);
    assert_eq!(role(&h, ball), Some(BoolOp::Intersect));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(role(&h, ball), Some(BoolOp::Subtract), "a role change is one undo step");
    assert!(h.query_by_label("Sphere (Subtract)").is_some(), "the part list shows the role in words");
    // Sculpting the sphere changes the cut once the stroke ends; undo puts it back.
    let before = volume(&mut h, g);
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    drag(&mut h, c - egui::vec2(20.0, 0.0), c + egui::vec2(20.0, 0.0));
    let after = volume(&mut h, g);
    assert!((after - before).abs() > 1e-4, "{after} vs {before}");
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!((volume(&mut h, g) - before).abs() < 1e-6);
    // Make it real: one closed mesh, the parts kept hidden, sculpting goes on with the result.
    palette(&mut h, "Make Boolean Real");
    let made = h.state().selection[0];
    assert_ne!(made, g);
    let m = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, made).mesh
    };
    assert!(m.face_count() > 0 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e)), "a closed mesh");
    assert!(!h.state().doc.scene.visible(g) && h.state().doc.scene.get(ball).is_some());
    assert_eq!(h.state().doc.sculpt.as_ref().map(|s| s.id), Some(made));
}

#[test]
fn an_open_object_is_refused_with_a_reason_and_the_menu_lists_the_commands() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Plane");
    let sheet = h.state().selection[0];
    h.state_mut().selection = vec![cube, sheet];
    palette(&mut h, "Boolean Parts");
    assert!(h.state().status.contains("not a closed surface"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.boolean_of(cube), None);
    // Too few objects.
    h.state_mut().selection = vec![cube];
    palette(&mut h, "Boolean Parts");
    assert_eq!(h.state().status, "Select two or more closed objects to make boolean parts");
    // Every entry is in the palette's list and under the Sculpt menu, with a label of its own.
    let all = crate::actions::all();
    for o in crate::sculpt_bool_ui::ALL {
        let a = crate::actions::Action::BoolParts(o);
        assert!(all.contains(&a), "{}", a.label());
        assert_eq!(a.menu(), "Sculpt");
        assert_eq!(all.iter().filter(|b| b.label() == a.label()).count(), 1, "{}", a.label());
    }
}
