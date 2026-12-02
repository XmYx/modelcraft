//! kittest tests of Mesh ▸ Transfer from the palette: a cube takes a sphere's surface and
//! normals by closest point, a mesh copies another's shape by point order, each one undo step, and
//! a single selection or mismatched meshes are refused with a reason in the status bar.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::scene::{ObjectId, StepOp};
use modelcraft_engine::{Command, ops::transfer::Sample};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn mesh(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> std::sync::Arc<PolyMesh> {
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn steps(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<StepOp> {
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

#[test]
fn transfer_positions_and_normals_from_the_palette_one_undo_step_each() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Sphere");
    let sphere = h.state().selection[0];
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    let before = mesh(&mut h, cube);
    // One mesh is not enough.
    palette(&mut h, "Transfer Positions");
    h.get_by_label_contains("Select two meshes");
    assert!(steps(&h, cube).is_empty());

    h.state_mut().selection = vec![sphere, cube];
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Transfer Positions");
    assert_eq!(h.state().selection, vec![cube], "{}", h.state().status);
    assert!(matches!(steps(&h, cube).last(), Some(StepOp::SetPositions { .. })));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let s = mesh(&mut h, sphere);
    let radius = s.positions().iter().map(|p| p.length()).fold(0.0f32, f32::max);
    let wrapped = mesh(&mut h, cube);
    assert!(wrapped.positions().iter().all(|p| p.length() <= radius + 1e-4), "the cube's points lie on the sphere");
    assert_ne!(wrapped.positions(), before.positions());

    h.state_mut().selection = vec![sphere, cube];
    palette(&mut h, "Transfer Normals");
    assert!(matches!(steps(&h, cube).last(), Some(StepOp::SetCornerNormals { .. })));
    let m = mesh(&mut h, cube);
    assert!(m.has_custom_normals());
    assert!(
        (0..m.corner_count() as u32).all(|c| m.custom_normal(c).is_some_and(|n| n.dot(m.position(m.origin(c)).normalize()) > 0.9)),
        "normals point out of the sphere"
    );

    // Undo twice: the cube is a cube again.
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    assert!(steps(&h, cube).is_empty());
    assert_eq!(mesh(&mut h, cube).positions(), before.positions());
}

#[test]
fn copy_positions_by_point_order_needs_the_same_topology() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let a = h.state().selection[0];
    palette(&mut h, "Add Cube");
    let b = h.state().selection[0];
    // Give `a` a different shape first: move it as a history step through the engine.
    let moved: Vec<[f32; 3]> = mesh(&mut h, a).positions().iter().map(|p| (*p * 2.0).to_array()).collect();
    assert!(h.state_mut().run(Command::AddStep { id: a, op: StepOp::SetPositions { positions: std::sync::Arc::new(moved.clone()) } }));
    h.state_mut().selection = vec![a, b];
    palette(&mut h, "Copy Positions by Point Order");
    let got: Vec<[f32; 3]> = mesh(&mut h, b).positions().iter().map(|p| p.to_array()).collect();
    assert_eq!(got, moved);
    // A sphere has other point counts: refused, the status says why, nothing recorded.
    palette(&mut h, "Add Sphere");
    let s = h.state().selection[0];
    let n = steps(&h, b).len();
    h.state_mut().selection = vec![s, b];
    palette(&mut h, "Copy Positions by Point Order");
    assert!(h.state().status.contains("same number"), "{}", h.state().status);
    assert_eq!(steps(&h, b).len(), n);
    // The command round-trips through JSON (journal, CLI, scripts).
    let c = Command::TransferAttributes { id: b, source: a, positions: true, normals: false, sample: Sample::Order, max_distance: None };
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains(r#""cmd":"transfer_attributes""#) && j.contains(r#""sample":"order""#), "{j}");
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
}
