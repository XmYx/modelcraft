//! kittest tests of the Properties navigation row (back, forward, lock, attribute search) and of
//! the sliders beside numbers with a natural range, driven by the keyboard.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

fn two() -> (Harness<'static, ModelApp>, Vec<ObjectId>) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    let ids: Vec<_> = h.state().doc.scene.objects().iter().map(|o| o.id).collect();
    (h, ids)
}

fn select(h: &mut Harness<'static, ModelApp>, id: ObjectId) {
    h.state_mut().select_only(id);
    h.run();
    h.run();
}

fn search(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.get_by_role_and_label(Role::TextInput, "Search attributes").focus();
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.run();
}

#[test]
fn back_and_forward_walk_the_objects_properties_showed() {
    let (mut h, ids) = two();
    select(&mut h, ids[0]);
    select(&mut h, ids[1]);
    press(&mut h, Role::Button, "Back", Key::Enter);
    assert_eq!(h.state().selection, vec![ids[0]]);
    press(&mut h, Role::Button, "Forward", Key::Enter);
    assert_eq!(h.state().selection, vec![ids[1]]);
}

#[test]
fn a_locked_panel_edits_its_object_while_another_is_selected() {
    let (mut h, ids) = two();
    select(&mut h, ids[0]);
    press(&mut h, Role::Button, "Lock", Key::Space);
    assert_eq!(h.state().props_nav.locked, Some(ids[0]));
    select(&mut h, ids[1]);
    let steps = h.state().doc.undo.len();
    search(&mut h, "translate.x");
    h.get_by_role_and_label(Role::SpinButton, "translate.x").set_value_accesskit(2.0);
    h.run();
    h.run();
    let x = |h: &Harness<'static, ModelApp>, id| h.state().doc.scene.get(id).unwrap().transform.translation.x;
    assert_eq!(x(&h, ids[0]), 2.0, "the locked cube moved");
    assert_eq!(x(&h, ids[1]), 0.0, "the selected sphere did not");
    assert_eq!(h.state().selection, vec![ids[1]], "the selection is given back");
    assert_eq!(h.state().doc.undo.len(), steps + 1);
}

#[test]
fn a_search_lists_matching_attributes_and_says_when_nothing_matches() {
    let (mut h, ids) = two();
    select(&mut h, ids[0]);
    search(&mut h, "rough");
    h.get_by_role_and_label(Role::SpinButton, "material.roughness").set_value_accesskit(0.25);
    h.run();
    h.run();
    assert!((h.state().doc.scene.get(ids[0]).unwrap().material.roughness - 0.25).abs() < 1e-6);
    assert!(h.query_by_label("Transform").is_none(), "the sections give way to the results");
    h.get_by_role_and_label(Role::TextInput, "Search attributes").focus();
    h.run();
    h.event(egui::Event::Text("zzz".into()));
    h.run();
    h.get_by_label("No attribute matches the search.");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(h.state().props_nav.search.is_empty(), "Escape clears the search");
}

#[test]
fn a_number_with_a_natural_range_has_a_slider_that_works_by_keyboard() {
    let (mut h, ids) = two();
    select(&mut h, ids[0]);
    // Open the Material section by keyboard.
    h.get_by_label("Material").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let before = h.state().doc.scene.get(ids[0]).unwrap().material.roughness;
    let steps = h.state().doc.undo.len();
    press(&mut h, Role::Slider, "Roughness, slider", Key::ArrowRight);
    let after = h.state().doc.scene.get(ids[0]).unwrap().material.roughness;
    assert!(after > before, "{before} -> {after}");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one key press, one undo step");
    assert!(h.query_by_label("Position X, slider").is_none(), "positions have no natural range");
}
