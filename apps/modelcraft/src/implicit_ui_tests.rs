//! kittest tests of the Metaballs and Volume generators: from the palette, their fields named
//! in the tree, the blend combo by keyboard.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::generator::Generator;

use crate::ui_tests::{harness, palette};

#[test]
fn metaballs_and_volume_from_the_palette_show_closed_surfaces() {
    for (command, kind, fields) in
        [("Add Metaballs", "metaballs", &["Threshold", "Grid cell"][..]), ("Add Volume", "volume", &["Smooth join", "Grid cell"][..])]
    {
        let mut h = harness();
        h.run();
        palette(&mut h, command);
        let id = h.state().selection[0];
        assert!(matches!(&h.state().doc.scene.get(id).unwrap().kind, ObjectKind::Generator { generator } if generator.kind() == kind));
        let s = h.state_mut();
        let m = s.doc.eval.evaluate(&s.doc.scene, id).mesh;
        assert!(m.face_count() > 50 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e)), "{kind}");
        h.run();
        for f in fields {
            h.get_by_role_and_label(Role::SpinButton, f);
        }
    }
}

#[test]
fn the_volume_blend_changes_by_keyboard_as_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Volume");
    let id = h.state().selection[0];
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::ComboBox, "The others").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    // Arrow Down reaches the first entry, Tab the next (Subtract), Enter picks it.
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(
        matches!(&h.state().doc.scene.get(id).unwrap().kind, ObjectKind::Generator { generator: Generator::Volume { blend, .. } } if *blend != modelcraft_engine::ops::implicit::Blend::Union),
        "{:?}",
        h.state().doc.scene.get(id).unwrap().kind
    );
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}
