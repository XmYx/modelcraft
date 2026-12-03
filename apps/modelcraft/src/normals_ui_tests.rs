//! kittest tests of custom normals from the palette: Average Normals on one selected vertex,
//! Harden Normals on the whole mesh in object mode, Reset Normals, each one undo step.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::normals::NormalMode;
use modelcraft_engine::ops::polyedit::Elements;
use modelcraft_engine::scene::StepOp;

use crate::app::{ModelApp, SelectMode};
use crate::ui_tests::{harness, palette};

fn mesh(h: &mut Harness<'static, ModelApp>) -> std::sync::Arc<PolyMesh> {
    let id = h.state().selection[0];
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn last_step(h: &Harness<'static, ModelApp>) -> Option<StepOp> {
    let id = h.state().selection[0];
    h.state().doc.scene.get(id).and_then(|o| o.steps().last()).map(|s| s.op.clone())
}

#[test]
fn normals_commands_set_and_reset_custom_normals_one_undo_step_each() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = mesh(&mut h);
    assert!(!cube.has_custom_normals());

    // Vertex mode by keyboard, one corner vertex selected: its three corners point out diagonally.
    h.key_press(Key::Num2);
    h.run();
    assert_eq!(h.state().mode, SelectMode::Vertex);
    let v = 0u32;
    h.state_mut().components = [v].into_iter().collect();
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Average Normals");
    assert_eq!(last_step(&h), Some(StepOp::SetNormals { mode: NormalMode::Average, elements: Elements::Vertices, ids: vec![v] }), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // The step is what a project saves and the CLI's add_step takes.
    let step = last_step(&h).unwrap();
    let json = serde_json::to_string(&step).unwrap();
    assert!(json.contains(r#""op":"set_normals""#) && json.contains(r#""mode":"average""#), "{json}");
    assert_eq!(serde_json::from_str::<StepOp>(&json).unwrap(), step);
    let m = mesh(&mut h);
    let diag = m.position(v).normalize();
    let custom: Vec<u32> = (0..m.corner_count() as u32).filter(|c| m.custom_normal(*c).is_some()).collect();
    assert_eq!(custom.len(), 3);
    assert!(custom.iter().all(|c| m.origin(*c) == v && m.custom_normal(*c).is_some_and(|n| n.distance(diag) < 1e-5)));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!mesh(&mut h).has_custom_normals(), "undo takes the step away");

    // Object mode: the whole mesh.
    h.key_press(Key::Num1);
    h.run();
    assert_eq!(h.state().mode, SelectMode::Object);
    palette(&mut h, "Harden Normals");
    let m = mesh(&mut h);
    assert!((0..m.face_count() as u32).all(|f| m.face_half_edges(f).all(|c| m.custom_normal(c).is_some_and(|n| n.distance(m.face_normal(f)) < 1e-5))));
    palette(&mut h, "Average Normals by Face Area");
    let m = mesh(&mut h);
    assert!(m.custom_normal(0).is_some_and(|n| n.distance(m.position(m.origin(0)).normalize()) < 1e-5), "equal faces: the plain average");
    palette(&mut h, "Reset Normals");
    assert!(!mesh(&mut h).has_custom_normals());
    assert_eq!(mesh(&mut h).positions(), cube.positions());
}
