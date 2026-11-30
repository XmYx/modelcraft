//! Hair as geometry through commands: instanced fur, hair turned into cards and tubes, and
//! fibres grown out of a mesh's sculpt mask.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_hair::{FurSpec, GeometrySpec, StrandSet, StrandShape};
use modelcraft_scene::{ObjectId, ObjectKind, StepOp, Transform};

use crate::hair::HairCommand as H;
use crate::{Command, Document, MaskOp};

fn sphere(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Head".into()), parent: None }).unwrap().created[0]
}

fn grown(d: &mut Document) -> (ObjectId, ObjectId) {
    let head = sphere(d);
    let hair = d.execute(Command::Hair(H::Add { mesh: head, grow: None, interp: None, name: None })).unwrap().created[0];
    (head, hair)
}

fn guide_count(d: &Document, hair: ObjectId) -> usize {
    match &d.scene.get(hair).unwrap().kind {
        ObjectKind::Hair { hair } => hair.guides.len(),
        other => panic!("not hair: {other:?}"),
    }
}

#[test]
fn fur_copies_are_instances_of_a_card_or_of_the_mesh_inside_and_one_undo_step() {
    let mut d = Document::new();
    let (_, hair) = grown(&mut d);
    assert!(d.eval.evaluate(&d.scene, hair).instances.is_none(), "plain hair has no copies");
    assert!(!d.scene.is_instancer(hair));
    let undo = d.undo.len();
    let spec = FurSpec { max_instances: 300, ..FurSpec::default() };
    d.execute(Command::Hair(H::SetFur { id: hair, fur: Some(spec) })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    assert!(d.scene.is_instancer(hair));
    let inst = d.eval.evaluate(&d.scene, hair).instances.expect("fur draws copies");
    assert_eq!(inst.clones.instances.len(), 300, "capped by max_instances, one per guide");
    assert_eq!(inst.source.face_count(), 1, "a feather card without a mesh inside");
    // Each copy sits on the head's surface (a unit sphere).
    for c in inst.clones.instances.iter().take(20) {
        let root = c.matrix.transform_point3(Vec3::ZERO);
        assert!((root.length() - 1.0).abs() < 0.05, "a copy sits at {root}, off the surface");
    }
    // A mesh inside the hair object is copied instead, and is not drawn on its own.
    let leaf = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Leaf".into()), parent: Some(hair) }).unwrap().created[0];
    let inst = d.eval.evaluate(&d.scene, hair).instances.unwrap();
    assert_eq!(inst.source_object, Some(leaf));
    assert_eq!(inst.source.face_count(), 6);
    assert!(d.scene.is_cage_input(leaf));
    // Strands instead of guides.
    d.execute(Command::Hair(H::SetFur { id: hair, fur: Some(FurSpec { source: StrandSet::Strands, max_instances: 5000, ..spec }) })).unwrap();
    assert_eq!(d.eval.evaluate(&d.scene, hair).instances.unwrap().clones.instances.len(), 5000);
    // Off again, and undo brings it back.
    d.execute(Command::Hair(H::SetFur { id: hair, fur: None })).unwrap();
    assert!(d.eval.evaluate(&d.scene, hair).instances.is_none());
    d.execute(Command::Undo).unwrap();
    assert!(d.eval.evaluate(&d.scene, hair).instances.is_some());
    // Hostile settings are refused.
    let bad = FurSpec { size: f32::NAN, ..spec };
    assert!(d.execute(Command::Hair(H::SetFur { id: hair, fur: Some(bad) })).is_err());
}

#[test]
fn fur_copies_follow_a_groom_change_and_export() {
    let mut d = Document::new();
    let (_, hair) = grown(&mut d);
    d.execute(Command::Hair(H::SetFur { id: hair, fur: Some(FurSpec { max_instances: 50, scale_by_length: true, ..FurSpec::default() }) })).unwrap();
    let before = d.eval.evaluate(&d.scene, hair).instances.unwrap().clones.instances[0].matrix;
    // Cutting the hair shortens the copies.
    d.execute(Command::Hair(H::Apply {
        id: hair,
        brush: modelcraft_hair::Brush { strength: 1.0, cut_length: 0.05, ..modelcraft_hair::Brush::new(modelcraft_hair::BrushKind::Cut) },
        symmetry: modelcraft_hair::Symmetry::default(),
        center: None,
        direction: [0.0; 3],
    }))
    .unwrap();
    let after = d.eval.evaluate(&d.scene, hair).instances.unwrap().clones.instances[0].matrix;
    assert!(after.transform_vector3(Vec3::Y).length() < before.transform_vector3(Vec3::Y).length(), "a cut groom makes shorter copies");
    // The export writes one node per copy.
    let path = std::env::temp_dir().join(format!("modelcraft-fur-{}.glb", std::process::id()));
    d.export(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    let nodes = json["nodes"].as_array().unwrap();
    assert_eq!(nodes.iter().filter(|n| n["name"].as_str().is_some_and(|s| s.starts_with("Hair "))).count(), 50);
}

#[test]
fn hair_turns_into_cards_or_tubes_as_a_new_mesh_in_one_undo_step() {
    let mut d = Document::new();
    let (head, hair) = grown(&mut d);
    let moved = Transform { translation: Vec3::new(2.0, 0.0, 0.0), ..Transform::default() };
    d.execute(Command::SetTransform { id: head, transform: moved }).unwrap();
    let objects = d.scene.len();
    let undo = d.undo.len();
    let out = d.execute(Command::Hair(H::ToMesh { id: hair, curves: StrandSet::Guides, geometry: None, max: None, name: None })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let cards = out.created[0];
    assert_eq!(d.scene.len(), objects + 1);
    let o = d.scene.get(cards).unwrap();
    assert_eq!(o.name, "Hair cards");
    assert_eq!(o.parent, None);
    assert!((o.transform.translation - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-5, "the cards line up with the head");
    let mesh = d.eval.evaluate(&d.scene, cards).mesh;
    assert_eq!(mesh.face_count(), guide_count(&d, hair) * 7, "one card quad per guide segment");
    // Tubes from the first 200 hairs.
    let geometry = GeometrySpec { shape: StrandShape::Tube { sides: 4 }, root_width: 0.01, tip_width: 0.002 };
    let out = d
        .execute(Command::Hair(H::ToMesh { id: hair, curves: StrandSet::Strands, geometry: Some(geometry), max: Some(200), name: Some("Tubes".into()) }))
        .unwrap();
    let tubes = d.eval.evaluate(&d.scene, out.created[0]).mesh;
    assert_eq!(tubes.face_count(), 200 * 7 * 4);
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.len(), objects);
    // Bad sizes and objects that are not hair are errors that change nothing.
    let bad = GeometrySpec { root_width: -1.0, ..geometry };
    assert!(d.execute(Command::Hair(H::ToMesh { id: hair, curves: StrandSet::Guides, geometry: Some(bad), max: None, name: None })).is_err());
    assert!(d.execute(Command::Hair(H::ToMesh { id: head, curves: StrandSet::Guides, geometry: None, max: None, name: None })).is_err());
    assert_eq!(d.scene.len(), objects);
}

/// Mask the vertices of `mesh` above `y` (and nothing else) as its sculpt mask.
fn mask_above(d: &mut Document, mesh: ObjectId, y: f32) {
    d.execute(Command::BeginSculpt { id: mesh }).unwrap();
    d.execute(Command::SculptMask { id: mesh, op: MaskOp::Fill }).unwrap();
    d.execute(Command::EndSculpt).unwrap();
    let positions = d.eval.evaluate(&d.scene, mesh).mesh.positions().to_vec();
    let ObjectKind::Mesh { steps, .. } = &mut d.scene.edit(mesh).unwrap().kind else { panic!("not a mesh") };
    let Some(StepOp::Sculpt { layer }) = steps.iter_mut().rev().map(|s| &mut s.op).find(|op| matches!(op, StepOp::Sculpt { .. })) else {
        panic!("no sculpt step")
    };
    assert_eq!(layer.mask.len(), positions.len());
    layer.mask = Arc::new(positions.iter().map(|p| if p.y > y { 1.0 } else { 0.0 }).collect());
}

#[test]
fn fibres_grow_where_the_sculpt_mask_is_and_become_a_mesh() {
    let mut d = Document::new();
    let head = sphere(&mut d);
    mask_above(&mut d, head, 0.5);
    let undo = d.undo.len();
    let out = d.execute(Command::Hair(H::Fibres { mesh: head, grow: None, geometry: None, masked: true, name: None })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let fibres = out.created[0];
    assert_eq!(d.scene.get(fibres).unwrap().name, "Head fibres");
    let mesh = d.eval.evaluate(&d.scene, fibres).mesh;
    assert!(mesh.face_count() > 0);
    // Every fibre starts in the masked cap of the sphere.
    let lowest = mesh.positions().iter().map(|p| p.y).fold(f32::MAX, f32::min);
    assert!(lowest > 0.3, "a fibre starts at y {lowest}, outside the mask");
    // Unmasked, they grow all over.
    let out = d.execute(Command::Hair(H::Fibres { mesh: head, grow: None, geometry: None, masked: false, name: None })).unwrap();
    let all = d.eval.evaluate(&d.scene, out.created[0]).mesh;
    assert!(all.positions().iter().map(|p| p.y).fold(f32::MAX, f32::min) < -0.5);
    // A mask that is zero everywhere counts as no mask.
    mask_above(&mut d, head, 10.0);
    let out = d.execute(Command::Hair(H::Fibres { mesh: head, grow: None, geometry: None, masked: true, name: None })).unwrap();
    assert!(d.eval.evaluate(&d.scene, out.created[0]).mesh.face_count() > 0);
    // Not a mesh, and hostile sizes.
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(d.execute(Command::Hair(H::Fibres { mesh: group, grow: None, geometry: None, masked: true, name: None })).is_err());
    let bad = GeometrySpec { shape: StrandShape::Tube { sides: 99 }, ..GeometrySpec::default() };
    assert!(d.execute(Command::Hair(H::Fibres { mesh: head, grow: None, geometry: Some(bad), masked: false, name: None })).is_err());
}

#[test]
fn the_new_commands_are_json_and_listed() {
    let mut d = Document::new();
    let (_, hair) = grown(&mut d);
    for json in [
        format!(r#"{{"cmd":"hair","op":"set_fur","id":{},"fur":{{"size":0.5,"max_instances":10}}}}"#, hair.0),
        format!(
            r#"{{"cmd":"hair","op":"to_mesh","id":{},"curves":"guides","geometry":{{"shape":{{"type":"tube","sides":5}},"root_width":0.02,"tip_width":0.01}}}}"#,
            hair.0
        ),
        format!(r#"{{"cmd":"hair","op":"set_fur","id":{},"fur":null}}"#, hair.0),
    ] {
        let cmd: Command = serde_json::from_str(&json).unwrap_or_else(|e| panic!("{json}: {e}"));
        d.execute(cmd).unwrap();
    }
    let names: Vec<&str> = crate::hair::COMMANDS.iter().map(|(n, _)| *n).collect();
    for op in ["set_fur", "to_mesh", "fibres"] {
        assert!(names.contains(&op), "{op} is listed");
    }
}
