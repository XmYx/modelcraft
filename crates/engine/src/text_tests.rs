//! Tests of the Text generator through the engine's commands, with the tiny test font.

use super::*;
use modelcraft_scene::ObjectKind;
use modelcraft_scene::generator::{Generator, TextAlign};

fn text(doc: &mut Document) -> modelcraft_scene::ObjectId {
    modelcraft_text::testing::register_tiny().unwrap();
    doc.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "text".into(), inputs: vec![] })).unwrap().created[0]
}

fn set(doc: &mut Document, id: modelcraft_scene::ObjectId, t: &str) -> Result<Outcome, EngineError> {
    let generator = Generator::Text {
        text: t.into(),
        font: "Tiny".into(),
        size: 1.0,
        depth: 0.5,
        letter_spacing: 0.0,
        line_spacing: 1.0,
        align: TextAlign::Left,
        bevel: Default::default(),
    };
    doc.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator }))
}

#[test]
fn text_makes_closed_letters_with_a_patch_each_and_undoes() {
    let mut d = Document::new();
    let id = text(&mut d);
    assert!(d.scene.children(id).is_empty(), "text makes nothing to put inside it");
    set(&mut d, id, "AO").unwrap();
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    let m = e.mesh;
    m.validate().unwrap();
    assert!((0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e)), "closed");
    let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
    assert_eq!(patches.len(), 2);
    // The project file keeps it.
    let json = serde_json::to_string(&d.scene.get(id).unwrap().kind).unwrap();
    assert!(json.contains("\"gen\":\"text\"") && json.contains("\"AO\""), "{json}");
    d.execute(Command::Undo).unwrap();
    assert!(matches!(&d.scene.get(id).unwrap().kind, ObjectKind::Generator { generator: Generator::Text { text, .. } } if text == "Text"));
}

#[test]
fn missing_letters_warn_bad_fonts_error_and_inputs_are_refused() {
    let mut d = Document::new();
    let id = text(&mut d);
    set(&mut d, id, "AXO").unwrap();
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.warnings.iter().any(|w| w.message.contains("'X'") || w.message.contains("X")), "{:?}", e.warnings);
    assert!(e.mesh.face_count() > 0);
    let generator = Generator::Text {
        text: "A".into(),
        font: "Nowhere".into(),
        size: 1.0,
        depth: 0.5,
        letter_spacing: 0.0,
        line_spacing: 1.0,
        align: TextAlign::Left,
        bevel: Default::default(),
    };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator })).unwrap();
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.iter().any(|w| w.message.contains("Nowhere")), "{:?}", e.errors);
    // A text generator takes no inputs.
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    assert!(d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "text".into(), inputs: vec![cube] })).is_err());
}

#[test]
fn hostile_settings_are_clamped() {
    let mut d = Document::new();
    let id = text(&mut d);
    let generator = Generator::Text {
        text: "A".repeat(10_000),
        font: "Tiny".into(),
        size: f32::NAN,
        depth: f32::INFINITY,
        letter_spacing: f32::NEG_INFINITY,
        line_spacing: -3.0,
        align: TextAlign::Right,
        bevel: modelcraft_ops::cap_bevel::CapBevel { width: f32::NAN, segments: u32::MAX, ..Default::default() },
    };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator })).unwrap();
    let Some(ObjectKind::Generator { generator: Generator::Text { text, size, depth, line_spacing, bevel, .. } }) = d.scene.get(id).map(|o| o.kind.clone())
    else {
        panic!()
    };
    assert_eq!((bevel.width, bevel.segments), (0.0, modelcraft_ops::cap_bevel::MAX_SEGMENTS));
    assert_eq!(text.chars().count(), modelcraft_scene::generator::MAX_TEXT);
    assert!(size.is_finite() && depth.is_finite() && line_spacing >= 0.0);
    let e = d.eval.evaluate(&d.scene, id);
    e.mesh.validate().unwrap();
}
