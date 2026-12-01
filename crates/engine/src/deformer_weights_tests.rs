//! Deformer weights per point through the `deformer_weights` command.

use super::*;
use crate::deformer_weights::{MAX_PASSES, WeightsOp};
use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind};

fn setup() -> (Document, ObjectId, ObjectId, Vec<Vec3>, Vec<Vec3>) {
    let mut d = Document::new();
    let rod = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: None }).unwrap().created[0];
    let rest = d.eval.evaluate(&d.scene, rod).mesh.positions().to_vec();
    let twist = d.execute(Command::AddDeformer { kind: "twist".into(), target: rod }).unwrap().created[0];
    let full = d.eval.evaluate(&d.scene, rod).mesh.positions().to_vec();
    (d, rod, twist, rest, full)
}

fn pts(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    d.eval.evaluate(&d.scene, id).mesh.positions().to_vec()
}

fn weights(d: &Document, id: ObjectId) -> Option<Vec<f32>> {
    match &d.scene.get(id).unwrap().kind {
        ObjectKind::Deformer { weights, .. } => weights.as_ref().map(|w| (**w).clone()),
        _ => None,
    }
}

fn op(d: &mut Document, id: ObjectId, op: WeightsOp) {
    let steps = d.undo.len();
    d.execute(Command::DeformerWeights { id, op }).unwrap();
    assert_eq!(d.undo.len(), steps + 1, "one undo step");
}

#[test]
fn weights_scale_each_points_share_of_the_move() {
    let (mut d, rod, twist, rest, full) = setup();
    assert_ne!(rest, full, "the twist moves the rod");
    // Nothing: the mesh is as it was.
    op(&mut d, twist, WeightsOp::Fill { value: 0.0 });
    assert_eq!(pts(&mut d, rod), rest);
    // Half: every point halfway.
    op(&mut d, twist, WeightsOp::Fill { value: 0.5 });
    for ((p, r), f) in pts(&mut d, rod).iter().zip(&rest).zip(&full) {
        assert!((*p - (*r + (*f - *r) * 0.5)).length() < 1e-5);
    }
    // Set two points to full; invert swaps them with the rest.
    op(&mut d, twist, WeightsOp::Set { points: vec![0, 1, 999_999], value: 1.0 });
    let w = weights(&d, twist).unwrap();
    assert_eq!((w[0], w[1], w[2]), (1.0, 1.0, 0.5));
    op(&mut d, twist, WeightsOp::Invert);
    let w = weights(&d, twist).unwrap();
    assert_eq!((w[0], w[2]), (0.0, 0.5));
    // Clear: full strength again, and undo brings the map back.
    op(&mut d, twist, WeightsOp::Clear);
    assert_eq!(pts(&mut d, rod), full);
    d.execute(Command::Undo).unwrap();
    assert!(weights(&d, twist).is_some());
}

#[test]
fn paint_adds_within_the_brush_and_smooth_spreads_it() {
    let (mut d, _rod, twist, rest, _) = setup();
    op(&mut d, twist, WeightsOp::Fill { value: 0.0 });
    // Paint at the top of the rod.
    let top = rest.iter().copied().fold(Vec3::splat(f32::MIN), |a, p| if p.y > a.y { p } else { a });
    op(&mut d, twist, WeightsOp::Paint { center: top.to_array(), radius: 0.6, strength: 0.8 });
    let w = weights(&d, twist).unwrap();
    for (p, x) in rest.iter().zip(&w) {
        if p.distance(top) >= 0.6 {
            assert_eq!(*x, 0.0, "untouched outside the brush");
        }
    }
    assert!(w.iter().copied().fold(0.0, f32::max) > 0.7);
    // Smoothing spreads the weight to neighbours that had none.
    let painted = w.iter().filter(|x| **x > 0.0).count();
    op(&mut d, twist, WeightsOp::Smooth { passes: 3 });
    let s = weights(&d, twist).unwrap();
    assert!(s.iter().filter(|x| **x > 0.0).count() > painted);
    assert!(s.iter().all(|x| (0.0..=1.0).contains(x)));
    // Hostile numbers: clamped, never NaN; passes are capped.
    op(&mut d, twist, WeightsOp::Paint { center: [f32::NAN, 0.0, 0.0], radius: 1.0, strength: 1.0 });
    op(&mut d, twist, WeightsOp::Fill { value: f32::INFINITY });
    assert!(weights(&d, twist).unwrap().iter().all(|x| x.is_finite()));
    op(&mut d, twist, WeightsOp::Smooth { passes: u32::MAX });
    let _ = MAX_PASSES;
}

#[test]
fn weights_for_another_point_count_say_so_and_a_non_deformer_is_refused() {
    let (mut d, rod, twist, _, _) = setup();
    op(&mut d, twist, WeightsOp::Fill { value: 0.0 });
    // Subdividing the rod changes its point count: the map no longer fits.
    d.execute(Command::AddStep { id: rod, op: modelcraft_scene::StepOp::Subdivide { levels: 1 } }).unwrap();
    let e = d.eval.evaluate(&d.scene, rod);
    assert!(e.errors.iter().any(|e| e.message.contains("paint them again")), "{:?}", e.errors);
    // Clearing fixes it.
    d.execute(Command::DeformerWeights { id: twist, op: WeightsOp::Clear }).unwrap();
    assert!(d.eval.evaluate(&d.scene, rod).errors.is_empty());
    assert!(d.execute(Command::DeformerWeights { id: rod, op: WeightsOp::Invert }).is_err());
    // The JSON reads, and the map is left out of the attribute list.
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"deformer_weights","id":{},"op":"fill","value":0.25}}"#, twist.0)).unwrap();
    d.execute(c).unwrap();
    assert!(d.scene.get(twist).map(modelcraft_scene::attr::list).unwrap().iter().all(|(p, _)| !p.starts_with("weights")));
}
