//! Corrective shapes: a sculpted posed copy becomes a pose-driven blend shape that, skinned
//! again, lands where it was sculpted; it fades out away from the pose; JSON, undo, bad input.

use std::sync::Arc;

use glam::{Quat, Vec3};
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::point_deform::PointDeformer;
use modelcraft_scene::{ObjectId, ObjectKind, Source};

use crate::rig::{BindMethod, RigCommand as R};
use crate::{Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3], name: &str) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: Some(name.into()) })).unwrap().created[0]
}

/// A skinned cylinder along Y from −2 to 2 with a three-joint chain up its middle.
fn arm(d: &mut Document) -> (ObjectId, [ObjectId; 3]) {
    let mesh = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: Some("Arm".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Cylinder { radius: 0.4, height: 4.0, sides: 12, rings: 16, caps: true } }).unwrap();
    let a = joint(d, None, [0.0, -2.0, 0.0], "Shoulder");
    let b = joint(d, Some(a), [0.0, 0.0, 0.0], "Elbow");
    let c = joint(d, Some(b), [0.0, 2.0, 0.0], "Wrist");
    d.execute(Command::Rig(R::BindSkin { mesh, joints: vec![a, b, c], method: BindMethod::Distance, influences: 2, dual_quaternion: false })).unwrap();
    (mesh, [a, b, c])
}

fn points(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    d.eval.evaluate(&d.scene, id).mesh.positions().to_vec()
}

fn bend(d: &mut Document, elbow: ObjectId, degrees: f32) {
    d.scene.edit(elbow).unwrap().transform.rotation = Quat::from_rotation_z(degrees.to_radians());
}

fn max_gap(a: &[Vec3], b: &[Vec3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

#[test]
fn a_sculpted_posed_copy_becomes_a_corrective_that_fades_with_the_pose() {
    let mut d = Document::new();
    let (mesh, [_, elbow, _]) = arm(&mut d);
    let rest_skinned = points(&mut d, mesh);
    bend(&mut d, elbow, 90.0);
    let bent = points(&mut d, mesh);
    // A posed copy has the bent points, at the mesh's place.
    let copy = d.execute(Command::Rig(R::PosedCopy { mesh, name: None })).unwrap().created[0];
    assert_eq!(d.scene.get(copy).unwrap().name, "Arm corrective");
    assert!(max_gap(&points(&mut d, copy), &bent) < 1e-5);
    // Sculpt: push the points near the elbow outward.
    let sculpted: Vec<Vec3> = bent.iter().map(|p| if p.length() < 0.8 { *p * 1.3 } else { *p }).collect();
    if let ObjectKind::Mesh { source: Source::Mesh { mesh: m }, .. } = &mut d.scene.edit(copy).unwrap().kind {
        Arc::make_mut(m).set_positions(&sculpted).unwrap();
    }
    let json = format!(r#"{{"cmd":"rig","op":"add_corrective","mesh":{},"from":{},"joint":{},"cone":90}}"#, mesh.0, copy.0, elbow.0);
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    // In the pose, the skinned result is the sculpted shape.
    let now = points(&mut d, mesh);
    assert!(max_gap(&now, &sculpted) < 1e-3, "{}", max_gap(&now, &sculpted));
    // Back at rest (90 degrees away, the edge of the cone) the shape is gone.
    bend(&mut d, elbow, 0.0);
    assert!(max_gap(&points(&mut d, mesh), &rest_skinned) < 1e-4);
    // Half way it is partly there.
    bend(&mut d, elbow, 45.0);
    let half = points(&mut d, mesh);
    let mut plain = d.scene.clone();
    let shapes = d.scene.children(mesh).into_iter().find(|c| matches!(d.scene.get(*c).map(|o| &o.kind), Some(ObjectKind::PointDeformer { .. }))).unwrap();
    plain.edit(shapes).unwrap().visible = false;
    let without = d.eval.evaluate(&plain, mesh).mesh.positions().to_vec();
    let g = max_gap(&half, &without);
    assert!(g > 1e-3 && g < max_gap(&sculpted, &bent), "{g}");
    // The cone, the pose and clearing are changed by command, one undo step each.
    let undo = d.undo.len();
    d.execute(Command::Rig(R::SetCorrective { mesh, target: 0, cone: Some(30.0), pose_now: false, clear: false })).unwrap();
    assert!(max_gap(&points(&mut d, mesh), &without) < 1e-4, "45 degrees is outside a 30 degree cone");
    d.execute(Command::Rig(R::SetCorrective { mesh, target: 0, cone: None, pose_now: true, clear: false })).unwrap();
    assert!(max_gap(&points(&mut d, mesh), &without) > 1e-3, "the current pose drives it fully");
    assert_eq!(d.undo.len(), undo + 2);
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    let ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets } } = &d.scene.get(shapes).unwrap().kind else { panic!() };
    assert!((targets[0].driver.unwrap().cone - 90.0).abs() < 1e-5);
    d.execute(Command::Rig(R::SetCorrective { mesh, target: 0, cone: None, pose_now: false, clear: true })).unwrap();
    assert!(max_gap(&points(&mut d, mesh), &without) < 1e-4, "no longer driven: weight 0");
}

#[test]
fn bad_corrective_input_is_refused_and_changes_nothing() {
    let mut d = Document::new();
    let (mesh, [a, elbow, _]) = arm(&mut d);
    let other = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let copy = d.execute(Command::Rig(R::PosedCopy { mesh, name: Some("Copy".into()) })).unwrap().created[0];
    let before = d.scene.children(mesh).len();
    for bad in [
        R::AddCorrective { mesh, from: other, joint: elbow, cone: 60.0, name: None },
        R::AddCorrective { mesh, from: mesh, joint: elbow, cone: 60.0, name: None },
        R::AddCorrective { mesh, from: copy, joint: other, cone: 60.0, name: None },
        R::AddCorrective { mesh, from: copy, joint: elbow, cone: f32::NAN, name: None },
        // An unsculpted copy has nothing to correct.
        R::AddCorrective { mesh, from: copy, joint: a, cone: 60.0, name: None },
        R::SetCorrective { mesh, target: 0, cone: None, pose_now: true, clear: false },
        R::PosedCopy { mesh: elbow, name: None },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.children(mesh).len(), before);
}
