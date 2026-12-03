//! kittest tests of the Pieces clone layout: a fracture's pieces moved by a clone modifier, the
//! grouping picked by keyboard, one undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::clone::{Layout, PieceGroup};
use modelcraft_engine::scene::ObjectKind;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn a_fractures_pieces_are_moved_by_a_clone_modifier() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Fracture");
    let frac = h.state().selection[0];
    let before = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, frac).mesh.positions().to_vec()
    };
    palette(&mut h, "Add Pieces Clones");
    let g = h.state().selection[0];
    assert!(matches!(&h.state().doc.scene.get(g).unwrap().kind, ObjectKind::Cloner { cloner, .. } if cloner.moves_pieces()));
    assert_eq!(h.state().doc.scene.get(frac).unwrap().parent, Some(g), "the fracture is the source");
    h.run();
    h.get_by_label_contains("pieces moved");
    // A random modifier scatters the pieces: the mesh changes, its face count does not.
    palette(&mut h, "Add Random Clone Modifier");
    let after = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, g).mesh
    };
    assert_eq!(after.vertex_count(), before.len());
    assert!(after.positions().iter().zip(&before).any(|(a, b)| (*a - *b).length() > 1e-3));
    // The grouping, from the keyboard.
    h.state_mut().select_only(g);
    h.run();
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::ComboBox, "Move by").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(matches!(&h.state().doc.scene.get(g).unwrap().kind, ObjectKind::Cloner { cloner, .. } if cloner.layout == Layout::Pieces { by: PieceGroup::Word }));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
}
