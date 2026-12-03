//! UI tests of painting materials on regions of a mesh: the Materials on surface list (roles,
//! names, selected state), fills and the slot keys from the keyboard, the Material Brush by a
//! pointer drag with one undo step per stroke, picking a slot from a face and deleting a slot in
//! use. They live apart from `ui_tests.rs` so that workstreams appending tests there do not collide.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{ObjectId, StepOp};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn id(h: &Harness<'static, ModelApp>) -> ObjectId {
    h.state().selection[0]
}

fn steps(h: &Harness<'static, ModelApp>) -> Vec<StepOp> {
    h.state().doc.scene.get(id(h)).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn slots(h: &mut Harness<'static, ModelApp>) -> Vec<u32> {
    let id = id(h);
    let st = h.state_mut();
    let m = st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh;
    (0..m.face_count() as u32).map(|f| m.material(f)).collect()
}

/// A sphere in the Paint workspace with two surface materials (added from the palette).
fn painted_sphere(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num3);
    h.run();
    palette(h, "Add Surface Material");
    palette(h, "Add Surface Material");
    assert_eq!(h.state().doc.scene.get(id(h)).unwrap().surface_materials.len(), 2);
}

#[test]
fn the_list_has_roles_names_and_the_selected_slot() {
    let mut h = harness();
    painted_sphere(&mut h);
    assert!(h.query_all_by_role_and_label(Role::List, "Materials on surface").count() == 1);
    let item = |h: &Harness<'static, ModelApp>, name: &str| h.get_by_role_and_label(Role::ListItem, name).accesskit_node().is_selected();
    assert_eq!(item(&h, "Object material"), Some(false));
    assert_eq!(item(&h, "Material 2"), Some(true), "a new material becomes the one painted");
    // The keys step through the slots (wrapping), and the list follows.
    h.key_press_modifiers(Modifiers::COMMAND, Key::OpenBracket);
    h.run();
    assert_eq!(h.state().matpaint.slot, 1);
    assert_eq!(item(&h, "Material 1"), Some(true));
    h.key_press_modifiers(Modifiers::COMMAND, Key::CloseBracket);
    h.key_press_modifiers(Modifiers::COMMAND, Key::CloseBracket);
    h.run();
    assert_eq!(h.state().matpaint.slot, 0);
    // A row is a focusable control: Space on it selects that slot.
    h.get_by_role_and_label(Role::ListItem, "Material 2").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().matpaint.slot, 2);
    // Renaming through the name field (one undo step).
    let before = h.state().doc.undo.len();
    h.get_by_label("Surface material name").focus();
    h.run();
    h.key_press(Key::End);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Home);
    h.event(egui::Event::Text("Rust".into()));
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert_eq!(h.state().doc.scene.get(id(&h)).unwrap().surface_materials[1].name, "Rust");
    assert_eq!(h.state().doc.undo.len(), before + 1);
    assert!(h.query_all_by_role_and_label(Role::ListItem, "Rust").count() == 1);
}

#[test]
fn fill_all_and_fill_selection_by_keyboard_are_one_undo_step_each() {
    let mut h = harness();
    painted_sphere(&mut h);
    let before = h.state().doc.undo.len();
    h.key_press_modifiers(Modifiers::SHIFT, Key::M);
    h.run();
    assert!(matches!(steps(&h).last(), Some(StepOp::FillMaterial { faces, slot: 2 }) if faces.is_empty()), "{:?}", steps(&h));
    assert_eq!(h.state().doc.undo.len(), before + 1);
    assert!(slots(&mut h).iter().all(|s| *s == 2));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(slots(&mut h).iter().all(|s| *s == 0));
    // Fill Selected Faces needs faces selected.
    h.key_press_modifiers(Modifiers::ALT, Key::M);
    h.run();
    assert!(h.state().status.contains("Select"), "{}", h.state().status);
    h.state_mut().mode = crate::app::SelectMode::Face;
    h.state_mut().components = [3u32, 4].into_iter().collect();
    h.run();
    h.key_press_modifiers(Modifiers::ALT, Key::M);
    h.run();
    let s = slots(&mut h);
    assert_eq!((s[3], s[4]), (2, 2));
    assert_eq!(s.iter().filter(|x| **x == 2).count(), 2);
    // The region around face 3 (slot 2) is those two faces; filled with slot 1 from the keyboard.
    h.state_mut().components = [3u32].into_iter().collect();
    h.state_mut().matpaint.slot = 1;
    h.key_press(Key::G);
    h.run();
    let s = slots(&mut h);
    assert_eq!((s[3], s[4]), (1, 1));
    assert_eq!(s.iter().filter(|x| **x != 0).count(), 2);
    // Pick takes the slot from the selected face.
    h.state_mut().matpaint.slot = 0;
    h.key_press(Key::I);
    h.run();
    assert_eq!(h.state().matpaint.slot, 1);
}

