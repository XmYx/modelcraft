//! kittest tests of the Text generator: added from the palette, edited by keyboard in
//! Properties (the text as one undo step when the box loses focus, the size by its field), the
//! font and alignment pickers named in the tree.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn text(h: &Harness<'static, ModelApp>) -> (ObjectId, Generator) {
    let id = h.state().selection[0];
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator } => (id, generator.clone()),
        k => panic!("not a generator: {k:?}"),
    }
}

fn faces(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> usize {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh.face_count()
}

#[test]
fn text_from_the_palette_shows_solid_letters() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Text");
    let (id, g) = text(&h);
    assert!(matches!(&g, Generator::Text { text, .. } if text == "Text"), "{g:?}");
    assert!(h.state().doc.scene.children(id).is_empty(), "text needs nothing inside it");
    let n = faces(&mut h, id);
    assert!(n > 20, "four solid letters: {n} faces");
    let s = h.state_mut();
    let m = s.doc.eval.evaluate(&s.doc.scene, id).mesh;
    let patches: std::collections::BTreeSet<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
    assert_eq!(patches.len(), 4, "one patch per letter");
    h.run();
    for (role, name) in
        [(Role::MultilineTextInput, "Text"), (Role::ComboBox, "Font"), (Role::ComboBox, "Align"), (Role::SpinButton, "Size"), (Role::SpinButton, "Depth")]
    {
        h.get_by_role_and_label(role, name);
    }
}

#[test]
fn typing_previews_and_leaving_the_box_is_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Text");
    let (id, _) = text(&h);
    let before = faces(&mut h, id);
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::MultilineTextInput, "Text").focus();
    h.run();
    h.event(egui::Event::Text("Long".into()));
    h.run();
    assert!(faces(&mut h, id) > before, "the view follows the typing");
    assert_eq!(h.state().doc.undo.len(), undo, "nothing is recorded while typing");
    // Escape leaves the text box; the edit becomes one step.
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(matches!(text(&h).1, Generator::Text { text, .. } if text.ends_with("Long")), "{:?}", text(&h).1);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.state().prop_snapshot.is_none());
    // The size field by accessibility: the letters grow.
    let (lo, hi) = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, id).mesh.bounds()
    };
    h.get_by_role_and_label(Role::SpinButton, "Size").set_value_accesskit(3.0);
    h.run();
    h.run();
    let s = h.state_mut();
    let (lo2, hi2) = s.doc.eval.evaluate(&s.doc.scene, id).mesh.bounds();
    assert!((hi2.y - lo2.y) > 2.5 * (hi.y - lo.y), "three times as tall");
}

#[test]
fn the_font_picker_lists_the_registered_faces_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Text");
    h.run();
    // Space opens the combo; the default and egui's own faces are listed.
    h.get_by_role_and_label(Role::ComboBox, "Font").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("Default");
    h.get_by_label("Ubuntu-Light");
    h.key_press(Key::Escape);
    h.run();
}
