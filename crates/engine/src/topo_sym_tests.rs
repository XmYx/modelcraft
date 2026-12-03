//! Topological symmetry through commands: finding the pairs, strokes that name the seed, and a
//! replay of the journal that is the same to the last bit.

use glam::Vec3;
use modelcraft_scene::ObjectId;
use modelcraft_sculpt::{BrushKind, BrushSettings, Dab, Stroke, TopoSeed};

use crate::{Command, Document, EngineError};

/// A sheet of `n × n` quads in the XY plane, its right half bent back by one radian about the
/// seam x = 0: the same connectivity on both sides, different shapes.
fn bent_sheet(n: u32) -> (Vec<[f32; 3]>, Vec<Vec<u32>>) {
    let k = n + 1;
    let (s, c) = 1.0f32.sin_cos();
    let mut pos = Vec::new();
    for j in 0..k {
        for i in 0..k {
            let (x, y) = (-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * j as f32 / n as f32);
            pos.push(if x > 0.0 { [x * c, y, -x * s] } else { [x, y, 0.0] });
        }
    }
    let faces = (0..n).flat_map(|j| (0..n).map(move |i| i + j * k)).map(|v| vec![v, v + 1, v + 1 + k, v + k]).collect();
    (pos, faces)
}

fn sculpting(d: &mut Document, n: u32) -> ObjectId {
    let (positions, faces) = bent_sheet(n);
    let id = d.execute(Command::AddMesh { name: None, parent: None, positions, faces }).unwrap().created[0];
    d.execute(Command::BeginSculpt { id }).unwrap();
    id
}

fn positions(d: &Document) -> Vec<Vec3> {
    d.sculpt.as_ref().unwrap().mesh.positions.clone()
}

fn draw(seed: TopoSeed) -> Stroke {
    let mut brush = BrushSettings::new(BrushKind::Draw, 0.35);
    brush.symmetry.topo = Some(seed);
    Stroke { brush, dabs: vec![Dab { center: Vec3::new(-0.5, 0.0, 0.0), view_dir: -Vec3::Z, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }; 3] }
}

#[test]
fn find_pairs_then_a_stroke_mirrors_onto_the_bent_side_and_replays_exactly() {
    let n = 16;
    let mut d = Document::new();
    let id = sculpting(&mut d, n);
    let undo = d.undo.len();
    d.execute(Command::SculptTopoPairs { id, edge: None, axis: 0 }).unwrap();
    assert_eq!(d.undo.len(), undo, "finding pairs is not an edit");
    let pairs = d.sculpt.as_ref().unwrap().mesh.cached_topo_pairs().unwrap();
    assert_eq!(pairs.seam_count(), (n + 1) as usize);
    let seed = pairs.seed();
    let before = positions(&d);
    let cmd = Command::SculptStroke { id, stroke: draw(seed) };
    // The seed travels in the journal line.
    let line = serde_json::to_string(&cmd).unwrap();
    assert!(line.contains("\"topo\""), "{line}");
    d.execute(cmd.clone()).unwrap();
    let after = positions(&d);
    let k = n + 1;
    let (left, right) = ((4 + (n / 2) * k) as usize, (n - 4 + (n / 2) * k) as usize);
    let (dl, dr) = (after[left] - before[left], after[right] - before[right]);
    assert!(dl.z > 1e-3);
    assert!((dl.length() - dr.length()).abs() < 1e-4);
    // The right side's normal is the bent one: (sin 1, 0, cos 1).
    assert!(dr.normalize().dot(Vec3::new(1.0f32.sin(), 0.0, 1.0f32.cos())) > 0.999, "{dr}");
    // Replaying the same line on a fresh document gives the same positions, bit for bit.
    let mut again = Document::new();
    let id2 = sculpting(&mut again, n);
    assert_eq!(id, id2);
    again.execute(serde_json::from_str(&line).unwrap()).unwrap();
    assert!(positions(&again).iter().zip(&after).all(|(a, b)| a.to_array().map(f32::to_bits) == b.to_array().map(f32::to_bits)));
    // Undo puts both sides back.
    d.execute(Command::Undo).unwrap();
    assert_eq!(positions(&d), before);
}

#[test]
fn an_asymmetric_mesh_fails_with_a_count_and_hostile_edges_are_refused() {
    let mut d = Document::new();
    let (points, mut faces) = bent_sheet(4);
    // Split one quad on the right into two triangles.
    let q = faces.remove(7);
    faces.push(vec![q[0], q[1], q[2]]);
    faces.push(vec![q[0], q[2], q[3]]);
    let id = d.execute(Command::AddMesh { name: None, parent: None, positions: points, faces }).unwrap().created[0];
    d.execute(Command::BeginSculpt { id }).unwrap();
    match d.execute(Command::SculptTopoPairs { id, edge: None, axis: 0 }) {
        Err(EngineError::Invalid(why)) => assert!(why.contains("vertices have no mirror partner"), "{why}"),
        other => panic!("{other:?}"),
    }
    for edge in [[0, u32::MAX], [0, 24], [7, 7], [2, 3]] {
        assert!(matches!(d.execute(Command::SculptTopoPairs { id, edge: Some(edge), axis: 0 }), Err(EngineError::Invalid(_))), "{edge:?}");
    }
    // The axis is clamped, never indexed out of range.
    assert!(d.execute(Command::SculptTopoPairs { id, edge: None, axis: 200 }).is_err());
    // A stroke naming a seed with no pairing still runs, without the mirror.
    let before = positions(&d);
    d.execute(Command::SculptStroke { id, stroke: draw(TopoSeed { a: 0, b: 1, across: false }) }).unwrap();
    assert_ne!(positions(&d), before);
}
