//! Animated text per letter, word and line: the Pieces clone layout over a text generator, its
//! letters moved by clone modifiers about their own centres.

use modelcraft_clone::{Layout, PieceGroup};
use modelcraft_scene::Cloner;
use modelcraft_scene::generator::{Generator, TextAlign};

use crate::{Command, Document, ProceduralCommand};

fn tops(d: &mut Document, g: modelcraft_scene::ObjectId) -> Vec<f32> {
    let m = d.eval.evaluate(&d.scene, g).mesh;
    let groups = modelcraft_clone::piece_groups(&m, PieceGroup::Piece);
    groups.iter().map(|p| p.faces.iter().flat_map(|f| m.face_vertices(*f).map(|v| m.position(v).y)).fold(f32::MIN, f32::max)).collect()
}

#[test]
fn a_step_modifier_lifts_text_letter_by_letter_or_word_by_word() {
    let mut d = Document::new();
    modelcraft_text::testing::register_tiny().unwrap();
    let text = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "text".into(), inputs: vec![] })).unwrap().created[0];
    let generator = Generator::Text {
        text: "AO OA".into(),
        font: "Tiny".into(),
        size: 1.0,
        depth: 0.2,
        letter_spacing: 0.0,
        line_spacing: 1.0,
        align: TextAlign::Left,
        bevel: Default::default(),
    };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id: text, generator })).unwrap();
    let flat = tops(&mut d, text);
    assert_eq!(flat.len(), 4, "four letters");
    let g = d.execute(Command::AddCloner { kind: "pieces".into(), input: Some(text) }).unwrap().created[0];
    assert_eq!(d.scene.get(text).unwrap().parent, Some(g));
    let same = tops(&mut d, g);
    assert_eq!(same.len(), 4);
    for (a, b) in flat.iter().zip(&same) {
        assert!((a - b).abs() < 1e-4, "no modifier, nothing moves");
    }
    // A step modifier: the first letter stays, the last rises by the full move.
    d.execute(Command::AddCloneModifier { kind: "step".into(), cloner: g }).unwrap();
    let up = tops(&mut d, g);
    assert!((up[0] - flat[0]).abs() < 1e-4);
    assert!((up[3] - flat[3] - 0.5).abs() < 1e-3, "{up:?} vs {flat:?}");
    assert!(up[1] > up[0] && up[2] > up[1]);
    // By word: two words, so the first word's letters stay and the second's rise together.
    let words = Cloner { layout: Layout::Pieces { by: PieceGroup::Word }, seed: 1 };
    d.execute(Command::SetCloner { id: g, cloner: words, target: None }).unwrap();
    let w = tops(&mut d, g);
    assert!((w[0] - flat[0]).abs() < 1e-4 && (w[1] - flat[1]).abs() < 1e-4);
    assert!((w[2] - flat[2] - 0.5).abs() < 1e-3 && (w[3] - flat[3] - 0.5).abs() < 1e-3, "{w:?}");
    // One undo step back to letters.
    d.execute(Command::Undo).unwrap();
    assert_eq!(tops(&mut d, g), up);
}
