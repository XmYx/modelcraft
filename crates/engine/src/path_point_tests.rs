//! Moving a motion-path point (`anim set_path_point`): through animated parents and pivots, one
//! undo step, bad input refused.

use glam::Vec3;
use modelcraft_scene::ObjectId;

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

fn cube(d: &mut Document, parent: Option<ObjectId>) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent }).unwrap().created[0]
}

fn key(d: &mut Document, id: ObjectId, path: &str, frame: f64, v: f64) {
    d.execute(Command::Anim(A::SetKey { id, path: path.into(), frame: Some(frame), value: Some(v) })).unwrap();
}

#[test]
fn a_path_point_lands_where_asked_under_a_moving_turning_parent() {
    let mut d = Document::new();
    let parent = cube(&mut d, None);
    let child = cube(&mut d, Some(parent));
    key(&mut d, parent, "translate.x", 0.0, 0.0);
    key(&mut d, parent, "translate.x", 20.0, 10.0);
    key(&mut d, parent, "rotate.z", 0.0, 0.0);
    key(&mut d, parent, "rotate.z", 20.0, 90.0);
    d.scene.edit(child).unwrap().pivot = Vec3::new(0.3, 0.0, 0.0);
    key(&mut d, child, "translate.y", 0.0, 1.0);
    key(&mut d, child, "translate.y", 20.0, 2.0);
    let undo = d.undo.len();
    let start0 = d.scene.world_matrix_at(child, 0.0).transform_point3(Vec3::ZERO);
    let want = Vec3::new(4.0, -2.0, 1.5);
    let json = r#"{"cmd":"anim","op":"set_path_point","id":ID,"frame":10,"position":[4.0,-2.0,1.5]}"#.replace("ID", &child.0.to_string());
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    let got = d.scene.world_matrix_at(child, 10.0).transform_point3(Vec3::ZERO);
    assert!((got - want).length() < 1e-3, "{got:?}");
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    // Its other keyed frames stay where they were, although z had no curve of its own.
    assert!((d.scene.world_matrix_at(child, 0.0).transform_point3(Vec3::ZERO) - start0).length() < 1e-4);
    // The other keys are untouched.
    assert!((d.scene.world_matrix_at(parent, 20.0).transform_point3(Vec3::ZERO) - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-4);
    d.execute(Command::Undo).unwrap();
    assert!((d.scene.world_matrix_at(child, 10.0).transform_point3(Vec3::ZERO) - want).length() > 0.5);
    // Bad input changes nothing.
    for bad in [
        A::SetPathPoint { id: child, frame: f64::NAN, position: [0.0; 3] },
        A::SetPathPoint { id: child, frame: 1.0, position: [f32::INFINITY, 0.0, 0.0] },
        A::SetPathPoint { id: ObjectId(999), frame: 1.0, position: [0.0; 3] },
    ] {
        assert!(d.execute(Command::Anim(bad.clone())).is_err(), "{bad:?}");
    }
}
