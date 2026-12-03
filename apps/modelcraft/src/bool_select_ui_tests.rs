//! kittest tests of booleans on selected faces: run by keyboard from the command palette, one
//! undo step each, the new edges along the cut selected afterwards, and refusals that say why
//! and add nothing.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::boolean::{CutOp, to_tris, volume};
use modelcraft_engine::scene::{ObjectId, StepOp, Transform};

use crate::app::{ModelApp, SelectMode};
use crate::ui_tests::{harness, palette};

fn steps_of(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<StepOp> {
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn mesh_of(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> std::sync::Arc<PolyMesh> {
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn closed(m: &PolyMesh) -> bool {
    (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

fn add(h: &mut Harness<'static, ModelApp>, what: &str) -> ObjectId {
    palette(h, what);
    h.state().selection[0]
}

/// A cube (size 2) with its top inset and pushed down through the bottom, in face mode with the
/// well's four walls and floor selected.
fn cube_with_well(h: &mut Harness<'static, ModelApp>) -> ObjectId {
    h.run();
    let id = add(h, "Add Cube");
    let m = mesh_of(h, id);
    let top = (0..m.face_count() as u32).find(|f| m.face_normal(*f).y > 0.9).unwrap();
    assert!(h.state_mut().run(Command::AddStep { id, op: StepOp::Inset { faces: vec![top], amount: 0.5 } }));
    assert!(h.state_mut().run(Command::AddStep { id, op: StepOp::extrude(vec![top], -3.0) }));
    let m = mesh_of(h, id);
    let well: Vec<u32> =
        (0..m.face_count() as u32).filter(|f| m.face_vertices(*f).all(|v| m.position(v).x.abs() < 0.51 && m.position(v).z.abs() < 0.51)).collect();
    assert_eq!(well.len(), 5);
    h.key_press(Key::Num3);
    h.run();
    assert_eq!(h.state().mode, SelectMode::Face);
    h.state_mut().components = well.into_iter().collect();
    h.run();
    id
}

#[test]
fn the_menu_has_a_booleans_group() {
    let g = crate::menus::mesh_groups().into_iter().find(|g| g.name == "Booleans").expect("Mesh ▸ Booleans");
    assert_eq!(g.items.len(), crate::bool_select_ui::ALL.len());
}

#[test]
fn intersect_with_selection_by_keyboard_is_one_undo_step_and_selects_the_cut() {
    let mut h = harness();
    let id = cube_with_well(&mut h);
    let undo = h.state().doc.undo.len();
    let before = steps_of(&h, id).len();
    palette(&mut h, "Intersect with Selection");
    let steps = steps_of(&h, id);
    assert_eq!(steps.len(), before + 1, "{}", h.state().status);
    assert!(matches!(steps.last(), Some(StepOp::BooleanFaces { mode: CutOp::Intersect, caps: true, cutter: None, .. })));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let m = mesh_of(&mut h, id);
    assert!(closed(&m));
    // A size-2 cube with a 1 × 1 hole through it.
    let v = volume(&to_tris(&m));
    assert!((v - 6.0).abs() < 1e-2, "{v}");
    // The four edges where the well left the bottom are selected, in edge mode.
    assert_eq!(h.state().mode, SelectMode::Edge);
    assert_eq!(h.state().components.len(), 4, "{}", h.state().status);
    for e in h.state().components.clone() {
        let (a, b) = m.edge_vertices(e);
        assert!((m.position(a).y + 1.0).abs() < 1e-4 && (m.position(b).y + 1.0).abs() < 1e-4);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(steps_of(&h, id).len(), before);
}

#[test]
fn slice_with_object_splits_a_sphere_along_a_plane_closed_or_open() {
    let mut h = harness();
    h.run();
    let ball = add(&mut h, "Add Sphere");
    let plane = add(&mut h, "Add Plane");
    h.state_mut().run(Command::SetTransform { id: plane, transform: Transform { translation: Vec3::new(0.0, 0.3, 0.0), ..Default::default() } });
    // The plane is the cutter, the sphere the mesh to change (the active object).
    h.state_mut().selection = vec![plane, ball];
    h.run();
    palette(&mut h, "Slice with Object");
    assert!(matches!(steps_of(&h, ball).last(), Some(StepOp::BooleanFaces { mode: CutOp::Slice, cutter: Some(_), caps: true, .. })), "{}", h.state().status);
    let m = mesh_of(&mut h, ball);
    assert!(closed(&m), "both halves are capped");
    assert!(!h.state().components.is_empty(), "the cut is selected");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(steps_of(&h, ball).is_empty());
    // Open cuts: two open halves.
    palette(&mut h, "Close Boolean Cuts");
    assert!(h.state().modeling.bool_open_cuts);
    h.key_press(Key::Num1);
    h.run();
    h.state_mut().selection = vec![plane, ball];
    palette(&mut h, "Slice with Object");
    assert!(matches!(steps_of(&h, ball).last(), Some(StepOp::BooleanFaces { caps: false, .. })), "{}", h.state().status);
    let m = mesh_of(&mut h, ball);
    assert!(!closed(&m));
    assert!(m.positions().iter().all(|p| (p.length() - 1.0).abs() < 0.05), "no cap faces");
}

#[test]
fn refusals_say_why_and_add_nothing() {
    let mut h = harness();
    h.run();
    let ball = add(&mut h, "Add Sphere");
    let plane = add(&mut h, "Add Plane");
    // No faces selected.
    h.state_mut().selection = vec![ball];
    h.key_press(Key::Num3);
    h.run();
    palette(&mut h, "Union with Selection");
    assert!(h.state().status.contains("Select faces first"), "{}", h.state().status);
    // One object only.
    h.key_press(Key::Num1);
    h.run();
    palette(&mut h, "Difference with Object");
    assert!(h.state().status.contains("Select two objects"), "{}", h.state().status);
    // A plane that does not reach the sphere.
    h.state_mut().run(Command::SetTransform { id: plane, transform: Transform { translation: Vec3::new(0.0, 5.0, 0.0), ..Default::default() } });
    h.state_mut().selection = vec![plane, ball];
    palette(&mut h, "Difference with Object");
    assert!(h.state().status.contains("does not cross"), "{}", h.state().status);
    // A union with an open sheet means nothing.
    h.state_mut().run(Command::SetTransform { id: plane, transform: Transform { translation: Vec3::new(0.0, 0.3, 0.0), ..Default::default() } });
    h.state_mut().selection = vec![plane, ball];
    palette(&mut h, "Union with Object");
    assert!(h.state().status.contains("union needs two closed meshes"), "{}", h.state().status);
    assert!(steps_of(&h, ball).is_empty());
}
