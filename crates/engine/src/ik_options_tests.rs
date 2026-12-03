//! Spline IK, stretching and joint limits through the `rig` command: JSON, undo, bad input.

use glam::Vec3;
use modelcraft_scene::ObjectId;
use modelcraft_scene::constraint::ConstraintKind;
use modelcraft_spline::{Segment, Spline};

use crate::ik_options::LimitSpec;
use crate::rig::RigCommand as R;
use crate::spline::SplineCommand;
use crate::{Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3]) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: None })).unwrap().created[0]
}

/// Joints at (0,0,0), (0,1,0) … up Y.
fn chain(d: &mut Document, n: usize) -> Vec<ObjectId> {
    let mut ids: Vec<ObjectId> = Vec::new();
    for i in 0..n {
        let p = ids.last().copied();
        ids.push(joint(d, p, [0.0, i as f32, 0.0]));
    }
    ids
}

fn at(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn line(d: &mut Document, from: Vec3, to: Vec3) -> ObjectId {
    let id = d.execute(Command::Spline(SplineCommand::Add { kind: "empty".into(), parent: None, name: Some("Line".into()) })).unwrap().created[0];
    d.execute(Command::Spline(SplineCommand::SetCurve { id, spline: Spline::single(Segment::polyline(&[from, (from + to) * 0.5, to], false)) })).unwrap();
    id
}

#[test]
fn spline_ik_by_json_lays_the_chain_and_undoes() {
    let mut d = Document::new();
    let j = chain(&mut d, 4);
    let l = line(&mut d, Vec3::new(2.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 0.0));
    let json = format!(r#"{{"cmd":"rig","op":"add_spline_ik","end":{},"spline":{},"bones":3}}"#, j[3].0, l.0);
    let c: Command = serde_json::from_str(&json).unwrap();
    d.execute(c).unwrap();
    assert!((at(&d, j[3]) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-2, "{:?}", at(&d, j[3]));
    let id = d.scene.constraints.list()[0].id;
    let c: Command = serde_json::from_str(&format!(r#"{{"cmd":"rig","op":"set_ik","id":{id},"stretch":true,"twist":45}}"#)).unwrap();
    d.execute(c).unwrap();
    assert!((at(&d, j[3]) - Vec3::new(8.0, 0.0, 0.0)).length() < 1e-2, "stretched to the end: {:?}", at(&d, j[3]));
    assert!(matches!(d.scene.constraints.get(id).unwrap().kind, ConstraintKind::SplineIk { stretch: true, twist, .. } if (twist - 45.0).abs() < 1e-6));
    d.execute(Command::Undo).unwrap();
    assert!((at(&d, j[3]) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-2);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.constraints.is_empty());
    assert!((at(&d, j[3]) - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-4, "the chain is back up Y");
}

#[test]
fn ik_stretch_and_limits_are_set_by_command() {
    let mut d = Document::new();
    let j = chain(&mut d, 3);
    let goal = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    d.scene.edit(goal).unwrap().transform.translation = Vec3::new(4.0, 0.0, 0.0);
    d.execute(Command::Rig(R::AddIk { end: j[2], goal: Some(goal), pole: None, bones: 2, solver: Default::default(), name: None })).unwrap();
    let id = d.scene.constraints.list()[0].id;
    assert!((at(&d, j[2]) - Vec3::new(4.0, 0.0, 0.0)).length() > 1.0, "out of reach without stretching");
    d.execute(Command::Rig(R::SetIk { id, stretch: Some(true), start: None, twist: None, limit: None, clear_limit: None })).unwrap();
    assert!((at(&d, j[2]) - Vec3::new(4.0, 0.0, 0.0)).length() < 1e-2, "{:?}", at(&d, j[2]));
    // A limit on the root holds its turn about Z; clearing it lets it turn again.
    let limit = LimitSpec { joint: j[0], min: [-180.0, -180.0, -30.0], max: [180.0, 180.0, 30.0] };
    d.execute(Command::Rig(R::SetIk { id, stretch: None, start: None, twist: None, limit: Some(limit), clear_limit: None })).unwrap();
    let z = d.scene.get(j[0]).unwrap().transform.rotation.to_euler(glam::EulerRot::XYZ).2.to_degrees();
    assert!(z.abs() <= 30.0 + 1e-3, "{z}");
    d.execute(Command::Rig(R::SetIk { id, stretch: None, start: None, twist: None, limit: None, clear_limit: Some(j[0]) })).unwrap();
    let z = d.scene.get(j[0]).unwrap().transform.rotation.to_euler(glam::EulerRot::XYZ).2.to_degrees();
    assert!(z.abs() > 80.0, "{z}");
    // Bad input is an error that changes nothing.
    let before = d.scene.constraints.get(id).cloned();
    for bad in [
        R::SetIk { id: 999, stretch: Some(true), start: None, twist: None, limit: None, clear_limit: None },
        R::SetIk { id, stretch: None, start: Some(0.5), twist: None, limit: None, clear_limit: None },
        R::SetIk { id, stretch: None, start: None, twist: None, limit: Some(LimitSpec { joint: j[2], min: [0.0; 3], max: [0.0; 3] }), clear_limit: None },
        R::SetIk { id, stretch: None, start: None, twist: None, limit: Some(LimitSpec { joint: j[0], min: [f32::NAN; 3], max: [0.0; 3] }), clear_limit: None },
        R::AddSplineIk { end: j[2], spline: goal, bones: 2, start: 0.0, stretch: false, twist: 0.0, name: None },
        R::AddSplineIk { end: goal, spline: goal, bones: 2, start: 0.0, stretch: false, twist: 0.0, name: None },
        R::AddSplineIk { end: j[0], spline: goal, bones: 2, start: f32::NAN, stretch: false, twist: 0.0, name: None },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.constraints.get(id).cloned(), before);
}
