//! Copying skin weights between meshes: same shape gives the same weights and the same
//! deformation, joints are added to an existing skin, the closest-point maths, bounds and errors.

use glam::Vec3;
use modelcraft_anim::skin::SkinWeights;
use modelcraft_anim::transfer::{MAX_CELLS_PER_QUERY, closest_barycentric, transfer_weights};
use modelcraft_scene::ObjectId;

use crate::rig::{BindMethod, RigCommand as R};
use crate::{AnimCommand, Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3], name: &str) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: Some(name.into()) })).unwrap().created[0]
}

fn cube(d: &mut Document, name: &str) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some(name.into()), parent: None }).unwrap().created[0]
}

fn bind(d: &mut Document, mesh: ObjectId, joints: &[ObjectId]) {
    d.execute(Command::Rig(R::BindSkin { mesh, joints: joints.to_vec(), method: BindMethod::Distance, influences: 4, dual_quaternion: false })).unwrap();
}

fn skin(d: &Document, mesh: ObjectId) -> std::sync::Arc<modelcraft_scene::rig::Skin> {
    d.scene.skins_of(mesh).first().unwrap().1.clone()
}

fn world_points(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    let m = d.scene.world_matrix(id);
    d.eval.evaluate(&d.scene, id).mesh.positions().iter().map(|p| m.transform_point3(*p)).collect()
}

/// A two-joint leg and a cube bound to it.
fn rigged(d: &mut Document) -> ([ObjectId; 2], ObjectId) {
    let hip = joint(d, None, [0.0, -1.0, 0.0], "Hip");
    let knee = joint(d, Some(hip), [0.0, 0.2, 0.0], "Knee");
    joint(d, Some(knee), [0.0, 1.0, 0.0], "Ankle");
    let body = cube(d, "Body");
    bind(d, body, &[hip, knee]);
    ([hip, knee], body)
}

#[test]
fn an_identical_mesh_gets_the_same_weights_and_bends_the_same_way() {
    let mut d = Document::new();
    let (j, body) = rigged(&mut d);
    let copy = cube(&mut d, "Copy");
    let rest = world_points(&mut d, copy);
    let n = d.undo.len();
    let out = d.execute(Command::Rig(R::CopyWeights { from: body, to: copy, influences: 4 })).unwrap();
    assert_eq!(d.undo.len(), n + 1, "one undo step");
    assert_eq!(out.created.len(), 1, "a skin is made for the unbound target");
    let (a, b) = (skin(&d, body), skin(&d, copy));
    assert_eq!(a.joints, b.joints);
    for v in 0..8 {
        for jj in 0..2u16 {
            assert!((a.weights.weight(v, jj) - b.weights.weight(v, jj)).abs() < 1e-4, "point {v} joint {jj}");
        }
    }
    // Pose the knee: both meshes move alike, and they did move.
    d.execute(Command::Anim(AnimCommand::SetAttr { id: j[1], path: "rotate.z".into(), value: 40.0 })).unwrap();
    let (pa, pb) = (world_points(&mut d, body), world_points(&mut d, copy));
    assert!(pa.iter().zip(&pb).all(|(p, q)| p.distance(*q) < 1e-3), "{pa:?} vs {pb:?}");
    assert!(pb.iter().zip(&rest).any(|(p, q)| p.distance(*q) > 0.1), "the pose moved the copy");
}

#[test]
fn a_target_skin_keeps_its_joints_and_gains_the_missing_ones() {
    let mut d = Document::new();
    let (j, body) = rigged(&mut d);
    let other = cube(&mut d, "Other");
    bind(&mut d, other, &[j[1]]);
    let out = d.execute(Command::Rig(R::CopyWeights { from: body, to: other, influences: 4 })).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("1 joints added")), "{:?}", out.warnings);
    let s = skin(&d, other);
    assert_eq!(s.joints, vec![j[1], j[0]], "the knee keeps index 0, the hip is added");
    assert_eq!(d.scene.skins_of(other).len(), 1, "no second skin");
}

