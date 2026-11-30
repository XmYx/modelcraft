//! kittest tests of the parts and arrangement commands, each by keyboard through the palette as
//! one undo step, and the Mesh menu's submenu by the accessibility tree.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::{ObjectId, Transform};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn faces(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> usize {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh.face_count()
}

fn undo(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
}

fn cube_at(h: &mut Harness<'static, ModelApp>, x: f32) -> ObjectId {
    palette(h, "Add Cube");
    let id = h.state().selection[0];
    h.state_mut().run(Command::SetTransform { id, transform: Transform { translation: glam::Vec3::X * x, ..Transform::default() } });
    id
}

#[test]
fn detach_faces_by_keyboard_is_one_undo_step() {
    let mut h = harness();
    h.run();
    let id = cube_at(&mut h, 0.0);
    h.key_press(Key::Num4);
    h.run();
    h.state_mut().components = [0u32, 1].into_iter().collect();
    let objects = h.state().doc.scene.len();
    let undo_len = h.state().doc.undo.len();
    palette(&mut h, "Detach Faces");
    assert_eq!(h.state().doc.scene.len(), objects + 1);
    let part = h.state().selection[0];
    assert_ne!(part, id);
    assert_eq!(faces(&mut h, part), 2);
    assert_eq!(faces(&mut h, id), 4);
    assert_eq!(h.state().doc.undo.len(), undo_len + 1);
    undo(&mut h);
    assert_eq!(h.state().doc.scene.len(), objects);
    assert_eq!(faces(&mut h, id), 6);
}

#[test]
fn combine_then_separate_by_keyboard() {
    let mut h = harness();
    h.run();
    let a = cube_at(&mut h, 0.0);
    let b = cube_at(&mut h, 3.0);
    h.state_mut().selection = vec![a, b];
    palette(&mut h, "Combine Objects");
    let joined = h.state().selection[0];
    assert_eq!(faces(&mut h, joined), 12);
    assert!(h.state().doc.scene.get(a).is_none());
    palette(&mut h, "Separate Shells");
    assert!(h.state().doc.scene.get(joined).is_none());
    assert_eq!(h.state().doc.scene.len(), 2);
    undo(&mut h);
    undo(&mut h);
    assert!(h.state().doc.scene.get(a).is_some() && h.state().doc.scene.get(b).is_some());
}

#[test]
fn distribute_and_align_by_keyboard() {
    let mut h = harness();
    h.run();
    let a = cube_at(&mut h, 0.0);
    let b = cube_at(&mut h, 5.0);
    let c = cube_at(&mut h, 7.0);
    h.state_mut().selection = vec![a, b, c];
    palette(&mut h, "Distribute on X");
    assert!((h.state().doc.scene.get(b).unwrap().transform.translation.x - 3.5).abs() < 1e-4);
    // The active object (the last selected) stays; the others line up with it.
    h.state_mut().selection = vec![b, c, a];
    palette(&mut h, "Align Centres on X");
    for id in [b, c] {
        assert!(h.state().doc.scene.get(id).unwrap().transform.translation.x.abs() < 1e-4);
    }
    // Too few objects: the status says so and nothing changes.
    h.state_mut().selection = vec![a];
    let undo_len = h.state().doc.undo.len();
    palette(&mut h, "Distribute on Y");
    assert_eq!(h.state().doc.undo.len(), undo_len);
    assert!(h.state().status.contains("at least 3"), "{}", h.state().status);
}

#[test]
fn the_mesh_menu_has_parts_and_arrangement() {
    let mut h = harness();
    h.run();
    h.get_by_label("Mesh").click();
    h.run();
    h.run();
    h.get_by_label("Parts and Arrangement");
}
