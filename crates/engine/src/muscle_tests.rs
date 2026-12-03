//! Muscles through the `rig` command: the skin bulges as the elbow bends, not at rest; settings,
//! undo and bad input.

use glam::{Quat, Vec3};
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::rig::{BindMethod, RigCommand as R};
use crate::{Command, Document};

fn joint(d: &mut Document, parent: Option<ObjectId>, at: [f32; 3], name: &str) -> ObjectId {
    d.execute(Command::Rig(R::AddJoint { parent, position: Some(at), name: Some(name.into()) })).unwrap().created[0]
}

fn gap(a: &[Vec3], b: &[Vec3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0, f32::max)
}

#[test]
fn the_skin_bulges_over_a_muscle_as_the_elbow_bends() {
    let mut d = Document::new();
    let mesh = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: Some("Arm".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Cylinder { radius: 0.3, height: 4.0, sides: 16, rings: 24, caps: true } }).unwrap();
    let a = joint(&mut d, None, [0.0, -2.0, 0.0], "Shoulder");
    let b = joint(&mut d, Some(a), [0.0, 0.0, 0.0], "Elbow");
    joint(&mut d, Some(b), [0.0, 2.0, 0.0], "Wrist");
    let wrist = d.scene.objects().iter().find(|o| o.name == "Wrist").map(|o| o.id).unwrap();
    d.execute(Command::Rig(R::BindSkin { mesh, joints: vec![a, b, wrist], method: BindMethod::Distance, influences: 2, dual_quaternion: false })).unwrap();
    // A biceps from the shoulder to just past the elbow.
    let insertion = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Insertion".into()), parent: Some(b) }).unwrap().created[0];
    d.scene.edit(insertion).unwrap().transform.translation = Vec3::new(0.2, 0.6, 0.0);
    let json = format!(r#"{{"cmd":"rig","op":"add_muscle","mesh":{},"origin":{},"insertion":{},"radius":0.3}}"#, mesh.0, a.0, insertion.0);
    let id = d.execute(serde_json::from_str(&json).unwrap()).unwrap().created[0];
    let points = |d: &mut Document, with: bool| {
        let mut s = d.scene.clone();
        s.edit(id).unwrap().visible = with;
        d.eval.evaluate(&s, mesh).mesh.positions().to_vec()
    };
    // At rest the muscle changes nothing.
    assert!(gap(&points(&mut d, true), &points(&mut d, false)) < 1e-5);
    // Bent, the skin near the muscle moves out.
    d.scene.edit(b).unwrap().transform.rotation = Quat::from_rotation_z(-1.8);
    let (with, without) = (points(&mut d, true), points(&mut d, false));
    assert!(gap(&with, &without) > 0.02, "{}", gap(&with, &without));
    // Bulge 0 shows nothing; rest_now makes the bent pose the rest.
    d.execute(Command::Rig(R::SetMuscle { id, radius: None, bulge: Some(0.0), slide: Some(0.0), rest_now: false })).unwrap();
    assert!(gap(&points(&mut d, true), &without) < 1e-5);
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Rig(R::SetMuscle { id, radius: None, bulge: None, slide: Some(0.0), rest_now: true })).unwrap();
    assert!(gap(&points(&mut d, true), &without) < 1e-5);
    let ObjectKind::PointDeformer { deformer } = &d.scene.get(id).unwrap().kind else { panic!() };
    assert_eq!(deformer.type_name(), "Muscle");
    // Bad input is refused and changes nothing.
    let n = d.scene.len();
    for bad in [
        R::AddMuscle { mesh: a, origin: a, insertion: b, radius: None, bulge: 1.0, slide: 0.5, name: None },
        R::AddMuscle { mesh, origin: a, insertion: a, radius: None, bulge: 1.0, slide: 0.5, name: None },
        R::AddMuscle { mesh, origin: a, insertion: ObjectId(999), radius: None, bulge: 1.0, slide: 0.5, name: None },
        R::AddMuscle { mesh, origin: a, insertion: b, radius: Some(f32::NAN), bulge: 1.0, slide: 0.5, name: None },
        R::SetMuscle { id: a, radius: None, bulge: None, slide: None, rest_now: false },
        R::SetMuscle { id, radius: None, bulge: Some(f32::INFINITY), slide: None, rest_now: false },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.len(), n);
}
