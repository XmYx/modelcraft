//! Surface materials through the document: the list commands, strokes and fills as history steps
//! (one undo step each, exact replay through the journal), deleting a slot in use, save and load,
//! GLB and OBJ export with one primitive or `usemtl` group per slot, and hostile input.

use glam::Vec3;
use modelcraft_scene::{Material, ObjectId, StepOp};

use super::*;
use crate::surface_materials::{Spread, SurfaceMaterialCommand as Smc};

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mc-surface-{name}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn slots(d: &mut Document, id: ObjectId) -> Vec<u32> {
    let m = d.eval.evaluate(&d.scene, id).mesh;
    (0..m.face_count() as u32).map(|f| m.material(f)).collect()
}

fn add(d: &mut Document, kind: &str) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: kind.into(), name: None, parent: None }).unwrap().created[0]
}

fn colour(r: f32, g: f32, b: f32) -> Material {
    Material { base_color: [r, g, b, 1.0], ..Material::default() }
}

/// A cube with Red (1), Green (2) and Blue (3) painted on faces 0, 1 and 2.
fn three(d: &mut Document) -> ObjectId {
    let id = add(d, "cube");
    for (name, m) in [("Red", colour(1.0, 0.0, 0.0)), ("Green", colour(0.0, 1.0, 0.0)), ("Blue", colour(0.0, 0.0, 1.0))] {
        d.execute(Command::SurfaceMaterial(Smc::Add { id, name: Some(name.into()), material: Some(m) })).unwrap();
    }
    for slot in 1..=3 {
        d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot, faces: vec![slot - 1], spread: Spread::Faces })).unwrap();
    }
    id
}

#[test]
fn list_commands_fills_and_undo() {
    let mut d = Document::new();
    let id = add(&mut d, "cube");
    let before = d.undo.len();
    d.execute(Command::SurfaceMaterial(Smc::Add { id, name: None, material: None })).unwrap();
    let o = d.scene.get(id).unwrap();
    assert_eq!(o.surface_materials[0].name, "Material 1");
    assert_eq!(o.surface_materials[0].material, o.material, "a copy of the object's material");
    d.execute(Command::SurfaceMaterial(Smc::Set { id, slot: 1, material: colour(0.2, 0.3, 0.4) })).unwrap();
    d.execute(Command::SurfaceMaterial(Smc::Rename { id, slot: 1, name: " Paint \n".into() })).unwrap();
    assert_eq!(d.scene.get(id).unwrap().surface_materials[0].name, "Paint");
    d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 1, faces: vec![], spread: Spread::Faces })).unwrap();
    assert!(slots(&mut d, id).iter().all(|s| *s == 1));
    assert_eq!(d.undo.len(), before + 4);
    d.execute(Command::Undo).unwrap();
    assert!(slots(&mut d, id).iter().all(|s| *s == 0));
    d.execute(Command::Redo).unwrap();
    assert!(slots(&mut d, id).iter().all(|s| *s == 1));
    // Region and patch spreads list the faces they reach in the step.
    d.execute(Command::SurfaceMaterial(Smc::Add { id, name: None, material: None })).unwrap();
    d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 2, faces: vec![0], spread: Spread::Faces })).unwrap();
    d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 0, faces: vec![1], spread: Spread::Region })).unwrap();
    assert_eq!(slots(&mut d, id), vec![2, 0, 0, 0, 0, 0], "the region of face 1 is every face of slot 1");
    let steps = d.scene.get(id).unwrap().steps().to_vec();
    assert!(matches!(&steps.last().unwrap().op, StepOp::FillMaterial { faces, slot: 0 } if faces.len() == 5));
}

