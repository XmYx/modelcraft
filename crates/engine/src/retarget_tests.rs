//! Retargeting: a turn of the source joint becomes the same world turn of its target on top of the
//! target's own rest pose; the root's movement is scaled by height; names pair with namespaces
//! and case ignored, or through a map; bounds and errors.

use glam::{Quat, Vec3};
use modelcraft_scene::ObjectId;

use crate::retarget::match_key;
use crate::rig::RigCommand as R;
use crate::{AnimCommand, Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3], name: &str) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: Some(name.into()) })).unwrap().created[0]
}

/// A three-joint leg up from `base`, `len` long per bone, with names prefixed by `prefix`.
fn leg(d: &mut Document, prefix: &str, base: Vec3, len: f32) -> [ObjectId; 3] {
    let hip = joint(d, None, base.to_array(), &format!("{prefix}Hip"));
    let knee = joint(d, Some(hip), (base + Vec3::Y * len).to_array(), &format!("{prefix}Knee"));
    let ankle = joint(d, Some(knee), (base + Vec3::Y * len * 2.0).to_array(), &format!("{prefix}Ankle"));
    [hip, knee, ankle]
}

fn key(d: &mut Document, id: ObjectId, path: &str, frame: f64, value: f64) {
    d.execute(Command::Anim(AnimCommand::SetKey { id, path: path.into(), frame: Some(frame), value: Some(value) })).unwrap();
}

fn world_rot(d: &Document, id: ObjectId) -> Quat {
    let (_, r, _) = d.scene.world_matrix(id).to_scale_rotation_translation();
    r
}

fn at(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn retarget(from: ObjectId, to: ObjectId) -> R {
    with(from, to, vec![], 10.0, 1.0)
}

fn with(from: ObjectId, to: ObjectId, map: Vec<[String; 2]>, end: f64, step: f64) -> R {
    R::Retarget { from, to, map, start: Some(0.0), end: Some(end), step, rest_frame: Some(0.0), translate: true }
}

/// Source animated over 0..10: the hip rises 1 and the knee bends 60° about Z.
fn animated_source(d: &mut Document) -> [ObjectId; 3] {
    let s = leg(d, "", Vec3::new(0.0, 1.0, 0.0), 1.0);
    key(d, s[0], "translate.y", 0.0, 1.0);
    key(d, s[0], "translate.y", 10.0, 2.0);
    key(d, s[1], "rotate.z", 0.0, 0.0);
    key(d, s[1], "rotate.z", 10.0, 60.0);
    s
}

#[test]
fn turns_carry_over_and_the_root_moves_by_the_height_ratio() {
    let mut d = Document::new();
    let s = animated_source(&mut d);
    // The target stands twice as tall, three units to the side, its names in a namespace.
    let t = leg(&mut d, "rig:", Vec3::new(3.0, 2.0, 0.0), 2.0);
    let n = d.undo.len();
    let out = d.execute(Command::Rig(retarget(s[0], t[0]))).unwrap();
    assert_eq!(d.undo.len(), n + 1);
    assert!(out.warnings.iter().any(|w| w.contains("3 joints paired, 11 frames keyed")), "{:?}", out.warnings);
    for frame in [0.0, 4.0, 10.0] {
        d.execute(Command::Anim(AnimCommand::SetTime { frame })).unwrap();
        assert!(world_rot(&d, t[1]).angle_between(world_rot(&d, s[1])) < 1e-3, "frame {frame}: the knees turn alike");
    }
    // The source hip rose one unit from a height of one; the target, twice as tall, rises two.
    assert!(at(&d, t[0]).distance(Vec3::new(3.0, 4.0, 0.0)) < 1e-3, "{:?}", at(&d, t[0]));
}

#[test]
fn a_target_with_another_rest_orientation_keeps_it_under_the_turn() {
    let mut d = Document::new();
    let s = animated_source(&mut d);
    let t = leg(&mut d, "T_", Vec3::new(0.0, 1.0, 5.0), 1.0);
    // The target's knee rests turned 30° about X (in its own space).
    d.execute(Command::Anim(AnimCommand::SetAttr { id: t[1], path: "rotate.x".into(), value: 30.0 })).unwrap();
    let rest = world_rot(&d, t[1]);
    d.execute(Command::Rig(with(s[0], t[0], vec![["Hip".into(), "T_Hip".into()], ["Knee".into(), "T_Knee".into()]], 10.0, 1.0))).unwrap();
    d.execute(Command::Anim(AnimCommand::SetTime { frame: 10.0 })).unwrap();
    let want = Quat::from_rotation_z(60f32.to_radians()) * rest;
    assert!(world_rot(&d, t[1]).angle_between(want) < 1e-3);
    assert!(d.scene.anim.curve(t[2], "rotate.z").is_none(), "the ankle is not in the map");
}

#[test]
fn names_pair_without_case_namespaces_or_punctuation() {
    assert_eq!(match_key("mixamo:Left_Arm"), "leftarm");
    assert_eq!(match_key("LEFT-ARM"), "leftarm");
    assert_eq!(match_key("a:b:Spine2"), "spine2");
}

#[test]
fn what_cannot_be_retargeted_says_why() {
    let mut d = Document::new();
    let s = animated_source(&mut d);
    let other = leg(&mut d, "", Vec3::ZERO, 1.0);
    let lonely = joint(&mut d, None, [9.0, 0.0, 0.0], "Tail");
    assert!(d.execute(Command::Rig(retarget(s[0], lonely))).is_err(), "no names match");
    assert!(d.execute(Command::Rig(retarget(s[0], s[1]))).is_err(), "inside the source");
    assert!(d.execute(Command::Rig(retarget(s[0], ObjectId(999)))).is_err());
    assert!(d.execute(Command::Rig(with(s[0], other[0], vec![], 10.0, 0.0))).is_err());
    assert!(d.execute(Command::Rig(with(s[0], other[0], vec![], 1e9, 1.0))).is_err(), "too many frames");
    let c: Command = serde_json::from_str(r#"{"cmd":"rig","op":"retarget","from":1,"to":5}"#).unwrap();
    assert_eq!(
        c,
        Command::Rig(R::Retarget { from: ObjectId(1), to: ObjectId(5), map: vec![], start: None, end: None, step: 1.0, rest_frame: None, translate: true })
    );
}
