//! The `extrude_along_spline` command: the spline as placed in the scene becomes a stored path
//! on an Extrude Along Spline step, one undo step; and the Extrude Vertices step.

use glam::Vec3;
use modelcraft_scene::{ObjectId, Spline, StepOp};
use modelcraft_spline::Segment;

use crate::spline::SplineCommand as S;
use crate::{Command, Document};

fn cube(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0]
}

/// A spline object through `points`, moved by `at`.
fn spline(d: &mut Document, points: &[Vec3], at: Vec3) -> ObjectId {
    let id = d.execute(Command::Spline(S::Add { kind: "empty".into(), parent: None, name: None })).unwrap().created[0];
    d.execute(Command::Spline(S::SetCurve { id, spline: Spline::single(Segment::polyline(points, false)) })).unwrap();
    d.execute(Command::SetTransform { id, transform: modelcraft_scene::Transform { translation: at, ..Default::default() } }).unwrap();
    id
}

fn top(m: &modelcraft_scene::PolyMesh) -> u32 {
    (0..m.face_count() as u32).find(|f| m.face_normal(*f).y > 0.9).unwrap()
}

#[test]
fn a_face_follows_the_spline_from_its_own_centre() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let mesh = d.eval.evaluate(&d.scene, id).mesh;
    let f = top(&mesh);
    let start = mesh.face_center(f);
    // A bend, far away from the cube: only its shape counts.
    let s = spline(&mut d, &[Vec3::ZERO, Vec3::new(0.0, 2.0, 0.0), Vec3::new(2.0, 3.0, 0.0)], Vec3::new(20.0, 0.0, 5.0));
    let before = d.undo.len();
    let out =
        d.execute(Command::ExtrudeAlongSpline { id, faces: vec![f], spline: s, segments: 6, twist: 30.0, taper: 0.5, caps: true, individual: false }).unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    assert_eq!(d.undo.len(), before + 1, "one undo step");
    let steps = d.scene.get(id).unwrap().steps().to_vec();
    let Some(StepOp::ExtrudeAlongPath { path, segments: 6, .. }) = steps.last().map(|s| &s.op) else { panic!("{steps:?}") };
    assert_eq!(path.first(), Some(&[0.0, 0.0, 0.0]), "stored from its start");
    let m = d.eval.evaluate(&d.scene, id).mesh;
    assert_eq!(m.face_count(), 6 + 4 * 6);
    assert!(m.face_center(f).distance(start + Vec3::new(2.0, 3.0, 0.0)) < 1e-3, "{:?}", m.face_center(f));
    // The step replays without the spline.
    d.execute(Command::Delete { ids: vec![s] }).unwrap();
    assert_eq!(d.eval.evaluate(&d.scene, id).mesh.face_count(), 6 + 4 * 6);
    // JSON round trip of the command.
    let json = r#"{"cmd":"extrude_along_spline","id":1,"faces":[0],"spline":2}"#;
    let c: Command = serde_json::from_str(json).unwrap();
    assert!(matches!(c, Command::ExtrudeAlongSpline { segments: 8, caps: true, individual: false, .. }));
}

#[test]
fn the_spline_is_taken_into_the_mesh_space() {
    let mut d = Document::new();
    let id = cube(&mut d);
    d.execute(Command::SetTransform { id, transform: modelcraft_scene::Transform { scale: Vec3::splat(2.0), ..Default::default() } }).unwrap();
    let f = top(&d.eval.evaluate(&d.scene, id).mesh);
    let s = spline(&mut d, &[Vec3::ZERO, Vec3::new(0.0, 4.0, 0.0)], Vec3::ZERO);
    d.execute(Command::ExtrudeAlongSpline { id, faces: vec![f], spline: s, segments: 2, twist: 0.0, taper: 1.0, caps: true, individual: false }).unwrap();
    let steps = d.scene.get(id).unwrap().steps().to_vec();
    let Some(StepOp::ExtrudeAlongPath { path, .. }) = steps.last().map(|s| &s.op) else { panic!() };
    assert!((path.last().unwrap()[1] - 2.0).abs() < 1e-4, "4 world units are 2 in a mesh scaled by 2: {path:?}");
}

#[test]
fn bad_requests_fail_without_an_undo_step() {
    let mut d = Document::new();
    let id = cube(&mut d);
    let s = spline(&mut d, &[Vec3::ZERO, Vec3::Y], Vec3::ZERO);
    let point = spline(&mut d, &[Vec3::ONE, Vec3::ONE], Vec3::ZERO);
    let n = d.undo.len();
    let run = |d: &mut Document, id, faces: Vec<u32>, spline| {
        d.execute(Command::ExtrudeAlongSpline { id, faces, spline, segments: u32::MAX, twist: f32::NAN, taper: f32::INFINITY, caps: true, individual: false })
    };
    assert!(run(&mut d, id, vec![], s).is_err(), "no faces");
    assert!(run(&mut d, id, vec![999], s).is_err(), "a face that does not exist");
    assert!(run(&mut d, id, vec![0], id).is_err(), "not a spline");
    assert!(run(&mut d, s, vec![0], s).is_err(), "not a mesh");
    assert!(run(&mut d, id, vec![0], point).is_err(), "no length");
    assert!(run(&mut d, id, vec![0], ObjectId(999)).is_err());
    assert_eq!(d.undo.len(), n);
    // Hostile numbers are clamped.
    run(&mut d, id, vec![0], s).unwrap();
    let steps = d.scene.get(id).unwrap().steps().to_vec();
    let Some(StepOp::ExtrudeAlongPath { segments, twist, taper, .. }) = steps.last().map(|s| s.op.clone()) else { panic!() };
    assert_eq!((segments, twist, taper), (modelcraft_ops::extrude_path::MAX_PATH_SEGMENTS, 0.0, 1.0));
    assert!(d.eval.evaluate(&d.scene, id).errors.is_empty());
}

#[test]
fn a_vertex_extrudes_as_a_step() {
    let mut d = Document::new();
    let id = cube(&mut d);
    d.execute(Command::AddStep { id, op: StepOp::ExtrudeVertices { verts: vec![0], width: 0.2, distance: 0.5 } }).unwrap();
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.is_empty());
    assert_eq!(e.mesh.face_count(), 9);
    // A vertex that no longer exists is reported, not a crash.
    d.execute(Command::AddStep { id, op: StepOp::ExtrudeVertices { verts: vec![500], width: 0.2, distance: 0.5 } }).unwrap();
    assert!(!d.eval.evaluate(&d.scene, id).errors.is_empty());
}
