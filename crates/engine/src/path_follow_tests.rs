//! Following a spline: position by length, direction, animation over a range, looping, weights,
//! undo, baking, JSON, removal, bounds and hostile files.

use glam::Vec3;
use modelcraft_scene::constraint::{ConstraintKind, MAX_PATH_POSITION, MAX_SOLVE_WORK, PATH_STEPS, position_path, weight_path};
use modelcraft_scene::{ObjectId, Scene};
use modelcraft_spline::{Segment, Spline};

use crate::rig::RigCommand as R;
use crate::spline::SplineCommand;
use crate::{AnimCommand, Command, Document};

fn spline(d: &mut Document, points: &[Vec3], closed: bool) -> ObjectId {
    let id = d.execute(Command::Spline(SplineCommand::Add { kind: "empty".into(), parent: None, name: Some("Track".into()) })).unwrap().created[0];
    d.execute(Command::Spline(SplineCommand::SetCurve { id, spline: Spline::single(Segment::polyline(points, closed)) })).unwrap();
    id
}

fn cube(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0]
}

fn follow(target: ObjectId, spline: ObjectId) -> R {
    R::FollowSpline {
        target,
        spline,
        position: 0.0,
        follow: true,
        aim: "z".into(),
        up: "y".into(),
        loops: false,
        animate: false,
        start: None,
        end: None,
        name: None,
    }
}

fn at(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.distance(b) < 1e-3
}

fn path_id(d: &Document, target: ObjectId) -> u32 {
    crate::path_follow::path_of(d, target).unwrap()
}

fn set_position(d: &mut Document, target: ObjectId, value: f64) {
    let path = position_path(path_id(d, target));
    d.execute(Command::Anim(AnimCommand::SetAttr { id: target, path, value })).unwrap();
}

/// An L: ten units along X, then ten along Y.
fn l_track(d: &mut Document) -> ObjectId {
    spline(d, &[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)], false)
}

#[test]
fn the_position_is_measured_by_length_and_the_object_faces_along_the_curve() {
    let mut d = Document::new();
    let s = l_track(&mut d);
    let c = cube(&mut d);
    let n = d.undo.len();
    d.execute(Command::Rig(follow(c, s))).unwrap();
    assert_eq!(d.undo.len(), n + 1, "one undo step");
    assert!(close(at(&d, c), Vec3::ZERO));
    set_position(&mut d, c, 0.25);
    assert!(close(at(&d, c), Vec3::new(5.0, 0.0, 0.0)), "{:?}", at(&d, c));
    let forward = d.scene.world_matrix(c).transform_vector3(Vec3::Z).normalize();
    assert!(close(forward, Vec3::X), "+Z points along the curve: {forward:?}");
    set_position(&mut d, c, 0.75);
    assert!(close(at(&d, c), Vec3::new(10.0, 5.0, 0.0)), "{:?}", at(&d, c));
    let forward = d.scene.world_matrix(c).transform_vector3(Vec3::Z).normalize();
    assert!(close(forward, Vec3::Y), "{forward:?}");
    // Past the end without looping: it stays at the end.
    set_position(&mut d, c, 1.6);
    assert!(close(at(&d, c), Vec3::new(10.0, 10.0, 0.0)));
    d.execute(Command::Undo).unwrap();
    assert!(close(at(&d, c), Vec3::new(10.0, 5.0, 0.0)));
}

#[test]
fn looping_wraps_and_following_can_be_switched_off() {
    let mut d = Document::new();
    let s = spline(&mut d, &[Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 4.0), Vec3::new(0.0, 0.0, 4.0)], true);
    let c = cube(&mut d);
    d.execute(Command::Rig(follow(c, s))).unwrap();
    let id = path_id(&d, c);
    d.execute(Command::Rig(R::SetPath { id, follow: Some(false), loops: Some(true), aim: None, up: None, spline: None })).unwrap();
    set_position(&mut d, c, 1.125);
    assert!(close(at(&d, c), Vec3::new(2.0, 0.0, 0.0)), "an eighth round a closed 16-unit square: {:?}", at(&d, c));
    set_position(&mut d, c, -0.25);
    assert!(close(at(&d, c), Vec3::new(0.0, 0.0, 4.0)), "{:?}", at(&d, c));
    assert_eq!(d.scene.get(c).unwrap().transform.rotation, glam::Quat::IDENTITY, "not turned when not following");
    assert!(d.execute(Command::Rig(R::SetPath { id, follow: None, loops: None, aim: Some("y".into()), up: Some("y".into()), spline: None })).is_err());
}

#[test]
fn animating_along_the_spline_keys_the_position_over_the_range_in_straight_lines() {
    let mut d = Document::new();
    let s = l_track(&mut d);
    let c = cube(&mut d);
    d.execute(Command::Anim(AnimCommand::SetTimeRange { start: Some(0.0), end: Some(40.0), fps: None })).unwrap();
    let mut cmd = follow(c, s);
    if let R::FollowSpline { animate, name, .. } = &mut cmd {
        *animate = true;
        *name = Some("Drive".into());
    }
    d.execute(Command::Rig(cmd)).unwrap();
    let path = position_path(path_id(&d, c));
    assert_eq!(d.scene.anim.curve(c, &path).unwrap().keys.len(), 2);
    for (frame, want) in [(0.0, Vec3::ZERO), (10.0, Vec3::new(5.0, 0.0, 0.0)), (30.0, Vec3::new(10.0, 5.0, 0.0)), (40.0, Vec3::new(10.0, 10.0, 0.0))] {
        d.execute(Command::Anim(AnimCommand::SetTime { frame })).unwrap();
        assert!(close(at(&d, c), want), "frame {frame}: {:?}", at(&d, c));
    }
    assert_eq!(d.scene.constraints.list()[0].name, "Drive");
    // Baking turns it into transform keys and switches the constraint off.
    d.execute(Command::Rig(R::BakeConstraints { objects: vec![c], start: None, end: None, step: 1.0, keep: false })).unwrap();
    assert!(!d.scene.constraints.list()[0].enabled);
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 30.0 })).unwrap();
    assert!(close(at(&d, c), Vec3::new(10.0, 5.0, 0.0)), "{:?}", at(&d, c));
    let mut empty = follow(c, s);
    if let R::FollowSpline { animate, start, end, .. } = &mut empty {
        (*animate, *start, *end) = (true, Some(5.0), Some(5.0));
    }
    assert!(d.execute(Command::Rig(empty)).is_err(), "an empty range");
}

