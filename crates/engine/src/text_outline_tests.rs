//! Text outlines through the engine's commands: a spline object whose curves are the letters of a
//! text, rebuilt when the text or a number changes, with the tiny test font.

use super::*;
use crate::spline::SplineCommand as S;
use modelcraft_scene::splines::{SplineSource, TextOutline};
use modelcraft_scene::{ObjectId, ObjectKind};

fn tiny(text: &str) -> TextOutline {
    TextOutline { text: text.into(), font: "Tiny".into(), ..TextOutline::default() }
}

fn set(d: &mut Document, id: ObjectId, outline: TextOutline) -> Result<Outcome, EngineError> {
    d.execute(Command::Spline(S::SetText { id, outline }))
}

fn width(d: &mut Document, id: ObjectId) -> f32 {
    let e = d.eval.spline(&d.scene, id).unwrap();
    let (lo, hi) = e.lines.iter().flat_map(|l| l.points.iter().map(|p| p.x)).fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
    hi - lo
}

#[test]
fn a_text_outline_is_the_closed_curves_of_its_letters_and_follows_its_settings() {
    modelcraft_text::testing::register_tiny().unwrap();
    let mut d = Document::new();
    let id = d.execute(Command::Spline(S::Add { kind: "text".into(), parent: None, name: None })).unwrap().created[0];
    assert!(matches!(&d.scene.get(id).unwrap().kind, ObjectKind::Spline { source: SplineSource::Text { .. }, .. }));
    // A is one contour, O an outer one and a hole: three closed curves.
    set(&mut d, id, tiny("AO")).unwrap();
    let e = d.eval.spline(&d.scene, id).unwrap();
    assert!(e.error.is_none(), "{:?}", e.error);
    assert_eq!(e.lines.len(), 3);
    assert!(e.lines.iter().all(|l| l.closed && l.points.len() >= 3));
    // Twice the size, twice as wide; one undo step takes it back.
    let w = width(&mut d, id);
    set(&mut d, id, TextOutline { size: 2.0, ..tiny("AO") }).unwrap();
    assert!((width(&mut d, id) - 2.0 * w).abs() < 1e-3, "{} vs {w}", width(&mut d, id));
    d.execute(Command::Undo).unwrap();
    assert!((width(&mut d, id) - w).abs() < 1e-4);
    // A font that is not there is the spline's error, not a crash; nothing is drawn.
    set(&mut d, id, TextOutline { font: "Nowhere".into(), ..tiny("A") }).unwrap();
    let e = d.eval.spline(&d.scene, id).unwrap();
    assert!(e.error.as_deref().is_some_and(|m| m.contains("Nowhere")), "{:?}", e.error);
    assert!(e.lines.is_empty());
    // Hostile numbers are clamped and the text cut to the limit.
    set(&mut d, id, TextOutline { size: f32::NAN, letter_spacing: f32::INFINITY, line_spacing: -5.0, ..tiny(&"A".repeat(100_000)) }).unwrap();
    let ObjectKind::Spline { source: SplineSource::Text { outline }, .. } = &d.scene.get(id).unwrap().kind else { panic!() };
    assert!(outline.size.is_finite() && outline.letter_spacing.is_finite() && outline.line_spacing >= 0.0);
    assert!(outline.text.chars().count() <= modelcraft_scene::generator::MAX_TEXT);
    // Made editable, the letters become points with the same curves.
    set(&mut d, id, tiny("AO")).unwrap();
    d.execute(Command::Spline(S::MakeEditable { id })).unwrap();
    assert!(matches!(&d.scene.get(id).unwrap().kind, ObjectKind::Spline { source: SplineSource::Curve { .. }, .. }));
    assert_eq!(d.eval.spline(&d.scene, id).unwrap().lines.len(), 3);
    // Only a text outline takes text.
    let circle = d.execute(Command::Spline(S::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    assert!(set(&mut d, circle, tiny("A")).is_err());
    // The command and the object round-trip through JSON.
    let json = serde_json::to_string(&Command::Spline(S::SetText { id, outline: tiny("O") })).unwrap();
    assert!(json.contains("\"op\":\"set_text\""), "{json}");
    let back: Command = serde_json::from_str(&json).unwrap();
    assert_eq!(back, Command::Spline(S::SetText { id, outline: tiny("O") }));
}
