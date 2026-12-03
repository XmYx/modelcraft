//! Rig templates: the biped and quadruped skeletons, their IK limbs, controls and character set,
//! one undo step, bad input.

use glam::Vec3;
use modelcraft_scene::constraint::ConstraintKind;
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::rig::RigCommand as R;
use crate::{Command, Document};

fn by_name(d: &Document, name: &str) -> ObjectId {
    d.scene.objects().iter().find(|o| o.name == name).map(|o| o.id).unwrap_or_else(|| panic!("no {name}"))
}

fn pos(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

fn joints(d: &Document) -> usize {
    d.scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Joint { .. })).count()
}

#[test]
fn a_biped_template_is_a_mirrored_skeleton_with_ik_controls_and_a_set() {
    let mut d = Document::new();
    let json = r#"{"cmd":"rig","op":"add_rig_template","kind":"biped","height":2.0}"#;
    let out = d.execute(serde_json::from_str(json).unwrap()).unwrap();
    assert_eq!(joints(&d), 26);
    assert_eq!(out.warnings, vec!["26 joints, 4 IK limbs, 5 controls".to_string()]);
    // Standing on the ground, two units tall, left and right mirrored.
    assert!((pos(&d, by_name(&d, "HeadEnd")).y - 2.0).abs() < 1e-4);
    assert!(pos(&d, by_name(&d, "ToeEnd_L")).y.abs() < 0.05);
    for n in ["Hand", "Foot", "LowerArm", "Leg"] {
        let (l, r) = (pos(&d, by_name(&d, &format!("{n}_L"))), pos(&d, by_name(&d, &format!("{n}_R"))));
        assert!((l - Vec3::new(-r.x, r.y, r.z)).length() < 1e-4, "{n}: {l:?} {r:?}");
        assert!(l.x > 0.0, "{n}_L is on the left (+X)");
    }
    // Four IK limbs, each with a pole; moving a foot's goal moves the foot.
    let iks: Vec<_> = d.scene.constraints.list().iter().filter(|c| matches!(c.kind, ConstraintKind::Ik { pole: Some(_), .. })).cloned().collect();
    assert_eq!(iks.len(), 4);
    let foot = by_name(&d, "Foot_L");
    let ik = iks.iter().find(|c| c.target == foot).unwrap();
    let ConstraintKind::Ik { goal, .. } = ik.kind else { panic!() };
    let lifted = pos(&d, foot) + Vec3::new(0.0, 0.3, 0.2);
    d.scene.edit(goal).unwrap().transform.translation = lifted;
    d.scene.solve_constraints();
    assert!((pos(&d, foot) - lifted).length() < 1e-3, "{:?} {lifted:?}", pos(&d, foot));
    // Turning the chest control turns the chest; the set holds every handle.
    let ctl = by_name(&d, "Chest control");
    let head = pos(&d, by_name(&d, "Head"));
    d.scene.edit(ctl).unwrap().transform.rotation = glam::Quat::from_rotation_x(0.5);
    d.scene.solve_constraints();
    assert!((pos(&d, by_name(&d, "Head")) - head).length() > 0.05, "the chest turned the head");
    let set = &d.scene.character_sets[0];
    assert_eq!(set.name, "Biped");
    assert_eq!(set.members.len(), 4 + 4 + 5, "4 goals, 4 poles, 5 controls");
    // One command, one undo step.
    d.execute(Command::Undo).unwrap();
    assert_eq!(joints(&d), 0);
    assert!(d.scene.constraints.list().is_empty() && d.scene.character_sets.is_empty());
}

#[test]
fn a_quadruped_template_and_bad_input() {
    let mut d = Document::new();
    d.execute(Command::Rig(R::AddRigTemplate { kind: "quadruped".into(), height: 1.0, name: Some("Dog".into()) })).unwrap();
    assert_eq!(joints(&d), 29);
    let iks = d.scene.constraints.list().iter().filter(|c| matches!(c.kind, ConstraintKind::Ik { bones: 3, .. })).count();
    assert_eq!(iks, 4, "four three-bone legs");
    assert_eq!(d.scene.character_sets[0].name, "Dog");
    // A second one keeps its own names and its own set.
    d.execute(Command::Rig(R::AddRigTemplate { kind: "quadruped".into(), height: 1.0, name: Some("Dog".into()) })).unwrap();
    assert_eq!(joints(&d), 58);
    assert_eq!(d.scene.character_sets[1].name, "Dog 2");
    let before = d.scene.len();
    for bad in [
        R::AddRigTemplate { kind: "octopus".into(), height: 1.0, name: None },
        R::AddRigTemplate { kind: "biped".into(), height: f32::NAN, name: None },
        R::AddRigTemplate { kind: "biped".into(), height: 0.0, name: None },
        R::AddRigTemplate { kind: "biped".into(), height: 1e9, name: None },
    ] {
        assert!(d.execute(Command::Rig(bad.clone())).is_err(), "{bad:?}");
    }
    assert_eq!(d.scene.len(), before);
}
