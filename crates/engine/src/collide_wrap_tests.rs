//! The collision and wrap deformers through the engine's commands.

use super::*;
use glam::Vec3;
use modelcraft_ops::deform::{CollideSide, Deformer, MAX_COLLIDE_PASSES, WrapBind, WrapPoint};
use modelcraft_scene::{ObjectId, ObjectKind, Transform};

fn add(doc: &mut Document, kind: &str) -> ObjectId {
    doc.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]
}

fn add_deformer(d: &mut Document, kind: &str, target: ObjectId) -> ObjectId {
    d.execute(Command::AddDeformer { kind: kind.into(), target }).unwrap().created[0]
}

fn positions(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    d.eval.evaluate(&d.scene, id).mesh.positions().to_vec()
}

fn place(d: &mut Document, id: ObjectId, translation: Vec3, scale: Vec3) {
    d.execute(Command::SetTransform { id, transform: Transform { translation, scale, ..Default::default() } }).unwrap();
}

fn set(d: &mut Document, id: ObjectId, deformer: Deformer, target: Option<ObjectId>) -> Result<Outcome, EngineError> {
    d.execute(Command::SetDeformer { id, deformer, limits: None, target, clear_target: false })
}

#[test]
fn a_collision_pushes_the_points_out_of_its_target_and_relaxes_around_the_dent() {
    let mut d = Document::new();
    let ball = add(&mut d, "sphere");
    let block = add(&mut d, "cube");
    // A cube 1 wide whose left half sits inside the unit sphere.
    place(&mut d, block, Vec3::new(1.0, 0.0, 0.0), Vec3::splat(0.5));
    let before = positions(&mut d, ball);
    let inside = |p: &Vec3| (*p - Vec3::new(1.0, 0.0, 0.0)).abs().max_element() < 0.5 - 1e-3;
    let c = add_deformer(&mut d, "collide", ball);
    // No target yet: nothing moves and the evaluation says so.
    assert!(d.eval.evaluate(&d.scene, ball).errors.iter().any(|e| e.message.contains("target")));
    set(&mut d, c, Deformer::Collide { side: CollideSide::Outside, offset: 0.0, passes: 0 }, Some(block)).unwrap();
    let pushed = positions(&mut d, ball);
    assert!(!pushed.iter().any(inside), "no point is left inside the cube");
    assert!(before.iter().zip(&pushed).any(|(a, b)| a != b), "the cube dented the sphere");
    // Points well away from the cube stay put.
    for (a, b) in before.iter().zip(&pushed) {
        if a.x < 0.0 {
            assert_eq!(a, b);
        }
    }
    // Relaxing spreads the dent into points that were not pushed, and still none goes inside.
    set(&mut d, c, Deformer::Collide { side: CollideSide::Outside, offset: 0.0, passes: 4 }, None).unwrap();
    let relaxed = positions(&mut d, ball);
    assert!(!relaxed.iter().any(inside));
    let spread = before.iter().zip(&pushed).zip(&relaxed).filter(|((a, p), r)| *a == *p && (**r - **a).length() > 1e-4).count();
    assert!(spread > 0, "the relax moved points around the dent");
    // An offset keeps them that far off the surface.
    set(&mut d, c, Deformer::Collide { side: CollideSide::Outside, offset: 0.1, passes: 0 }, None).unwrap();
    let off = positions(&mut d, ball);
    // Distance from the cube (zero inside it).
    let from_cube = |p: &Vec3| ((*p - Vec3::new(1.0, 0.0, 0.0)).abs() - Vec3::splat(0.5)).max(Vec3::ZERO).length();
    assert!(off.iter().all(|p| from_cube(p) > 0.1 - 1e-3), "every point keeps the offset");
    assert!(off.iter().all(|p| !inside(p)));
    // One undo step per change.
    d.execute(Command::Undo).unwrap();
    assert_eq!(positions(&mut d, ball), relaxed);
}

#[test]
fn a_collision_can_keep_the_points_inside_its_target() {
    let mut d = Document::new();
    let ball = add(&mut d, "sphere");
    let block = add(&mut d, "cube");
    place(&mut d, block, Vec3::ZERO, Vec3::splat(0.5));
    let c = add_deformer(&mut d, "collide", ball);
    set(&mut d, c, Deformer::Collide { side: CollideSide::Inside, offset: 0.0, passes: 2 }, Some(block)).unwrap();
    let pts = positions(&mut d, ball);
    assert!(pts.iter().all(|p| p.abs().max_element() <= 0.5 + 1e-3), "every point is inside the half-unit cube");
}

#[test]
fn hostile_collision_settings_are_clamped() {
    let mut d = Document::new();
    let ball = add(&mut d, "sphere");
    let block = add(&mut d, "cube");
    let c = add_deformer(&mut d, "collide", ball);
    set(&mut d, c, Deformer::Collide { side: CollideSide::Outside, offset: f32::NAN, passes: u32::MAX }, Some(block)).unwrap();
    match &d.scene.get(c).unwrap().kind {
        ObjectKind::Deformer { deformer: Deformer::Collide { offset, passes, .. }, .. } => {
            assert_eq!(*passes, MAX_COLLIDE_PASSES);
            assert!(offset.is_finite());
        }
        k => panic!("{k:?}"),
    }
    assert!(positions(&mut d, ball).iter().all(|p| p.is_finite()));
}

