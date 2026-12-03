//! The `boolean_faces` command: by JSON, with a cutter placed in the world, one undo step,
//! refusals that add nothing.

use modelcraft_scene::{StepOp, Transform};

use crate::{Command, Document};

fn run(d: &mut Document, json: &str) -> crate::Outcome {
    d.execute(serde_json::from_str(json).unwrap_or_else(|e| panic!("{json}: {e}"))).unwrap_or_else(|e| panic!("{json}: {e}"))
}

#[test]
fn a_moved_plane_slices_a_sphere_by_command_and_undo_removes_the_step() {
    let mut d = Document::new();
    let ball = run(&mut d, r#"{"cmd":"add_primitive","kind":"sphere"}"#).created[0];
    let plane = run(&mut d, r#"{"cmd":"add_primitive","kind":"plane"}"#).created[0];
    d.execute(Command::SetTransform { id: plane, transform: Transform { translation: glam::Vec3::new(0.0, 0.5, 0.0), ..Default::default() } }).unwrap();
    let nf = d.eval.steps_output(&d.scene, ball, usize::MAX).mesh.face_count();
    let faces: Vec<u32> = (0..nf as u32).collect();
    let json = format!(r#"{{"cmd":"boolean_faces","id":{},"faces":{faces:?},"mode":"slice","cutter":{}}}"#, ball.0, plane.0);
    let out = run(&mut d, &json);
    assert!(!out.edges.is_empty(), "the cut edges are answered");
    let steps = d.scene.get(ball).unwrap().steps();
    assert!(matches!(&steps[0].op, StepOp::BooleanFaces { cutter: Some(_), caps: true, .. }));
    let m = d.eval.steps_output(&d.scene, ball, usize::MAX).mesh;
    assert!((0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e)));
    // The cut is where the plane is in the world: at y = 0.5.
    for e in &out.edges {
        let (a, b) = m.edge_vertices(*e);
        assert!((m.position(a).y - 0.5).abs() < 1e-4 && (m.position(b).y - 0.5).abs() < 1e-4);
    }
    // The step and the project survive a round trip.
    let j = serde_json::to_string(&steps[0]).unwrap();
    assert_eq!(serde_json::from_str::<modelcraft_scene::Step>(&j).unwrap(), steps[0]);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(ball).unwrap().steps().is_empty());
}

#[test]
fn a_boolean_that_cannot_be_made_adds_no_step() {
    let mut d = Document::new();
    let ball = run(&mut d, r#"{"cmd":"add_primitive","kind":"sphere"}"#).created[0];
    let plane = run(&mut d, r#"{"cmd":"add_primitive","kind":"plane"}"#).created[0];
    d.execute(Command::SetTransform { id: plane, transform: Transform { translation: glam::Vec3::new(0.0, 9.0, 0.0), ..Default::default() } }).unwrap();
    let bad = [
        format!(r#"{{"cmd":"boolean_faces","id":{},"faces":[0,1],"mode":"difference","cutter":{}}}"#, ball.0, plane.0),
        format!(r#"{{"cmd":"boolean_faces","id":{},"faces":[],"mode":"union"}}"#, ball.0),
        format!(r#"{{"cmd":"boolean_faces","id":{},"faces":[999999],"mode":"union"}}"#, ball.0),
        format!(r#"{{"cmd":"boolean_faces","id":{},"faces":[0],"mode":"union","cutter":{}}}"#, ball.0, ball.0),
    ];
    for json in bad {
        let c: Command = serde_json::from_str(&json).unwrap();
        assert!(d.execute(c).is_err(), "{json}");
    }
    assert!(d.scene.get(ball).unwrap().steps().is_empty());
}
