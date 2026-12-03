//! Controls and character sets through the `rig` command: a joint follows its control, a set
//! keys every attribute it names, JSON, undo, bad input.

use glam::{Quat, Vec3};
use modelcraft_scene::{ObjectId, ObjectKind, Scene, SplineSource};

use crate::rig::RigCommand as R;
use crate::{Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3], name: &str) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: Some(name.into()) })).unwrap().created[0]
}

fn pos(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

#[test]
fn a_joint_follows_its_control_and_stays_put_when_it_is_made() {
    let mut d = Document::new();
    let a = joint(&mut d, None, [0.0, 0.0, 0.0], "Shoulder");
    let b = joint(&mut d, Some(a), [0.0, 2.0, 0.0], "Elbow");
    let c = joint(&mut d, Some(b), [0.0, 4.0, 0.0], "Wrist");
    let tip = pos(&d, c);
    let json = format!(r#"{{"cmd":"rig","op":"add_control","joint":{}}}"#, b.0);
    let out = d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    let ctl = out.created[0];
    let o = d.scene.get(ctl).unwrap();
    assert_eq!(o.name, "Elbow control");
    assert!(matches!(&o.kind, ObjectKind::Spline { source: SplineSource::Primitive { .. }, .. }));
    assert!((pos(&d, ctl) - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-5, "at the joint");
    assert!((pos(&d, c) - tip).length() < 1e-5, "nothing moved");
    // Turning the control turns the joint (and what hangs below it).
    d.scene.edit(ctl).unwrap().transform.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    d.scene.solve_constraints();
    assert!((pos(&d, c) - Vec3::new(-2.0, 2.0, 0.0)).length() < 1e-4, "{:?}", pos(&d, c));
    // A parent-mode control on the root moves it too.
    let root_ctl =
        d.execute(Command::Rig(R::AddControl { joint: a, shape: "star".into(), size: Some(3.0), mode: "parent".into(), name: None })).unwrap().created[0];
    d.scene.edit(root_ctl).unwrap().transform.translation = Vec3::new(5.0, 0.0, 0.0);
    d.scene.solve_constraints();
    assert!((pos(&d, a) - Vec3::new(5.0, 0.0, 0.0)).length() < 1e-4);
    // Undo removes the control and its constraint together.
    let constraints = d.scene.constraints.list().len();
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(root_ctl).is_none());
    assert_eq!(d.scene.constraints.list().len(), constraints - 1);
    // Bad input changes nothing.
    let objects = d.scene.len();
    for bad in [
        R::AddControl { joint: ctl, shape: "circle".into(), size: None, mode: "rotate".into(), name: None },
        R::AddControl { joint: b, shape: "blob".into(), size: None, mode: "rotate".into(), name: None },
        R::AddControl { joint: b, shape: "circle".into(), size: Some(f32::NAN), mode: "rotate".into(), name: None },
        R::AddControl { joint: b, shape: "circle".into(), size: Some(-1.0), mode: "rotate".into(), name: None },
        R::AddControl { joint: b, shape: "circle".into(), size: None, mode: "spin".into(), name: None },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.len(), objects);
}

#[test]
fn a_character_set_keys_its_attributes_together_and_is_saved() {
    let mut d = Document::new();
    let a = joint(&mut d, None, [0.0, 0.0, 0.0], "Hip");
    let ctl = d.execute(Command::Rig(R::AddControl { joint: a, shape: "circle".into(), size: None, mode: "parent".into(), name: None })).unwrap().created[0];
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let out = d.execute(Command::Rig(R::AddCharacterSet { name: " Hero ".into(), objects: vec![ctl, cube, ctl], paths: vec![] })).unwrap();
    assert_eq!(out.warnings, vec!["18 attributes of 2 objects".to_string()]);
    assert_eq!(d.scene.character_sets[0].name, "Hero");
    // Only rotations of the cube, in a second set.
    d.execute(Command::Rig(R::AddCharacterSet { name: "Spin".into(), objects: vec![cube], paths: vec!["rotate.y".into(), "no.such".into()] })).unwrap();
    assert_eq!(d.scene.character_sets[1].attribute_count(), 1);
    // Keying the set keys all of it at the frame, one undo step.
    d.scene.edit(cube).unwrap().transform.translation = Vec3::new(1.0, 2.0, 3.0);
    let steps = d.undo.len();
    let json = r#"{"cmd":"rig","op":"key_character_set","index":0,"frame":12}"#;
    d.execute(serde_json::from_str(json).unwrap()).unwrap();
    assert_eq!(d.undo.len(), steps + 1);
    for id in [ctl, cube] {
        for p in modelcraft_scene::anim::TRANSFORM_PATHS {
            assert!(d.scene.anim.curve(id, p).is_some_and(|c| c.keys.iter().any(|k| (k.t - 12.0).abs() < 1e-9)), "{p} of {}", id.0);
        }
    }
    assert_eq!(d.scene.anim.curve(cube, "translate.y").map(|c| c.keys[0].v), Some(2.0));
    // Saved and read back; an object that goes leaves its sets.
    let text = serde_json::to_string(&d.scene).unwrap();
    let back: Scene = serde_json::from_str(&text).unwrap();
    assert_eq!(back.character_sets, d.scene.character_sets);
    d.execute(Command::Delete { ids: vec![cube] }).unwrap();
    assert_eq!(d.scene.character_sets[0].members.len(), 1);
    // Bad input changes nothing.
    let before = d.scene.character_sets.clone();
    for bad in [
        R::AddCharacterSet { name: "  ".into(), objects: vec![ctl], paths: vec![] },
        R::AddCharacterSet { name: "Hero".into(), objects: vec![ctl], paths: vec![] },
        R::AddCharacterSet { name: "X".into(), objects: vec![ObjectId(999)], paths: vec![] },
        R::AddCharacterSet { name: "Y".into(), objects: vec![ctl], paths: vec!["nothing.here".into()] },
        R::KeyCharacterSet { index: 9, frame: None },
        R::KeyCharacterSet { index: 0, frame: Some(f64::NAN) },
        R::RemoveCharacterSet { index: 9 },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.character_sets, before);
    d.execute(Command::Rig(R::RemoveCharacterSet { index: 0 })).unwrap();
    assert_eq!(d.scene.character_sets.len(), 1);
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.character_sets, before);
}
