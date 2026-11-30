//! Keyboard and accessibility-tree tests of instanced fur, hair to polygons and fibres (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_hair::FurSpec;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

/// A sphere with hair, the hair selected.
fn with_hair() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    palette(&mut h, "Add Hair");
    h.run();
    h
}

fn fur(h: &Harness<'static, ModelApp>, id: ObjectId) -> Option<FurSpec> {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Hair { hair } => hair.fur,
        _ => panic!("not hair"),
    }
}

#[test]
fn fur_copies_turn_on_from_the_palette_are_edited_by_name_and_undone_by_keyboard() {
    let mut h = with_hair();
    let hair = crate::hair_ui::target_hair(h.state()).unwrap();
    assert!(fur(&h, hair).is_none());
    palette(&mut h, "Fur Copies");
    assert!(fur(&h, hair).is_some(), "{}", h.state().status);
    assert!(h.state().status.starts_with("Fur copies on"), "{}", h.state().status);
    // The viewport draws copies now: the hair evaluates to instances.
    let app = h.state_mut();
    let inst = app.doc.eval.evaluate(&app.doc.scene, hair).instances;
    assert!(inst.is_some_and(|i| !i.clones.instances.is_empty()));
    h.run();
    // Every setting is named and typed in Properties.
    h.get_by_role_and_label(Role::CheckBox, "Place copies at the strands");
    h.get_by_role_and_label(Role::CheckBox, "Scale copies by strand length");
    for name in ["Copy size", "Size variation", "Random roll (degrees)", "Most copies"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Copy size").set_value_accesskit(0.25);
    h.run();
    h.run();
    assert_eq!(fur(&h, hair).unwrap().size, 0.25);
    // Undo by keyboard takes the size back, then the fur away.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(fur(&h, hair).unwrap().size, FurSpec::default().size);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(fur(&h, hair).is_none());
}

#[test]
fn hair_becomes_cards_and_tubes_from_the_palette() {
    let mut h = with_hair();
    let hair = crate::hair_ui::target_hair(h.state()).unwrap();
    let before = h.state().doc.scene.len();
    palette(&mut h, "Hair to Cards");
    assert_eq!(h.state().doc.scene.len(), before + 1, "{}", h.state().status);
    assert!(h.state().status.contains("cards"), "{}", h.state().status);
    let cards = h.state().doc.scene.objects().iter().find(|o| o.name == "Hair cards").map(|o| o.id).expect("a cards mesh");
    assert!(matches!(h.state().doc.scene.get(cards).unwrap().kind, ObjectKind::Mesh { .. }));
    h.get_by_role_and_label(Role::TreeItem, "Hair cards");
    // Like every new object, the cards mesh is selected; select the hair again for tubes.
    assert_eq!(h.state().selection, vec![cards]);
    h.state_mut().select_only(hair);
    h.run();
    palette(&mut h, "Hair to Tubes");
    assert!(h.state().doc.scene.objects().iter().any(|o| o.name == "Hair tubes"), "{}", h.state().status);
    // Typed sizes: the Properties fields are named and the button makes the polygons.
    h.state_mut().select_only(hair);
    h.run();
    for name in ["Polygon root width", "Polygon tip width"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Polygon root width").set_value_accesskit(0.05);
    h.run();
    assert!(h.state().groom.geo.typed);
    let n = h.state().doc.scene.len();
    // The button can sit below the fold of the Properties panel: scroll to it, then click.
    h.get_by_role_and_label(Role::Button, "Make Polygons").scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::Button, "Make Polygons").click();
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.len(), n + 1, "{}", h.state().status);
    // Without hair, the actions say what to select.
    let mut h = harness();
    h.run();
    palette(&mut h, "Hair to Cards");
    assert_eq!(h.state().status, "Select hair first");
}

#[test]
fn fibres_grow_from_a_window_driven_by_keyboard_and_undo() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Grow Fibres");
    assert!(h.state().status.starts_with("Select the mesh"), "{}", h.state().status);
    palette(&mut h, "Add Quad sphere");
    let n = h.state().doc.scene.len();
    palette(&mut h, "Grow Fibres");
    h.run();
    assert!(h.state().groom.geo.fibres.is_some(), "the window opens");
    // The window takes focus on its first field and names every number.
    let count = h.get_by_role_and_label(Role::SpinButton, "Fibre count");
    assert!(count.is_focused(), "the first field has the focus");
    for name in ["Fibre length", "Length variation", "Droop", "Fibre sides", "Fibre root width", "Fibre tip width", "Fibre seed"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::CheckBox, "Only where the sculpt mask is");
    // Escape closes it without growing anything.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().groom.geo.fibres.is_none());
    assert_eq!(h.state().doc.scene.len(), n);
    // Open again, type a count, and Shift+Enter grows.
    palette(&mut h, "Grow Fibres");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Fibre count").set_value_accesskit(40.0);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert_eq!(h.state().doc.scene.len(), n + 1, "{}", h.state().status);
    assert!(h.state().status.starts_with("Fibres grown"), "{}", h.state().status);
    assert!(h.state().groom.geo.fibres.is_none(), "growing closes the window");
    let fibres = h.state().doc.scene.objects().iter().find(|o| o.name.ends_with("fibres")).map(|o| o.id).unwrap();
    let app = h.state_mut();
    let faces = app.doc.eval.evaluate(&app.doc.scene, fibres).mesh.face_count();
    assert_eq!(faces, 40 * 7 * 6, "40 fibres of 7 segments, 6 sides each");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.len(), n);
}

#[test]
fn the_hair_menu_lists_the_new_actions() {
    use crate::hair_ui::HairAction;
    for a in [HairAction::ToggleFur, HairAction::ToCards, HairAction::ToTubes, HairAction::GrowFibres] {
        assert!(HairAction::all().contains(&a));
        assert!(a.id().starts_with("hair."));
    }
}
