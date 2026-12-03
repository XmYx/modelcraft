//! Facial rigging tools: the face rig's eyes follow their target and the jaw its control;
//! shape sliders drive blend-shape weights by height; undo and bad input.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_scene::point_deform::PointDeformer;
use modelcraft_scene::{ObjectId, ObjectKind, Source};

use crate::rig::RigCommand as R;
use crate::{Command, Document};

fn by_name(d: &Document, name: &str) -> ObjectId {
    d.scene.objects().iter().find(|o| o.name == name).map(|o| o.id).unwrap_or_else(|| panic!("no {name}"))
}

fn pos(d: &Document, id: ObjectId) -> Vec3 {
    d.scene.world_matrix(id).transform_point3(Vec3::ZERO)
}

#[test]
fn eyes_aim_at_their_target_and_the_jaw_turns_with_its_control() {
    let mut d = Document::new();
    let neck = d.execute(Command::Rig(R::AddJoint { parent: None, position: Some([0.0, 1.5, 0.0]), name: Some("Neck".into()) })).unwrap().created[0];
    let head = d.execute(Command::Rig(R::AddJoint { parent: Some(neck), position: Some([0.0, 1.7, 0.0]), name: Some("Head".into()) })).unwrap().created[0];
    d.execute(Command::Rig(R::AddJoint { parent: Some(head), position: Some([0.0, 1.95, 0.0]), name: Some("HeadEnd".into()) })).unwrap();
    let json = format!(r#"{{"cmd":"rig","op":"add_face_rig","head":{}}}"#, head.0);
    d.execute(serde_json::from_str(&json).unwrap()).unwrap();
    let (eye, end, target) = (by_name(&d, "Eye_L"), by_name(&d, "EyeEnd_L"), by_name(&d, "Eyes target"));
    // Looking ahead now; moving the target to the side turns the eye towards it.
    let look = |d: &Document| (pos(d, end) - pos(d, eye)).normalize();
    assert!(look(&d).z > 0.99, "{:?}", look(&d));
    d.scene.edit(target).unwrap().transform.translation += Vec3::new(2.0, 0.0, 0.0);
    d.scene.solve_constraints();
    let want = (pos(&d, by_name(&d, "Eye_L target")) - pos(&d, eye)).normalize();
    assert!(look(&d).dot(want) > 0.999, "{:?} {want:?}", look(&d));
    // The jaw control opens the mouth.
    let tip = pos(&d, by_name(&d, "JawEnd"));
    let ctl = by_name(&d, "Jaw control");
    d.scene.edit(ctl).unwrap().transform.rotation = glam::Quat::from_rotation_x(0.4);
    d.scene.solve_constraints();
    assert!((pos(&d, by_name(&d, "JawEnd")) - tip).length() > 0.02);
    assert_eq!(d.scene.character_sets[0].name, "Face");
    assert_eq!(d.scene.character_sets[0].members.len(), 4, "the eyes target, both eye targets and the jaw control");
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.objects().iter().all(|o| o.name != "Jaw"));
    // Not under a joint, or a size that is not a number: refused.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(d.execute(Command::Rig(R::AddFaceRig { head: cube, size: None })).is_err());
    assert!(d.execute(Command::Rig(R::AddFaceRig { head, size: Some(f32::NAN) })).is_err());
}

#[test]
fn a_slider_knob_drives_its_blend_shape_weight_by_height() {
    let mut d = Document::new();
    let face = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Face".into()), parent: None }).unwrap().created[0];
    // The shape: the same cube with one corner raised.
    let mut m = d.eval.evaluate(&d.scene, face).mesh.as_ref().clone();
    let mut pts = m.positions().to_vec();
    pts[0] += Vec3::Y;
    m.set_positions(&pts).unwrap();
    let smile = d.scene.add("Smile", ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(m) }, steps: Vec::new() }, None).unwrap();
    d.execute(Command::Rig(R::AddShape { mesh: face, from: smile, name: Some("Smile".into()), target: None, at: 1.0 })).unwrap();
    let out = d.execute(Command::Rig(R::AddShapeSliders { mesh: face, size: Some(1.0) })).unwrap();
    assert_eq!(out.warnings.last().map(String::as_str), Some("1 sliders"));
    let knob = by_name(&d, "Smile knob");
    let weight = |d: &Document| {
        d.scene
            .children(face)
            .into_iter()
            .find_map(|c| match &d.scene.get(c)?.kind {
                ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets } } => Some(targets[0].weight),
                _ => None,
            })
            .unwrap_or(f32::NAN)
    };
    assert!(weight(&d).abs() < 1e-6, "the knob starts at the bottom: weight 0");
    for (h, w) in [(0.5f32, 1.0f32), (0.0, 0.5), (2.0, 1.0), (-3.0, 0.0)] {
        d.scene.edit(knob).unwrap().transform.translation.y = h;
        d.scene.solve_constraints();
        let got = weight(&d);
        assert!((got - w).abs() < 0.15, "height {h}: weight {got}, wanted about {w}");
    }
    assert_eq!(d.scene.character_sets.last().map(|s| s.name.as_str()), Some("Face shapes"));
    // A mesh without shapes has nothing to slide.
    assert!(d.execute(Command::Rig(R::AddShapeSliders { mesh: smile, size: None })).is_err());
}
