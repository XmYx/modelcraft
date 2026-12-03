//! kittest test of the Fracture generator: added from the palette, its fields named, the piece
//! count set through the field's value, one undo step.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::generator::Generator;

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
fn a_fracture_breaks_its_cube_into_pieces_set_by_number() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Fracture");
    let id = h.state().selection[0];
    let pieces = |h: &mut Harness<'static, ModelApp>| {
        let s = h.state_mut();
        let m = s.doc.eval.evaluate(&s.doc.scene, id).mesh;
        (0..m.face_count() as u32).map(|f| m.patch(f)).collect::<std::collections::BTreeSet<u32>>().len()
    };
    assert!(matches!(&h.state().doc.scene.get(id).unwrap().kind, ObjectKind::Generator { generator: Generator::Fracture { pieces: 12, .. } }));
    assert_eq!(pieces(&mut h), 12, "twelve pieces, each its own patch");
    h.get_by_role_and_label(Role::SpinButton, "Gap");
    h.get_by_role_and_label(Role::SpinButton, "Seed");
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Pieces").set_value_accesskit(5.0);
    h.run();
    h.run();
    assert_eq!(pieces(&mut h), 5);
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(pieces(&mut h), 12);
}

#[test]
fn a_fracture_is_split_into_piece_objects_from_the_palette_and_its_properties() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Fracture");
    let id = h.state().selection[0];
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Seed at the points of the second object inside");
    let made = {
        let s = h.state_mut();
        let m = s.doc.eval.evaluate(&s.doc.scene, id).mesh;
        (0..m.face_count() as u32).map(|f| m.patch(f)).collect::<std::collections::BTreeSet<u32>>().len()
    };
    h.get_by_role_and_label(Role::Button, "Split into Piece Objects").click();
    h.run();
    h.run();
    let group = h.state().doc.scene.objects().iter().find(|o| o.name.ends_with("pieces")).map(|o| o.id).expect("a group of pieces");
    assert_eq!(h.state().doc.scene.children(group).len(), made);
    assert!(!h.state().doc.scene.get(id).unwrap().visible);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(h.state().doc.scene.get(group).is_none());
    // The palette does the same with the fracture selected.
    h.state_mut().select_only(id);
    palette(&mut h, "Split into Piece Objects");
    assert!(h.state().doc.scene.objects().iter().any(|o| o.name.ends_with("pieces")));
}
