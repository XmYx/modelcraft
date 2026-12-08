//! Keyboard and accessibility-tree tests of the Plant primitive's fields in the Properties panel
//! (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::ops::plant::PlantSpecies;
use modelcraft_engine::ops::primitives::Primitive;
use modelcraft_engine::scene::{ObjectKind, Source};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn primitive(h: &Harness<'static, ModelApp>) -> Primitive {
    let id = h.state().selection[0];
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Mesh { source: Source::Primitive { primitive }, .. } => *primitive,
        other => panic!("not a primitive: {other:?}"),
    }
}

#[test]
fn a_plant_is_added_from_the_palette_and_names_its_controls() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plant");
    assert!(matches!(primitive(&h), Primitive::Plant { species: PlantSpecies::Broadleaf, .. }), "{}", h.state().status);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Species");
    for name in ["Age (years)", "Seed", "Detail", "Autumn colour"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    let id = h.state().selection[0];
    let faces = {
        let s = h.state_mut();
        let shown = s.doc.eval.evaluate(&s.doc.scene, id);
        assert!(shown.errors.is_empty(), "{:?}", shown.errors);
        shown.mesh.face_count()
    };
    assert!(faces > 100, "the plant has wood and leaves: {faces} faces");
}

#[test]
fn a_plants_seed_and_age_edit_through_accessibility_and_undo() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plant");
    let id = h.state().selection[0];
    let before = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, id).mesh
    };
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Seed").set_value_accesskit(7.0);
    h.run();
    h.run();
    assert!(matches!(primitive(&h), Primitive::Plant { seed: 7, .. }));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    let after = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, id).mesh
    };
    assert_ne!(before.positions(), after.positions(), "another seed, another plant");
    h.get_by_role_and_label(Role::SpinButton, "Age (years)").set_value_accesskit(6.0);
    h.run();
    h.run();
    assert!(matches!(primitive(&h), Primitive::Plant { age, seed: 7, .. } if age == 6.0));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(primitive(&h), Primitive::Plant { seed: 1, .. }), "undo takes both edits back");
}