#[test]
fn the_brush_paints_only_under_the_stroke_one_undo_step_per_stroke() {
    let mut h = harness();
    painted_sphere(&mut h);
    h.key_press(Key::M);
    h.run();
    assert_eq!(h.state().matpaint.tool, crate::matpaint_ui::Tool::Brush);
    h.state_mut().matpaint.radius = 0.2;
    let rect = h.get_by_label_contains("Viewport").rect();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let before = h.state().doc.undo.len();
    for k in 0..2 {
        let y = k as f32 * 20.0;
        let (a, b) = (rect.center() - egui::vec2(30.0, y), rect.center() + egui::vec2(30.0, -y));
        h.event(egui::Event::PointerMoved(a));
        h.step();
        h.event(button(a, true));
        h.step();
        for i in 1..=8 {
            h.event(egui::Event::PointerMoved(a.lerp(b, i as f32 / 8.0)));
            h.step();
        }
        h.event(button(b, false));
        h.step();
        h.step();
    }
    let strokes = steps(&h).iter().filter(|s| matches!(s, StepOp::MaterialStroke { slot: 2, .. })).count();
    assert_eq!(strokes, 2, "{:?}", steps(&h));
    assert_eq!(h.state().doc.undo.len(), before + 2);
    let s = slots(&mut h);
    let painted = s.iter().filter(|x| **x == 2).count();
    assert!(painted > 0 && painted < s.len() / 4, "{painted} of {} faces", s.len());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(steps(&h).iter().filter(|s| matches!(s, StepOp::MaterialStroke { .. })).count(), 1, "undo takes back one stroke");
    // Turning the vertex colour brush on turns the Material Brush off.
    h.key_press(Key::B);
    h.run();
    assert_eq!(h.state().matpaint.tool, crate::matpaint_ui::Tool::Off);
}

#[test]
fn deleting_a_slot_in_use_gives_its_faces_back_to_the_object_material() {
    let mut h = harness();
    painted_sphere(&mut h);
    h.state_mut().mode = crate::app::SelectMode::Face;
    h.state_mut().components = [0u32].into_iter().collect();
    h.state_mut().matpaint.slot = 1;
    h.key_press_modifiers(Modifiers::ALT, Key::M);
    h.run();
    h.state_mut().components = [1u32].into_iter().collect();
    h.state_mut().matpaint.slot = 2;
    h.key_press_modifiers(Modifiers::ALT, Key::M);
    h.run();
    assert_eq!(&slots(&mut h)[..2], &[1, 2]);
    // Delete slot 1 from the palette: face 0 goes back to 0 and slot 2 becomes slot 1.
    h.state_mut().matpaint.slot = 1;
    let before = h.state().doc.undo.len();
    palette(&mut h, "Delete Surface Material");
    assert_eq!(h.state().doc.undo.len(), before + 1);
    assert_eq!(h.state().doc.scene.get(id(&h)).unwrap().surface_materials.len(), 1);
    assert_eq!(&slots(&mut h)[..2], &[0, 1]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.get(id(&h)).unwrap().surface_materials.len(), 2);
    assert_eq!(&slots(&mut h)[..2], &[1, 2]);
    // The object material cannot be deleted.
    h.state_mut().matpaint.slot = 0;
    palette(&mut h, "Delete Surface Material");
    assert_eq!(h.state().doc.scene.get(id(&h)).unwrap().surface_materials.len(), 2);
}
