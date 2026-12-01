//! kittest tests of the Text spline: added from the palette, its fields named in the tree, the
//! text typed and committed as one undo step when the box loses focus.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::splines::SplineSource;

use crate::ui_tests::{harness, palette};

#[test]
fn a_text_spline_from_the_palette_names_its_fields_and_typing_is_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Text Spline");
    let id = h.state().selection[0];
    let text = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Spline { source: SplineSource::Text { outline }, .. } => outline.text.clone(),
        k => panic!("not a text spline: {k:?}"),
    };
    assert_eq!(text(&h), "Text");
    let lines = {
        let s = h.state_mut();
        s.doc.eval.spline(&s.doc.scene, id).unwrap().lines.len()
    };
    assert!(lines >= 4, "four letters' curves: {lines}");
    h.run();
    for (role, name) in [
        (Role::MultilineTextInput, "Text"),
        (Role::ComboBox, "Font"),
        (Role::ComboBox, "Align"),
        (Role::SpinButton, "Size"),
        (Role::SpinButton, "Letter spacing"),
        (Role::SpinButton, "Line spacing"),
    ] {
        h.get_by_role_and_label(role, name);
    }
    // Typing previews without recording; leaving the box records one step.
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::MultilineTextInput, "Text").focus();
    h.run();
    h.event(egui::Event::Text("ure".into()));
    h.run();
    assert!(text(&h).ends_with("ure"), "{}", text(&h));
    assert_eq!(h.state().doc.undo.len(), undo, "nothing is recorded while typing");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(text(&h).ends_with("ure"));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.state().prop_snapshot.is_none());
}