#[test]
fn the_weight_blends_and_moving_the_spline_moves_the_follower() {
    let mut d = Document::new();
    let s = l_track(&mut d);
    let c = cube(&mut d);
    d.execute(Command::Anim(AnimCommand::SetAttr { id: c, path: "translate.y".into(), value: -4.0 })).unwrap();
    d.execute(Command::Rig(follow(c, s))).unwrap();
    set_position(&mut d, c, 0.25);
    let id = path_id(&d, c);
    d.execute(Command::Anim(AnimCommand::SetAttr { id: c, path: weight_path(id), value: 0.5 })).unwrap();
    assert!(close(at(&d, c), Vec3::new(2.5, -2.0, 0.0)), "halfway between its own place and the curve: {:?}", at(&d, c));
    d.execute(Command::Anim(AnimCommand::SetAttr { id: c, path: weight_path(id), value: 1.0 })).unwrap();
    d.execute(Command::Anim(AnimCommand::SetAttr { id: s, path: "translate.z".into(), value: 3.0 })).unwrap();
    assert!(close(at(&d, c), Vec3::new(5.0, 0.0, 3.0)), "{:?}", at(&d, c));
    // The position is an attribute with a value, so keys and fields reach it.
    assert_eq!(d.scene.attr(c, &position_path(id)), Some(0.25));
}

#[test]
fn removing_the_spline_removes_the_constraint_and_errors_are_reported() {
    let mut d = Document::new();
    let s = l_track(&mut d);
    let c = cube(&mut d);
    let other = cube(&mut d);
    assert!(d.execute(Command::Rig(follow(c, other))).is_err(), "only splines can be followed");
    assert!(d.execute(Command::Rig(follow(s, s))).is_err());
    assert!(d.execute(Command::Rig(follow(c, ObjectId(999)))).is_err());
    let mut bad = follow(c, s);
    if let R::FollowSpline { aim, .. } = &mut bad {
        *aim = "y".into();
    }
    assert!(d.execute(Command::Rig(bad)).is_err(), "aim and up must differ");
    let mut nan = follow(c, s);
    if let R::FollowSpline { position, .. } = &mut nan {
        *position = f32::NAN;
    }
    assert!(d.execute(Command::Rig(nan)).is_err());
    d.execute(Command::Rig(follow(c, s))).unwrap();
    assert!(d.execute(Command::Rig(R::SetPath { id: 999, follow: None, loops: None, aim: None, up: None, spline: None })).is_err());
    d.execute(Command::Delete { ids: vec![s] }).unwrap();
    assert!(d.scene.constraints.list().is_empty(), "the constraint goes with its spline");
}

#[test]
fn a_spline_too_long_to_measure_each_frame_is_skipped_and_reported() {
    let mut d = Document::new();
    let pieces = MAX_SOLVE_WORK / PATH_STEPS + 10;
    let points: Vec<Vec3> = (0..=pieces).map(|i| Vec3::new(i as f32, 0.0, 0.0)).collect();
    let s = spline(&mut d, &points, false);
    let c = cube(&mut d);
    let out = d.execute(Command::Rig(follow(c, s))).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("skipped")), "{:?}", out.warnings);
    assert!(d.scene.constraints.last_work() <= MAX_SOLVE_WORK);
}

#[test]
fn commands_are_json_and_hostile_files_are_repaired() {
    let c: Command = serde_json::from_str(r#"{"cmd":"rig","op":"follow_spline","target":3,"spline":2}"#).unwrap();
    assert_eq!(c, Command::Rig(follow(ObjectId(3), ObjectId(2))));
    let mut d = Document::new();
    let s = l_track(&mut d);
    let c = cube(&mut d);
    d.execute(Command::Rig(follow(c, s))).unwrap();
    let mut json = serde_json::to_value(&d.scene).unwrap();
    let item = &mut json["constraints"]["list"][0];
    item["aim"] = serde_json::json!(7);
    item["up_vector"] = serde_json::json!([0.0, 0.0, 0.0]);
    item["position"] = serde_json::json!(1e30);
    let scene: Scene = serde_json::from_value(json).unwrap();
    let scene = scene.repaired().unwrap();
    match &scene.constraints.list()[0].kind {
        ConstraintKind::Path { aim, up, up_vector, position, .. } => {
            assert_ne!(aim, up);
            assert!(*aim <= 2 && *up <= 2);
            assert_eq!(*up_vector, Vec3::Y);
            assert!(position.is_finite() && position.abs() <= MAX_PATH_POSITION);
        }
        k => panic!("{k:?}"),
    }
}
