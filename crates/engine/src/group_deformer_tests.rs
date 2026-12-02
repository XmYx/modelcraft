//! A deformer on a group: with "whole group" on it deforms every mesh inside the group in its
//! own frame, so meshes laid along it bend as one; off, it does nothing (as before).

use std::sync::Arc;

use super::*;
use crate::spline::SplineCommand;
use glam::{Mat4, Vec3};
use modelcraft_ops::deform::{Along, Deformer, Limits};
use modelcraft_scene::{ObjectId, ObjectKind, Transform};

fn add(d: &mut Document, kind: &str) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]
}

fn world_points(d: &mut Document, id: ObjectId) -> Vec<Vec3> {
    let m: Mat4 = d.scene.world_matrix(id);
    d.eval.evaluate(&d.scene, id).mesh.positions().iter().map(|p| m.transform_point3(*p)).collect()
}

fn place(d: &mut Document, id: ObjectId, at: Vec3) {
    d.execute(Command::SetTransform { id, transform: Transform { translation: at, ..Default::default() } }).unwrap();
}

#[test]
fn a_group_deformer_bends_every_mesh_in_the_group_as_one() {
    let mut d = Document::new();
    let (a, b) = (add(&mut d, "cylinder"), add(&mut d, "cylinder"));
    let rest = world_points(&mut d, a);
    let radius = rest.iter().map(|p| (p.x * p.x + p.z * p.z).sqrt()).fold(0.0f32, f32::max);
    let (lo, hi) = rest.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.y), h.max(p.y)));
    let half = (hi - lo) * 0.5;
    // Two rods end to end along Y, inside one group: together they run from -2·half to 2·half.
    let g = d.execute(Command::AddGroup { name: Some("Rods".into()) }).unwrap().created[0];
    for (id, y) in [(a, -half), (b, half)] {
        d.execute(Command::Reparent { id, parent: Some(g) }).unwrap();
        place(&mut d, id, Vec3::new(0.0, y - (lo + hi) * 0.5, 0.0));
    }
    let before_a = world_points(&mut d, a);
    // A half circle of radius 1 in the XY plane, from (1, 0) to (-1, 0).
    let arc = d.execute(Command::Spline(SplineCommand::Add { kind: "arc".into(), parent: None, name: None })).unwrap().created[0];
    // Added to a group, a deformer reaches the whole group over its own box.
    let follow = d.execute(Command::AddDeformer { kind: "along_spline".into(), target: g }).unwrap().created[0];
    let Some(ObjectKind::Deformer { limits, .. }) = d.scene.get(follow).map(|o| &o.kind) else { panic!() };
    assert!(limits.whole_group && !limits.fit_to_parent);
    let span = Limits { size: Vec3::new(1.0, 4.0 * half, 1.0), ..*limits };
    let set = |d: &mut Document, limits: Limits| {
        d.execute(Command::SetDeformer {
            id: follow,
            deformer: Deformer::AlongSpline { axis: Along::Y, offset: 0.0, stretch: true, roll: 0.0 },
            limits: Some(limits),
            target: Some(arc),
            clear_target: false,
        })
        .unwrap();
    };
    set(&mut d, span);
    // Both rods lie on the arc; together they cover it, meeting at its top (0, 1).
    let (wa, wb) = (world_points(&mut d, a), world_points(&mut d, b));
    assert!(d.eval.evaluate(&d.scene, a).errors.is_empty(), "{:?}", d.eval.evaluate(&d.scene, a).errors);
    for p in wa.iter().chain(&wb) {
        let off = ((p.x * p.x + p.y * p.y).sqrt() - 1.0).abs().max(p.z.abs());
        assert!(off <= radius + 1e-3, "{p} is {off} off the arc");
    }
    let mean = |v: &[Vec3]| v.iter().copied().sum::<Vec3>() / v.len() as f32;
    assert!(mean(&wa).x > 0.3 && mean(&wb).x < -0.3, "one rod on each half: {} and {}", mean(&wa), mean(&wb));
    let top = |v: &[Vec3]| v.iter().copied().fold(Vec3::splat(f32::MAX), |m, p| if p.distance(Vec3::Y) < m.distance(Vec3::Y) { p } else { m });
    assert!(top(&wa).distance(Vec3::Y) < radius + 0.05 && top(&wb).distance(Vec3::Y) < radius + 0.05, "they meet at the top");
    // Moving the spline moves both rods (each mesh's cache follows the group's deformer).
    place(&mut d, arc, Vec3::new(0.0, 0.0, 5.0));
    for id in [a, b] {
        assert!(world_points(&mut d, id).iter().all(|p| (p.z - 5.0).abs() <= radius + 1e-3));
    }
    place(&mut d, arc, Vec3::ZERO);
    // Off, a deformer in a group does nothing, as in files from before this setting.
    set(&mut d, Limits { whole_group: false, ..span });
    assert_eq!(world_points(&mut d, a), before_a);
    // Painted weights belong to one mesh: a group's deformer with them says so and is skipped.
    set(&mut d, span);
    if let Ok(o) = d.scene.edit(follow)
        && let ObjectKind::Deformer { weights, .. } = &mut o.kind
    {
        *weights = Some(Arc::new(vec![1.0; 4]));
    }
    let e = d.eval.evaluate(&d.scene, a);
    assert!(e.errors.iter().any(|x| x.message.contains("painted weights")), "{:?}", e.errors);
    // A deformer still goes under a mesh or a group, nothing else.
    assert!(d.execute(Command::AddDeformer { kind: "bend".into(), target: arc }).is_err());
}
