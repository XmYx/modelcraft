//! The along-spline and explode deformers through the engine's commands.

use super::*;
use crate::spline::SplineCommand;
use glam::Vec3;
use modelcraft_ops::deform::{Along, Deformer};
use modelcraft_scene::{ObjectId, ObjectKind};

fn add(doc: &mut Document, kind: &str) -> ObjectId {
    doc.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]
}

fn add_deformer(d: &mut Document, kind: &str, target: ObjectId) -> ObjectId {
    d.execute(Command::AddDeformer { kind: kind.into(), target }).unwrap().created[0]
}

fn positions(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    d.eval.evaluate(&d.scene, id).mesh.positions().to_vec()
}

fn set(d: &mut Document, id: ObjectId, deformer: Deformer, target: Option<ObjectId>) -> Result<Outcome, EngineError> {
    d.execute(Command::SetDeformer { id, deformer, limits: None, target, clear_target: false })
}

#[test]
fn a_mesh_follows_a_spline_along_its_axis() {
    let mut d = Document::new();
    let rod = add(&mut d, "cylinder");
    let before = positions(&mut d, rod);
    let radius = before.iter().map(|p| (p.x * p.x + p.z * p.z).sqrt()).fold(0.0f32, f32::max);
    // A half circle of radius 1 in the XY plane.
    let arc = d.execute(Command::Spline(SplineCommand::Add { kind: "arc".into(), parent: None, name: None })).unwrap().created[0];
    let follow = add_deformer(&mut d, "along_spline", rod);
    // No spline yet: the evaluation says what is missing; a mesh is not a spline.
    assert!(d.eval.evaluate(&d.scene, rod).errors.iter().any(|e| e.message.contains("target")));
    let other = add(&mut d, "cube");
    assert!(set(&mut d, follow, Deformer::AlongSpline { axis: Along::Y, offset: 0.0, stretch: true, roll: 0.0 }, Some(other)).is_err());
    set(&mut d, follow, Deformer::AlongSpline { axis: Along::Y, offset: 0.0, stretch: true, roll: 0.0 }, Some(arc)).unwrap();
    let bent = positions(&mut d, rod);
    assert!(d.eval.evaluate(&d.scene, rod).errors.is_empty());
    // Stretched over the half circle: every point stays within the rod's radius of the arc.
    for p in &bent {
        let off_arc = ((p.x * p.x + p.y * p.y).sqrt() - 1.0).abs().max(p.z.abs());
        assert!(off_arc <= radius + 1e-3, "{p} is {off_arc} off the arc");
    }
    // The two ends sit at the arc's two ends, (1, 0) and (-1, 0).
    let lowest = before.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let highest = before.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let end = |y: f32| bent.iter().zip(&before).filter(|(_, b)| (b.y - y).abs() < 1e-5).map(|(a, _)| *a).sum::<Vec3>();
    let n = |y: f32| before.iter().filter(|b| (b.y - y).abs() < 1e-5).count() as f32;
    assert!((end(lowest) / n(lowest) - Vec3::new(1.0, 0.0, 0.0)).length() < 0.05, "{}", end(lowest) / n(lowest));
    assert!((end(highest) / n(highest) - Vec3::new(-1.0, 0.0, 0.0)).length() < 0.05, "{}", end(highest) / n(highest));
    // Moving the spline moves the mesh (the cache follows the target).
    d.execute(Command::SetTransform { id: arc, transform: modelcraft_scene::Transform { translation: Vec3::new(0.0, 0.0, 5.0), ..Default::default() } })
        .unwrap();
    // The arc now lies in the plane z = 5; points sit up to the rod's radius off it.
    assert!(positions(&mut d, rod).iter().all(|p| (p.z - 5.0).abs() <= radius + 1e-3));
    // Not stretched, offset half way and rolled: still finite, still near the circle's plane.
    set(&mut d, follow, Deformer::AlongSpline { axis: Along::Y, offset: 0.5, stretch: false, roll: 90.0 }, None).unwrap();
    assert!(positions(&mut d, rod).iter().all(|p| p.is_finite()));
    // Hostile numbers.
    set(&mut d, follow, Deformer::AlongSpline { axis: Along::Normal, offset: f32::NAN, stretch: true, roll: f32::INFINITY }, None).unwrap();
    assert!(positions(&mut d, rod).iter().all(|p| p.is_finite()));
}

