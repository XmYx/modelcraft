//! Bake to Mesh: a generator becomes a mesh object of exactly what it showed, its inputs go, and
//! one undo brings everything back.

use super::*;
use crate::spline::SplineCommand;
use modelcraft_scene::splines::SplineSource;
use modelcraft_scene::{ObjectId, ObjectKind, Source};

fn json(d: &mut Document, s: &str) -> ObjectId {
    d.execute(serde_json::from_str::<Command>(s).unwrap()).unwrap().created[0]
}

fn shown(d: &mut Document, id: ObjectId) -> std::sync::Arc<modelcraft_mesh::PolyMesh> {
    d.eval.evaluate(&d.scene, id).mesh
}

fn bake(d: &mut Document, id: ObjectId) -> Result<Outcome, EngineError> {
    d.execute(Command::BakeToMesh { id })
}

/// Bake `id`, check the result is a plain mesh of what it showed with none of `inputs` left,
/// then undo and redo.
fn bakes_cleanly(d: &mut Document, id: ObjectId, inputs: &[ObjectId]) {
    let before = shown(d, id);
    let count = d.scene.len();
    let undo = d.undo.len();
    bake(d, id).unwrap();
    let Some(ObjectKind::Mesh { source: Source::Mesh { mesh }, steps }) = d.scene.get(id).map(|o| &o.kind) else { panic!("{:?}", d.scene.get(id)) };
    assert!(steps.is_empty());
    assert_eq!(**mesh, *before, "the mesh is what the generator showed");
    assert_eq!(*shown(d, id), *before);
    for i in inputs {
        assert!(d.scene.get(*i).is_none(), "the input {i:?} is gone");
    }
    assert_eq!(d.scene.len(), count - inputs.len());
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    d.execute(Command::Undo).unwrap();
    assert!(!matches!(d.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })), "undo brings the generator back");
    assert!(inputs.iter().all(|i| d.scene.get(*i).is_some()), "and its inputs");
    assert_eq!(*shown(d, id), *before);
    d.execute(Command::Redo).unwrap();
    assert!(matches!(d.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })));
}

#[test]
fn generators_bake_into_the_mesh_they_show_and_their_inputs_go() {
    let mut d = Document::new();
    // A boolean generator made with its own two inputs.
    let boolean = json(&mut d, r#"{"cmd":"procedural","op":"add_generator","kind":"boolean"}"#);
    let inputs = d.scene.children(boolean);
    assert_eq!(inputs.len(), 2);
    bakes_cleanly(&mut d, boolean, &inputs);
    // Symmetry and a smooth cage around a cube each.
    for cmd in [r#"{"cmd":"add_symmetry","input":CUBE}"#, r#"{"cmd":"add_smooth_cage","input":CUBE}"#] {
        let cube = json(&mut d, r#"{"cmd":"add_primitive","kind":"cube"}"#);
        let g = json(&mut d, &cmd.replace("CUBE", &cube.0.to_string()));
        bakes_cleanly(&mut d, g, &[cube]);
    }
    // A spline generator: its splines are its inputs.
    let extrude = d.execute(Command::Spline(SplineCommand::AddGenerator { kind: "extrude".into(), inputs: vec![] })).unwrap().created[0];
    let splines = d.scene.spline_children(extrude);
    assert!(!splines.is_empty());
    assert!(splines.iter().all(|s| matches!(d.scene.get(*s).map(|o| &o.kind), Some(ObjectKind::Spline { source: SplineSource::Primitive { .. }, .. }))));
    bakes_cleanly(&mut d, extrude, &splines);
}

#[test]
fn only_a_working_generator_bakes() {
    let mut d = Document::new();
    let cube = json(&mut d, r#"{"cmd":"add_primitive","kind":"cube"}"#);
    assert!(bake(&mut d, cube).unwrap_err().to_string().contains("mesh already"));
    let circle = d.execute(Command::Spline(SplineCommand::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    assert!(bake(&mut d, circle).unwrap_err().to_string().contains("not a generator"));
    // A thicken generator whose input is gone shows an error, so it is not baked.
    let thicken = json(&mut d, r#"{"cmd":"procedural","op":"add_generator","kind":"thicken"}"#);
    let input = d.scene.children(thicken);
    d.execute(Command::Delete { ids: input }).unwrap();
    assert!(!d.eval.evaluate(&d.scene, thicken).errors.is_empty());
    let undo = d.undo.len();
    assert!(bake(&mut d, thicken).is_err());
    assert_eq!(d.undo.len(), undo, "a refused bake records nothing");
    assert!(bake(&mut d, ObjectId(u64::MAX)).is_err());
    // The command round-trips through JSON (journal, CLI, scripts).
    let j = serde_json::to_string(&Command::BakeToMesh { id: cube }).unwrap();
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), Command::BakeToMesh { id: cube });
    assert!(j.contains("\"cmd\":\"bake_to_mesh\""), "{j}");
}
