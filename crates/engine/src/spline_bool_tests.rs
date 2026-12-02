//! Tests of spline offset, outline and 2D booleans through the engine.

use glam::Vec3;
use modelcraft_ops::boolean::BoolOp;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_spline::SplineEdit;

use crate::spline::SplineCommand as S;
use crate::{Command, Document};

/// A 2 × 1.5 rectangle in the XY plane, moved by `x`.
fn rect(d: &mut Document, x: f32) -> ObjectId {
    let id = d.execute(Command::Spline(S::Add { kind: "rectangle".into(), parent: None, name: None })).unwrap().created[0];
    d.execute(Command::SetTransform { id, transform: Transform { translation: Vec3::X * x, ..Transform::default() } }).unwrap();
    id
}

/// The area enclosed by a spline's curves (outer loops count positive, holes negative).
fn area(d: &mut Document, id: ObjectId) -> f32 {
    let e = d.eval.spline(&d.scene, id).unwrap();
    e.lines
        .iter()
        .map(|l| {
            let n = l.points.len();
            (0..n).map(|i| l.points[i].x * l.points[(i + 1) % n].y - l.points[(i + 1) % n].x * l.points[i].y).sum::<f32>() * 0.5
        })
        .sum::<f32>()
}

#[test]
fn union_difference_and_intersection_of_two_overlapping_rectangles() {
    let mut d = Document::new();
    let a = rect(&mut d, 0.0);
    let b = rect(&mut d, 1.0);
    // Overlap: 1 × 1.5.
    for (mode, expect) in [(BoolOp::Union, 3.0 + 3.0 - 1.5), (BoolOp::Subtract, 3.0 - 1.5), (BoolOp::Intersect, 1.5)] {
        let out = d.execute(Command::Spline(S::Boolean { ids: vec![a, b], mode })).unwrap().created[0];
        assert!(matches!(d.scene.get(out).unwrap().kind, ObjectKind::Spline { .. }));
        let got = area(&mut d, out).abs();
        assert!((got - expect).abs() < 1e-3, "{mode:?}: {got} vs {expect}");
        let e = d.eval.spline(&d.scene, out).unwrap();
        assert_eq!(e.lines.len(), 1, "{mode:?} is one outline");
        assert!(e.lines[0].points.iter().all(|p| p.z.abs() < 1e-4), "in the XY plane");
    }
    // One undo takes the last result away; the inputs stay.
    let n = d.scene.len();
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.len(), n - 1);
    assert!(d.scene.get(a).is_some() && d.scene.get(b).is_some());
}

#[test]
fn the_order_of_the_inputs_does_not_change_a_union() {
    let mut d = Document::new();
    let a = rect(&mut d, 0.0);
    let b = rect(&mut d, 1.0);
    for ids in [vec![a, b], vec![b, a]] {
        let out = d.execute(Command::Spline(S::Boolean { ids: ids.clone(), mode: BoolOp::Union })).unwrap().created[0];
        let got = area(&mut d, out).abs();
        assert!((got - 4.5).abs() < 1e-3, "{ids:?}: {got}");
        assert_eq!(d.eval.spline(&d.scene, out).unwrap().lines.len(), 1, "{ids:?} is one outline");
    }
}

#[test]
fn a_rectangle_inside_another_cuts_a_hole_and_far_apart_ones_have_no_intersection() {
    let mut d = Document::new();
    let big = rect(&mut d, 0.0);
    let small = rect(&mut d, 0.0);
    d.execute(Command::SetTransform { id: small, transform: Transform { scale: Vec3::splat(0.5), ..Transform::default() } }).unwrap();
    let ring = d.execute(Command::Spline(S::Boolean { ids: vec![big, small], mode: BoolOp::Subtract })).unwrap().created[0];
    let e = d.eval.spline(&d.scene, ring).unwrap();
    assert_eq!(e.lines.len(), 2, "an outline and a hole");
    let far = rect(&mut d, 10.0);
    assert!(d.execute(Command::Spline(S::Boolean { ids: vec![big, far], mode: BoolOp::Intersect })).is_err());
    assert!(d.execute(Command::Spline(S::Boolean { ids: vec![big], mode: BoolOp::Union })).is_err(), "one spline");
    // A spline turned out of the plane is refused.
    let tilted = rect(&mut d, 0.5);
    d.execute(Command::SetTransform { id: tilted, transform: Transform { rotation: glam::Quat::from_rotation_x(0.5), ..Transform::default() } }).unwrap();
    assert!(d.execute(Command::Spline(S::Boolean { ids: vec![big, tilted], mode: BoolOp::Union })).is_err());
}

#[test]
fn offset_and_outline_are_one_undo_step_each() {
    let mut d = Document::new();
    let a = rect(&mut d, 0.0);
    let before = area(&mut d, a).abs();
    d.execute(Command::Spline(S::Edit { id: a, edit: SplineEdit::Offset { distance: -0.25 } })).unwrap();
    assert!(area(&mut d, a).abs() > before + 1.0, "grown: {}", area(&mut d, a));
    d.execute(Command::Undo).unwrap();
    assert!((area(&mut d, a).abs() - before).abs() < 1e-4);
    d.execute(Command::Spline(S::Edit { id: a, edit: SplineEdit::Outline { distance: 0.1 } })).unwrap();
    assert_eq!(d.eval.spline(&d.scene, a).unwrap().lines.len(), 2, "a ring");
}
