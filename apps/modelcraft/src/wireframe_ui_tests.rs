//! kittest test of the Wireframe generator: from the palette, its fields named in the tree, the
//! Bonds check box by keyboard as one undo step, and a typed side count.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::generator::Generator;

use crate::ui_tests::{harness, palette};

#[test]
fn wireframe_from_the_palette_has_named_fields_and_edits_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Wireframe");
    let id = h.state().selection[0];
    let wire = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator: Generator::Wireframe { sides, bonds, .. } } => (*sides, *bonds),
        other => panic!("not a wireframe: {other:?}"),
    };
    h.run();
    for f in ["Atom radius", "Bond radius", "Sides"] {
        h.get_by_role_and_label(Role::SpinButton, f);
    }
    h.get_by_role_and_label(Role::CheckBox, "Atoms");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "Bonds").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(wire(&h), (8, false), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.get_by_role_and_label(Role::SpinButton, "Sides").set_value_accesskit(12.0);
    h.run();
    h.run();
    assert_eq!(wire(&h), (12, false));
    let s = h.state_mut();
    assert_eq!(s.doc.eval.evaluate(&s.doc.scene, id).mesh.face_count(), 12 * 12 * 6);
}