#[test]
fn a_mesh_goes_round_a_closed_spline_and_its_ends_meet() {
    let mut d = Document::new();
    let rod = add(&mut d, "cylinder");
    let before = positions(&mut d, rod);
    let radius = before.iter().map(|p| (p.x * p.x + p.z * p.z).sqrt()).fold(0.0f32, f32::max);
    let circle = d.execute(Command::Spline(SplineCommand::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    let ring: Vec<Vec3> = d.eval.spline(&d.scene, circle).unwrap().lines[0].points.clone();
    let off_ring = |p: Vec3| ring.iter().map(|q| q.distance(p)).fold(f32::MAX, f32::min);
    let follow = add_deformer(&mut d, "along_spline", rod);
    set(&mut d, follow, Deformer::AlongSpline { axis: Along::Y, offset: 0.0, stretch: true, roll: 0.0 }, Some(circle)).unwrap();
    let bent = positions(&mut d, rod);
    assert!(d.eval.evaluate(&d.scene, rod).errors.is_empty());
    // Stretched round the whole circle, closing segment included: the two end caps meet.
    let lowest = before.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let highest = before.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let centre = |y: f32| {
        let at: Vec<Vec3> = bent.iter().zip(&before).filter(|(_, b)| (b.y - y).abs() < 1e-5).map(|(a, _)| *a).collect();
        at.iter().sum::<Vec3>() / at.len() as f32
    };
    assert!(centre(lowest).distance(centre(highest)) < 0.05, "{} and {}", centre(lowest), centre(highest));
    // Not stretched and started near the end, the rod runs on round the circle, not off it.
    set(&mut d, follow, Deformer::AlongSpline { axis: Along::Y, offset: 0.95, stretch: false, roll: 0.0 }, None).unwrap();
    for p in positions(&mut d, rod) {
        assert!(off_ring(p) <= radius + 0.05, "{p} is {} off the circle", off_ring(p));
    }
}

#[test]
fn an_explosion_breaks_the_mesh_into_faces_that_fly_apart() {
    let mut d = Document::new();
    let cube = add(&mut d, "cube");
    let faces = d.eval.evaluate(&d.scene, cube).mesh.face_count();
    let boom = add_deformer(&mut d, "explode", cube);
    let spread = |d: &mut Document, strength: f32| {
        set(d, boom, Deformer::Explode { strength, distance: 2.0, spin: 0.0, gravity: 0.0, seed: 1 }, None).unwrap();
        d.eval.evaluate(&d.scene, cube).mesh
    };
    // At no strength the faces sit where they were, each with its own corners.
    let m = spread(&mut d, 0.0);
    assert_eq!(m.face_count(), faces);
    assert_eq!(m.vertex_count(), faces * 4);
    m.validate().unwrap();
    let centres: Vec<Vec3> = (0..m.face_count() as u32).map(|f| m.face_center(f)).collect();
    // At full strength each face moved 2 away from the deformer's origin, keeping its shape.
    let m = spread(&mut d, 1.0);
    for f in 0..m.face_count() as u32 {
        let c = m.face_center(f);
        let c0 = centres[f as usize];
        assert!((c - (c0 + c0.normalize() * 2.0)).length() < 1e-4, "face {f}: {c0} -> {c}");
    }
    // Gravity pulls down and spin turns faces, all finite and seeded.
    set(&mut d, boom, Deformer::Explode { strength: 1.0, distance: 0.0, spin: 180.0, gravity: 3.0, seed: 9 }, None).unwrap();
    let a = positions(&mut d, cube);
    assert!(a.iter().all(|p| p.is_finite()));
    let low = d.eval.evaluate(&d.scene, cube).mesh;
    assert!((0..low.face_count() as u32).all(|f| low.face_center(f).y < centres[f as usize].y - 2.9));
    // Its strength is keyable and the explosion runs after the other deformers.
    assert_eq!(d.scene.attr(boom, "deformer.strength"), Some(1.0));
    add_deformer(&mut d, "twist", cube);
    let e = d.eval.evaluate(&d.scene, cube);
    assert_eq!(e.mesh.face_count(), faces);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    // Hostile numbers stay finite.
    set(&mut d, boom, Deformer::Explode { strength: f32::NAN, distance: f32::INFINITY, spin: f32::NAN, gravity: -1e30, seed: 0 }, None).unwrap();
    assert!(positions(&mut d, cube).iter().all(|p| p.is_finite()));
    // Undo takes the explosion settings back one step at a time.
    d.execute(Command::Undo).unwrap();
    assert!(matches!(&d.scene.get(boom).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Explode { spin, .. }, .. } if *spin == 180.0));
}