#[test]
fn copying_needs_a_bound_source_and_a_mesh_target() {
    let mut d = Document::new();
    let (j, body) = rigged(&mut d);
    let plain = cube(&mut d, "Plain");
    assert!(d.execute(Command::Rig(R::CopyWeights { from: plain, to: body, influences: 4 })).is_err(), "the source has no skin");
    assert!(d.execute(Command::Rig(R::CopyWeights { from: body, to: body, influences: 4 })).is_err());
    assert!(d.execute(Command::Rig(R::CopyWeights { from: body, to: j[0], influences: 4 })).is_err(), "a joint is not a mesh");
    assert!(d.execute(Command::Rig(R::CopyWeights { from: body, to: ObjectId(999), influences: 4 })).is_err());
    let c: Command = serde_json::from_str(r#"{"cmd":"rig","op":"copy_weights","from":1,"to":2}"#).unwrap();
    assert_eq!(c, Command::Rig(R::CopyWeights { from: ObjectId(1), to: ObjectId(2), influences: 4 }));
}

#[test]
fn the_closest_point_is_inside_on_an_edge_or_at_a_corner() {
    let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
    let inside = closest_barycentric(Vec3::new(0.25, 0.25, 3.0), a, b, c);
    assert!((inside[0] - 0.5).abs() < 1e-6 && (inside[1] - 0.25).abs() < 1e-6 && (inside[2] - 0.25).abs() < 1e-6, "{inside:?}");
    let edge = closest_barycentric(Vec3::new(0.5, -2.0, 0.0), a, b, c);
    assert!((edge[0] - 0.5).abs() < 1e-6 && (edge[1] - 0.5).abs() < 1e-6 && edge[2] == 0.0, "{edge:?}");
    assert_eq!(closest_barycentric(Vec3::new(3.0, -1.0, 0.0), a, b, c), [0.0, 1.0, 0.0]);
    // A flat triangle (all on a line) is its longest edge; the weights still sum to one.
    let flat = closest_barycentric(Vec3::new(0.5, 1.0, 0.0), a, b, Vec3::new(0.5, 0.0, 0.0));
    assert!((flat.iter().sum::<f32>() - 1.0).abs() < 1e-6, "{flat:?}");
}

#[test]
fn a_far_query_visits_a_bounded_number_of_cells_and_bad_input_is_skipped() {
    // A dense line of source points along X, weights by position; a target far away and one NaN.
    let source: Vec<Vec3> = (0..5000).map(|i| Vec3::new(i as f32 * 0.01, 0.0, 0.0)).collect();
    let mut w = SkinWeights::new(source.len(), 2);
    for v in 0..source.len() {
        let t = v as f32 / source.len() as f32;
        w.set(v, &[(0, 1.0 - t), (1, t)]);
    }
    let tris = vec![[0, 1, 99_999], [0, 1, 2]];
    let target = vec![Vec3::new(1e6, 1e6, 1e6), Vec3::splat(f32::NAN), Vec3::new(49.99, 0.1, 0.0)];
    let (out, stats) = transfer_weights(&source, &tris, &w, &[Some(0), Some(1)], &target, 4);
    assert_eq!(stats.matched, 2, "the NaN point is skipped");
    assert!(stats.cells <= 2 * MAX_CELLS_PER_QUERY, "{} cells", stats.cells);
    assert!((out.weight(2, 1) - 1.0).abs() < 0.01, "the end of the line is all joint 1: {}", out.weight(2, 1));
    // A dropped joint: its share is gone and the rest is renormalised.
    let (out, _) = transfer_weights(&source, &[], &w, &[None, Some(0)], &[Vec3::new(25.0, 0.0, 0.0)], 4);
    assert!((out.weight(0, 0) - 1.0).abs() < 1e-5);
    let (empty, stats) = transfer_weights(&[], &[], &w, &[], &[Vec3::ZERO], 4);
    assert_eq!((empty.points(), stats.matched), (1, 0));
}