#[test]
fn strokes_replay_exactly_through_the_journal_and_survive_subdivision() {
    let dir = tmp("journal");
    let p = dir.join("paint.modelcraft");
    let mut d = Document::new();
    let id = add(&mut d, "sphere");
    d.execute(Command::SurfaceMaterial(Smc::Add { id, name: Some("Gold".into()), material: Some(colour(1.0, 0.8, 0.1)) })).unwrap();
    d.save_as(&p).unwrap();
    let stroke = StepOp::MaterialStroke { points: vec![Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.95, 0.3, 0.0)], radius: 0.3, slot: 1 };
    d.execute(Command::AddStep { id, op: stroke }).unwrap();
    d.execute(Command::AddStep { id, op: StepOp::Subdivide { levels: 1 } }).unwrap();
    d.sync_journal();
    let want = d.eval.evaluate(&d.scene, id).mesh;
    let painted = want.face_materials().iter().filter(|s| **s == 1).count();
    assert!(painted > 0 && painted < want.face_count() / 4, "{painted} of {}", want.face_count());
    // Subdivision keeps the region: every face of slot 1 lies on the painted side.
    for f in 0..want.face_count() as u32 {
        if want.material(f) == 1 {
            assert!(want.face_center(f).x > 0.5);
        }
    }
    drop(d);
    let mut r = Document::open(&p).unwrap();
    assert!(r.pending_recovery > 0);
    r.recover().unwrap();
    assert_eq!(*r.eval.evaluate(&r.scene, id).mesh, *want, "bit-exact replay");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn deleting_a_slot_in_use_and_saving_and_loading() {
    let dir = tmp("save");
    let p = dir.join("three.modelcraft");
    let mut d = Document::new();
    let id = three(&mut d);
    assert_eq!(slots(&mut d, id), vec![1, 2, 3, 0, 0, 0]);
    let before = d.undo.len();
    d.execute(Command::SurfaceMaterial(Smc::Delete { id, slot: 2 })).unwrap();
    assert_eq!(d.undo.len(), before + 1, "one undo step");
    assert_eq!(slots(&mut d, id), vec![1, 0, 2, 0, 0, 0]);
    let names: Vec<String> = d.scene.get(id).unwrap().surface_materials.iter().map(|s| s.name.clone()).collect();
    assert_eq!(names, ["Red", "Blue"]);
    d.execute(Command::Undo).unwrap();
    assert_eq!(slots(&mut d, id), vec![1, 2, 3, 0, 0, 0]);
    // Save and load; a collapsed copy stores its slots in its mesh blob.
    let copy = d.execute(Command::Duplicate { id }).unwrap().created[0];
    d.execute(Command::Collapse { id: copy }).unwrap();
    d.save_as(&p).unwrap();
    let mut back = Document::open(&p).unwrap();
    assert_eq!(back.scene.get(id).unwrap().surface_materials, d.scene.get(id).unwrap().surface_materials);
    assert_eq!(slots(&mut back, id), vec![1, 2, 3, 0, 0, 0]);
    assert_eq!(slots(&mut back, copy), vec![1, 2, 3, 0, 0, 0]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn glb_and_obj_write_one_material_per_slot_and_glb_reads_them_back() {
    let dir = tmp("export");
    let mut d = Document::new();
    three(&mut d);
    let glb = dir.join("three.glb");
    d.export(&glb).unwrap();
    let bytes = std::fs::read(&glb).unwrap();
    // The JSON chunk: four materials, one mesh with four primitives.
    let len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
    assert_eq!(json["materials"].as_array().unwrap().len(), 4);
    let prims = json["meshes"][0]["primitives"].as_array().unwrap();
    assert_eq!(prims.len(), 4);
    let mut used: Vec<u64> = prims.iter().map(|p| p["material"].as_u64().unwrap()).collect();
    used.sort_unstable();
    used.dedup();
    assert_eq!(used.len(), 4, "each primitive has its own material");
    // Importing it gives the slots and the materials back.
    let mut e = Document::new();
    let out = e.execute(Command::Import { path: glb.display().to_string(), up: Default::default(), scale: None }).unwrap();
    let back = out.created.iter().copied().find(|c| !e.scene.get(*c).unwrap().surface_materials.is_empty()).unwrap();
    let names: Vec<String> = e.scene.get(back).unwrap().surface_materials.iter().map(|s| s.name.clone()).collect();
    assert_eq!(names.len(), 3);
    assert!(names[0].contains("Red") && names[2].contains("Blue"), "{names:?}");
    let s = slots(&mut e, back);
    let (red, blue, plain) = (s.iter().filter(|x| **x == 1).count(), s.iter().filter(|x| **x == 3).count(), s.iter().filter(|x| **x == 0).count());
    assert!(red > 0 && red == blue && plain == 3 * red, "{s:?}");
    // OBJ: a usemtl group per slot.
    let obj = dir.join("three.obj");
    d.export(&obj).unwrap();
    let text = std::fs::read_to_string(&obj).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with("usemtl ")).count(), 4, "{text}");
    assert!(text.contains("Red") && text.contains("Green") && text.contains("Blue"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hostile_input_is_refused_and_never_crashes() {
    let mut d = Document::new();
    let id = add(&mut d, "cube");
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    let n = d.undo.len();
    // No such slot, slot 0 (the object's own), faces out of range, a group, a NaN material.
    assert!(d.execute(Command::SurfaceMaterial(Smc::Set { id, slot: 1, material: Material::default() })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Delete { id, slot: 0 })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 5, faces: vec![], spread: Spread::Faces })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 0, faces: vec![999], spread: Spread::Faces })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Fill { id, slot: 0, faces: vec![], spread: Spread::Region })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Add { id: group, name: None, material: None })).is_err());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Rename { id, slot: 1, name: "x".into() })).is_err());
    assert_eq!(d.undo.len(), n, "refused commands leave no undo step");
    let nan = Material { base_color: [f32::NAN; 4], metallic: f32::INFINITY, roughness: f32::NAN, emission_strength: f32::NAN, ..Material::default() };
    d.execute(Command::SurfaceMaterial(Smc::Add { id, name: Some(String::new() + "N"), material: Some(nan) })).unwrap();
    let m = &d.scene.get(id).unwrap().surface_materials[0].material;
    assert!(m.base_color.iter().all(|c| c.is_finite()) && m.metallic.is_finite() && m.roughness.is_finite() && m.emission_strength.is_finite());
    assert!(d.execute(Command::SurfaceMaterial(Smc::Add { id, name: Some("  ".into()), material: None })).is_err());
    // Steps with a bad slot or radius are step errors (flagged), not crashes; a slot past the list
    // renders as the object's material.
    for op in [
        StepOp::MaterialStroke { points: vec![Vec3::ZERO], radius: f32::NAN, slot: 1 },
        StepOp::MaterialStroke { points: vec![Vec3::NAN], radius: 1.0, slot: u32::MAX },
        StepOp::FillMaterial { faces: vec![u32::MAX], slot: 1 },
        StepOp::RemoveMaterialSlot { slot: 0 },
    ] {
        let out = d.execute(Command::AddStep { id, op }).unwrap();
        assert!(!out.warnings.is_empty());
    }
    d.execute(Command::AddStep { id, op: StepOp::FillMaterial { faces: vec![0], slot: 40 } }).unwrap();
    assert_eq!(slots(&mut d, id)[0], 40);
    let o = d.scene.get(id).unwrap();
    assert_eq!(o.slot_material(40), &o.material);
    // Up to 63 surface materials.
    for _ in 1..modelcraft_ops::surface::MAX_SLOT {
        d.execute(Command::SurfaceMaterial(Smc::Add { id, name: None, material: None })).unwrap();
    }
    assert!(d.execute(Command::SurfaceMaterial(Smc::Add { id, name: None, material: None })).is_err());
    // JSON with an unknown op or missing fields is refused by the parser.
    assert!(serde_json::from_str::<Command>(r#"{"cmd":"surface_material","op":"explode","id":1}"#).is_err());
    let c: Command = serde_json::from_str(r#"{"cmd":"surface_material","op":"fill","id":1,"slot":0}"#).unwrap();
    assert!(matches!(c, Command::SurfaceMaterial(Smc::Fill { spread: Spread::Faces, .. })));
}
