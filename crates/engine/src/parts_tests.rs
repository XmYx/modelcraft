//! Tests of the `parts` commands: detach, duplicate, separate, combine, align, distribute.

use super::*;
use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};

fn cube_at(d: &mut Document, at: Vec3) -> ObjectId {
    let id = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform { id, transform: Transform { translation: at, ..Transform::default() } }).unwrap();
    id
}

fn faces(d: &mut Document, id: ObjectId) -> usize {
    d.eval.evaluate(&d.scene, id).mesh.face_count()
}

fn world_centre(d: &mut Document, id: ObjectId) -> Vec3 {
    let m = d.eval.evaluate(&d.scene, id).mesh;
    let (lo, hi) = m.bounds();
    d.scene.world_matrix(id).transform_point3((lo + hi) * 0.5)
}

fn parts(d: &mut Document, c: PartsCommand) -> Result<Outcome, EngineError> {
    d.execute(Command::Parts(c))
}

#[test]
fn duplicate_and_detach_faces_make_an_object_in_place() {
    let mut d = Document::new();
    let id = cube_at(&mut d, Vec3::new(1.0, 2.0, 3.0));
    let dup = parts(&mut d, PartsCommand::ExtractFaces { id, faces: vec![0, 1], remove: false }).unwrap().created[0];
    assert_eq!(faces(&mut d, dup), 2);
    assert_eq!(faces(&mut d, id), 6, "duplicating leaves the source whole");
    assert_eq!(d.scene.get(dup).unwrap().transform.translation, Vec3::new(1.0, 2.0, 3.0));
    let det = parts(&mut d, PartsCommand::ExtractFaces { id, faces: vec![0], remove: true }).unwrap().created[0];
    assert_eq!(faces(&mut d, det), 1);
    assert_eq!(faces(&mut d, id), 5, "detaching takes the face out of the source");
    // One undo takes back both halves of the detach.
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(det).is_none());
    assert_eq!(faces(&mut d, id), 6);
    assert!(parts(&mut d, PartsCommand::ExtractFaces { id, faces: vec![99], remove: true }).is_err());
}

#[test]
fn separate_splits_shells_and_combine_joins_them_back_in_place() {
    let mut d = Document::new();
    let a = cube_at(&mut d, Vec3::ZERO);
    let b = cube_at(&mut d, Vec3::new(3.0, 0.0, 0.0));
    let (ca, cb) = (world_centre(&mut d, a), world_centre(&mut d, b));
    let joined = parts(&mut d, PartsCommand::Combine { ids: vec![a, b] }).unwrap().created[0];
    assert!(d.scene.get(a).is_none() && d.scene.get(b).is_none(), "the sources go");
    assert_eq!(faces(&mut d, joined), 12);
    let c = world_centre(&mut d, joined);
    assert!((c - (ca + cb) * 0.5).length() < 1e-4, "nothing moved: {c}");
    let out = parts(&mut d, PartsCommand::Separate { id: joined }).unwrap();
    assert_eq!(out.created.len(), 2);
    assert!(d.scene.get(joined).is_none());
    let mut centres: Vec<f32> = out.created.iter().map(|id| world_centre(&mut d, *id).x).collect();
    centres.sort_by(f32::total_cmp);
    assert!((centres[0] - ca.x).abs() < 1e-4 && (centres[1] - cb.x).abs() < 1e-4, "{centres:?}");
    // A single shell has nothing to separate; undo brings back the joined mesh.
    assert!(parts(&mut d, PartsCommand::Separate { id: out.created[0] }).is_err());
    d.execute(Command::Undo).unwrap();
    assert_eq!(faces(&mut d, joined), 12);
}

#[test]
fn align_and_distribute_move_objects_by_their_bounds() {
    let mut d = Document::new();
    let a = cube_at(&mut d, Vec3::new(0.0, 0.0, 0.0));
    let b = cube_at(&mut d, Vec3::new(5.0, 2.0, 0.0));
    let c = cube_at(&mut d, Vec3::new(7.0, -1.0, 0.0));
    parts(&mut d, PartsCommand::Distribute { ids: vec![a, b, c], axis: 0 }).unwrap();
    assert!((world_centre(&mut d, b).x - 3.5).abs() < 1e-4, "the middle one sits half-way");
    assert!((world_centre(&mut d, c).x - 7.0).abs() < 1e-4, "the outermost stay");
    parts(&mut d, PartsCommand::Align { ids: vec![a, b, c], axis: 1, to: parts::AlignTo::Max }).unwrap();
    for id in [b, c] {
        assert!((world_centre(&mut d, id).y).abs() < 1e-4, "same size: high sides meet where the centres do");
    }
    d.execute(Command::Undo).unwrap();
    assert!((world_centre(&mut d, b).y - 2.0).abs() < 1e-4);
    // An object inside a scaled parent moves by the right amount in world space.
    let g = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    d.execute(Command::SetTransform { id: g, transform: Transform { translation: Vec3::new(0.0, 0.0, 4.0), scale: Vec3::splat(2.0), ..Transform::default() } })
        .unwrap();
    d.execute(Command::Reparent { id: c, parent: Some(g) }).unwrap();
    // Wherever the reparent put it, align brings it back to the first one's centre.
    let mut t = d.scene.get(c).unwrap().transform;
    t.translation.z += 1.5;
    d.execute(Command::SetTransform { id: c, transform: t }).unwrap();
    assert!(world_centre(&mut d, c).z.abs() > 0.5);
    parts(&mut d, PartsCommand::Align { ids: vec![a, c], axis: 2, to: parts::AlignTo::Center }).unwrap();
    assert!(world_centre(&mut d, c).z.abs() < 1e-4, "{}", world_centre(&mut d, c));
}

