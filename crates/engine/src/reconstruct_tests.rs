//! Reconstruct Lower Levels through the document: one undo step, exact top level, stepping down
//! and up, saving, replaying the same commands, and refusals that say why.

use glam::Vec3;
use modelcraft_scene::{ObjectId, StepOp};
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Stroke};

use crate::{Command, DetailOp, Document, EngineError};

fn positions(d: &Document) -> Vec<Vec3> {
    d.sculpt.as_ref().unwrap().mesh.positions.clone()
}

fn far(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

fn detail(id: ObjectId, op: DetailOp) -> Command {
    Command::SculptDetail { id, op }
}

/// A cube subdivided twice by a history step, then sculpted at that density.
fn dense_cube(d: &mut Document) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::AddStep { id, op: StepOp::Subdivide { levels: 2 } }).unwrap();
    d.execute(Command::BeginSculpt { id }).unwrap();
    let dabs =
        (0..6).map(|i| Dab { center: Vec3::new(0.2, 1.0, i as f32 * 0.1).normalize(), view_dir: -Vec3::Y, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
    d.execute(Command::SculptStroke { id, stroke: Stroke { brush: BrushSettings::new(BrushKind::Draw, 0.5), dabs: dabs.collect() } }).unwrap();
    id
}

/// The positions as a set (the order changes when the levels are reconstructed).
fn sorted(mut p: Vec<Vec3>) -> Vec<Vec3> {
    p.sort_by(|a, b| a.to_array().partial_cmp(&b.to_array()).unwrap_or(std::cmp::Ordering::Equal));
    p
}

#[test]
fn a_dense_quad_mesh_gets_its_lower_levels_back() {
    let mut d = Document::new();
    let id = dense_cube(&mut d);
    let sculpted = positions(&d);
    let faces = d.eval.evaluate(&d.scene, id).mesh.face_count();
    let undo = d.undo.len();
    d.execute(detail(id, DetailOp::Reconstruct)).unwrap();
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    let layer = d.sculpt_layer(id).unwrap();
    assert_eq!(layer.level, 2, "two levels under the dense mesh");
    assert_eq!(layer.topology.as_ref().map(|t| t.face_count()), Some(6), "the cube is the base level");
    // The top level is the sculpt, exactly, with its points renumbered.
    let top = positions(&d);
    assert_eq!(sorted(top.clone()), sorted(sculpted.clone()));
    let shown = d.eval.evaluate(&d.scene, id).mesh;
    assert_eq!((shown.face_count(), shown.positions()), (faces, top.as_slice()));
    // A vector displacement bake takes the reconstructed levels (the cube keeps its UVs).
    let (smooth, offsets) = d.sculpted_offsets(id).unwrap();
    assert!(smooth.has_uvs());
    assert_eq!(*offsets, top);
    // Down to the cube and back up: the sculpt comes back.
    d.execute(detail(id, DetailOp::Down)).unwrap();
    d.execute(detail(id, DetailOp::Down)).unwrap();
    assert_eq!(d.sculpt.as_ref().unwrap().mesh.vertex_count(), 8);
    let base = positions(&d);
    for p in &base {
        assert!((p.abs().max_element() - 1.0).abs() < 0.2, "a base point is near a cube corner: {p}");
    }
    d.execute(detail(id, DetailOp::Up)).unwrap();
    d.execute(detail(id, DetailOp::Up)).unwrap();
    assert!(far(&positions(&d), &top) < 1e-4);
    // Undo takes everything back to the single dense level.
    for _ in 0..5 {
        d.execute(Command::Undo).unwrap();
    }
    let layer = d.sculpt_layer(id).unwrap();
    assert_eq!((layer.level, layer.topology.is_none()), (0, true));
    assert_eq!(positions(&d), sculpted);
}

#[test]
fn reconstructed_levels_save_and_replay() {
    let mut d = Document::new();
    let id = dense_cube(&mut d);
    d.execute(detail(id, DetailOp::Reconstruct)).unwrap();
    d.execute(detail(id, DetailOp::Down)).unwrap();
    let low = positions(&d);
    let dir = std::env::temp_dir().join(format!("mc-engine-reconstruct-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("r.modelcraft");
    d.save_as(&path).unwrap();
    let mut back = Document::open(&path).unwrap();
    back.execute(Command::BeginSculpt { id }).unwrap();
    assert_eq!(back.sculpt_layer(id).unwrap().level, 1);
    assert!(far(&positions(&back), &low) < 1e-6);
    // The same commands on a fresh document give the same result.
    let mut again = Document::new();
    let id2 = dense_cube(&mut again);
    again.execute(detail(id2, DetailOp::Reconstruct)).unwrap();
    again.execute(detail(id2, DetailOp::Down)).unwrap();
    assert_eq!(positions(&again), low);
    let j = serde_json::to_string(&detail(id, DetailOp::Reconstruct)).unwrap();
    assert!(j.contains("\"reconstruct\""), "{j}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn meshes_without_lower_levels_are_refused_with_a_reason() {
    let mut d = Document::new();
    // A sphere of triangles.
    let ball = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::BeginSculpt { id: ball }).unwrap();
    let before = d.undo.len();
    match d.execute(detail(ball, DetailOp::Reconstruct)) {
        Err(EngineError::Invalid(m)) => assert!(m.contains("not quads") || m.contains("do not fit"), "{m}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(d.undo.len(), before, "a refusal leaves no undo step");
    // A plain cube has nothing below it.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::BeginSculpt { id: cube }).unwrap();
    match d.execute(detail(cube, DetailOp::Reconstruct)) {
        Err(EngineError::Invalid(m)) => assert!(m.contains("of the 6 quads do not fit"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Levels already there: refused rather than renumbering them.
    d.execute(detail(cube, DetailOp::Up)).unwrap();
    match d.execute(detail(cube, DetailOp::Reconstruct)) {
        Err(EngineError::Invalid(m)) => assert!(m.contains("already has detail levels"), "{m}"),
        other => panic!("{other:?}"),
    }
}