#[test]
fn a_wrap_follows_its_target_after_binding_and_says_when_it_needs_binding() {
    let mut d = Document::new();
    let ball = add(&mut d, "sphere");
    let cage = add(&mut d, "cube");
    place(&mut d, cage, Vec3::ZERO, Vec3::splat(1.5));
    let rest = positions(&mut d, ball);
    let w = add_deformer(&mut d, "wrap", ball);
    // Binding needs a target.
    assert!(d.execute(Command::BindWrap { id: w }).is_err());
    set(&mut d, w, Deformer::Wrap { strength: 1.0, bind: None }, Some(cage)).unwrap();
    // Not bound yet: the mesh is as it was and the evaluation says what to do.
    let e = d.eval.evaluate(&d.scene, ball);
    assert!(e.errors.iter().any(|e| e.message.contains("not bound")), "{:?}", e.errors);
    assert_eq!(e.mesh.positions(), &rest[..]);
    let steps = d.undo.len();
    d.execute(Command::BindWrap { id: w }).unwrap();
    assert_eq!(d.undo.len(), steps + 1, "binding is one undo step");
    // Bound where it is: nothing moves.
    for (a, b) in rest.iter().zip(positions(&mut d, ball)) {
        assert!((*a - b).length() < 1e-4);
    }
    // Moving the cage carries the mesh with it.
    place(&mut d, cage, Vec3::new(2.0, 0.0, 0.0), Vec3::splat(1.5));
    for (a, b) in rest.iter().zip(positions(&mut d, ball)) {
        assert!((*a + Vec3::new(2.0, 0.0, 0.0) - b).length() < 1e-3, "{a} -> {b}");
    }
    // Stretching the cage stretches the mesh.
    place(&mut d, cage, Vec3::ZERO, Vec3::new(3.0, 1.5, 1.5));
    let stretched = positions(&mut d, ball);
    let width = |v: &[Vec3]| v.iter().map(|p| p.x).fold(f32::MIN, f32::max) - v.iter().map(|p| p.x).fold(f32::MAX, f32::min);
    assert!(width(&stretched) > width(&rest) * 1.5, "{} vs {}", width(&stretched), width(&rest));
    // Half the strength goes half the way.
    let Some(ObjectKind::Deformer { deformer: Deformer::Wrap { bind, .. }, .. }) = d.scene.get(w).map(|o| o.kind.clone()) else { panic!("not a wrap") };
    set(&mut d, w, Deformer::Wrap { strength: 0.5, bind: None }, None).unwrap();
    let half = positions(&mut d, ball);
    assert!((width(&half) - (width(&rest) + width(&stretched)) / 2.0).abs() < 0.05);
    // Setting it without a binding kept the binding; changing the target drops it.
    assert!(matches!(&d.scene.get(w).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wrap { bind: b, .. }, .. } if *b == bind));
    let other = add(&mut d, "cube");
    set(&mut d, w, Deformer::Wrap { strength: 1.0, bind: None }, Some(other)).unwrap();
    assert!(matches!(&d.scene.get(w).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wrap { bind: None, .. }, .. }));
    // Undo brings it back.
    d.execute(Command::Undo).unwrap();
    assert!(matches!(&d.scene.get(w).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wrap { bind: Some(_), .. }, .. }));
    // Its strength is a keyable attribute, and listing attributes does not walk the binding.
    assert_eq!(d.scene.attr(w, "deformer.strength"), Some(0.5));
    assert!(d.scene.get(w).map(modelcraft_scene::attr::list).unwrap().iter().all(|(p, _)| !p.contains("bind")));
}

#[test]
fn a_hostile_wrap_binding_is_harmless() {
    let mut d = Document::new();
    let ball = add(&mut d, "sphere");
    let cage = add(&mut d, "cube");
    let w = add_deformer(&mut d, "wrap", ball);
    let n = positions(&mut d, ball).len();
    // A binding for another mesh: the evaluation asks for a new one and leaves the mesh alone.
    let short = WrapBind { triangles: 12, points: vec![WrapPoint::default(); 3] };
    set(&mut d, w, Deformer::Wrap { strength: 1.0, bind: Some(std::sync::Arc::new(short)) }, Some(cage)).unwrap();
    let e = d.eval.evaluate(&d.scene, ball);
    assert!(e.errors.iter().any(|e| e.message.contains("bind it again")), "{:?}", e.errors);
    // Triangles out of range and numbers that are not finite move nothing.
    let bad = WrapPoint { tri: u32::MAX - 1, uv: [f32::NAN, 1e30], local: [f32::INFINITY, 0.0, 0.0], at: [f32::NAN; 3] };
    let hostile = WrapBind { triangles: 12, points: vec![bad; n] };
    set(&mut d, w, Deformer::Wrap { strength: f32::NAN, bind: Some(std::sync::Arc::new(hostile)) }, None).unwrap();
    assert!(positions(&mut d, ball).iter().all(|p| p.is_finite()));
    // The JSON reads back.
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"set_deformer","id":{},"deformer":{{"kind":"wrap"}}}}"#, w.0)).unwrap();
    d.execute(c).unwrap();
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"bind_wrap","id":{}}}"#, w.0)).unwrap();
    d.execute(c).unwrap();
    assert!(d.eval.evaluate(&d.scene, ball).errors.is_empty());
}