#[test]
fn refusals_are_errors_not_changes() {
    let mut d = Document::new();
    let a = cube_at(&mut d, Vec3::ZERO);
    let b = cube_at(&mut d, Vec3::X * 3.0);
    let before = d.scene.len();
    assert!(parts(&mut d, PartsCommand::Combine { ids: vec![a] }).is_err());
    assert!(parts(&mut d, PartsCommand::Combine { ids: vec![a, a] }).is_err());
    assert!(parts(&mut d, PartsCommand::Distribute { ids: vec![a, b], axis: 0 }).is_err());
    d.execute(Command::SetLocked { ids: vec![b], locked: true }).unwrap();
    assert!(parts(&mut d, PartsCommand::Combine { ids: vec![a, b] }).is_err());
    d.execute(Command::SetLocked { ids: vec![b], locked: false }).unwrap();
    d.execute(Command::Reparent { id: b, parent: Some(a) }).unwrap();
    assert!(parts(&mut d, PartsCommand::Separate { id: a }).is_err(), "objects inside it");
    assert_eq!(d.scene.len(), before);
    // Every op is listed for the command reference.
    for (op, _) in parts::COMMANDS {
        assert!(!op.is_empty());
    }
}

#[test]
fn a_fracture_seeded_at_points_splits_into_piece_objects_in_one_step() {
    use crate::ProceduralCommand as P;
    use modelcraft_scene::generator::Generator;
    let mut d = Document::new();
    let frac = d.execute(Command::Procedural(P::AddGenerator { kind: "fracture".into(), inputs: vec![] })).unwrap().created[0];
    // A second object inside: a plane whose four corners seed four pieces.
    let seeds = d.execute(Command::AddPrimitive { kind: "plane".into(), name: None, parent: Some(frac) }).unwrap().created[0];
    d.execute(Command::SetTransform { id: seeds, transform: Transform { scale: Vec3::splat(0.25), ..Transform::default() } }).unwrap();
    let g = Generator::Fracture { pieces: 12, seed: 1, gap: 0.0, from_points: true };
    d.execute(Command::Procedural(P::SetGenerator { id: frac, generator: g })).unwrap();
    let m = d.eval.evaluate(&d.scene, frac).mesh;
    let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
    let corners = d.eval.evaluate(&d.scene, seeds).mesh.vertex_count();
    assert_eq!(patches.len(), corners.min(256), "one piece per point of the second object");
    // Split: a group with one object per piece, the fracture hidden, one undo step.
    let before = d.undo.len();
    let out = parts(&mut d, PartsCommand::Pieces { id: frac }).unwrap();
    assert_eq!(d.undo.len(), before + 1);
    let group = out.created[0];
    assert!(matches!(d.scene.get(group).unwrap().kind, ObjectKind::Group));
    assert_eq!(d.scene.children(group).len(), patches.len());
    assert!(!d.scene.get(frac).unwrap().visible);
    // The pieces sit where they were: their meshes together fill the same box as the fracture.
    let (lo, hi) = m.bounds();
    let world_fracture = d.scene.world_matrix(frac);
    for c in d.scene.children(group) {
        let w = world_centre(&mut d, c);
        let local = world_fracture.inverse().transform_point3(w);
        assert!(local.cmpge(lo - Vec3::splat(1e-3)).all() && local.cmple(hi + Vec3::splat(1e-3)).all(), "{local}");
        // Each piece's own points are centred on its origin (the transform carries the place).
        let own = d.eval.evaluate(&d.scene, c).mesh;
        let mean = own.positions().iter().copied().sum::<Vec3>() / own.vertex_count().max(1) as f32;
        assert!(mean.length() < 1e-3, "origin at the piece's centre: {mean}");
    }
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(group).is_none());
    assert!(d.scene.get(frac).unwrap().visible);
    // An object that makes no geometry is refused. (A cube primitive has a patch per face, so
    // it splits into six.)
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(parts(&mut d, PartsCommand::Pieces { id: group }).is_err());
    let cube = cube_at(&mut d, Vec3::ZERO);
    assert_eq!(parts(&mut d, PartsCommand::Pieces { id: cube }).unwrap().created.len(), 7, "a group and six faces");
    let json = format!(r#"{{"cmd":"parts","op":"pieces","id":{}}}"#, frac.0);
    assert!(d.execute(serde_json::from_str::<Command>(&json).unwrap()).is_ok());
}
