//! kittest tests of the Scene panel's menu row and kind filters, and of the view-transform
//! readout beside the statistics, driven by the keyboard.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn press(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn the_view_menu_filters_kinds_and_keeps_the_rest() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Point Light");
    h.get_by_role_and_label(Role::TreeItem, "Cube");
    press(&mut h, "View menu of the Scene panel", Key::Enter);
    press(&mut h, "Meshes", Key::Space);
    assert!(h.query_by_role_and_label(Role::TreeItem, "Cube").is_none(), "meshes are filtered out");
    assert!(h.query_all_by_role(Role::TreeItem).next().is_some(), "the light stays");
    h.get_by_label("Filtered");
    press(&mut h, "Show Every Kind", Key::Enter);
    h.get_by_role_and_label(Role::TreeItem, "Cube");
    assert_eq!(h.state().objects.hidden_kinds, 0);
}

#[test]
fn the_edit_objects_and_sets_menus_carry_the_panels_commands() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().doc.scene.objects()[0].id;
    h.state_mut().objects.set_name = "Hero".into();
    h.state_mut().select_only(cube);
    palette(&mut h, "Save Selection as Set");
    h.state_mut().selection.clear();
    h.run();
    press(&mut h, "Edit menu of the Scene panel", Key::Enter);
    h.get_by_label_contains("Copy Attributes");
    h.key_press(Key::Escape);
    h.run();
    press(&mut h, "Sets menu of the Scene panel", Key::Enter);
    press(&mut h, "Select set Hero from the menu", Key::Enter);
    assert_eq!(h.state().selection, vec![cube], "the set is selected from the panel's menu");
}

#[test]
fn the_statistics_come_with_a_view_readout_that_is_not_announced() {
    let mut h = harness();
    h.run();
    h.state_mut().views[0].options.stats = true;
    h.run();
    h.run();
    let readout = h
        .root()
        .query_all(egui_kittest::kittest::by())
        // A label carries its text as its value (egui sets the name of a Label role as its value).
        .find(|n| n.accesskit_node().value().is_some_and(|l| l.contains("Eye ") && l.contains("vertical angle")))
        .expect("a view readout");
    assert_eq!(readout.accesskit_node().live(), egui::accesskit::Live::Off, "orbiting must not announce");
    let lines = crate::view_header::view_lines(h.state(), 0);
    assert!(lines.iter().any(|l| l.starts_with("Turn ")), "{lines:?}");
}
