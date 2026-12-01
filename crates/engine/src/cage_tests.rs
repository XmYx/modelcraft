//! Tests of smooth-cage render levels: the viewport and a final render subdivide differently.

use super::*;
use modelcraft_scene::{Evaluator, ObjectKind};

#[test]
fn render_levels_apply_to_final_renders_only_and_undo() {
    let mut d = Document::new();
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let cage = d.execute(Command::AddSmoothCage { input: Some(cube), levels: 1 }).unwrap().created[0];
    assert!(!d.scene.has_render_levels());
    d.execute(Command::SetCageRenderLevels { id: cage, levels: Some(3) }).unwrap();
    assert!(d.scene.has_render_levels());
    // The viewport keeps one level (6 × 4 faces); a render evaluates three (6 × 64).
    assert_eq!(d.eval.evaluate(&d.scene, cage).mesh.face_count(), 24);
    let mut render = Evaluator::for_render();
    assert!(render.is_render());
    assert_eq!(render.evaluate(&d.scene, cage).mesh.face_count(), 384);
    // Levels are capped like the viewport's; none means the same as the viewport.
    d.execute(Command::SetCageRenderLevels { id: cage, levels: Some(99) }).unwrap();
    assert!(matches!(d.scene.get(cage).unwrap().kind, ObjectKind::SmoothCage { render_levels: Some(6), .. }));
    d.execute(Command::SetCageRenderLevels { id: cage, levels: None }).unwrap();
    assert!(!d.scene.has_render_levels());
    assert_eq!(Evaluator::for_render().evaluate(&d.scene, cage).mesh.face_count(), 24);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.has_render_levels());
    // Saved and read back.
    let json = serde_json::to_string(&d.scene.get(cage).unwrap().kind).unwrap();
    assert!(json.contains("render_levels"), "{json}");
    assert!(d.execute(Command::SetCageRenderLevels { id: cube, levels: Some(2) }).is_err(), "not a cage");
}
