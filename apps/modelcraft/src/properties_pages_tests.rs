//! kittest tests of the Properties pages (tabs chosen by keyboard, Shift adds a page) and of the
//! Basic page: name, in renders, see-through and display colour, one undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{DisplayMode, ObjectId, Tag};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn press(h: &mut Harness<'static, ModelApp>, name: &str, m: Modifiers, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press_modifiers(m, key);
    h.run();
    h.run();
}

fn cube() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().doc.scene.objects()[0].id;
    (h, id)
}

#[test]
fn a_tab_shows_one_page_shift_adds_one_and_all_shows_every_section() {
    let (mut h, _) = cube();
    assert!(h.query_by_label("Transform").is_some() && h.query_by_label("Build History").is_some());
    press(&mut h, "Material page", Modifiers::NONE, Key::Enter);
    assert!(h.query_by_label("Transform").is_none(), "only the Material page");
    assert!(h.query_by_label("Build History").is_none());
    h.get_by_label("Material");
    press(&mut h, "Coordinates page", Modifiers::SHIFT, Key::Enter);
    assert!(h.query_by_label("Transform").is_some(), "Shift adds the Coordinates page");
    assert!(h.query_by_label("Build History").is_none());
    press(&mut h, "All pages", Modifiers::NONE, Key::Enter);
    assert!(h.query_by_label("Build History").is_some());
}

#[test]
fn the_basic_page_renames_and_switches_by_keyboard_one_step_each() {
    let (mut h, id) = cube();
    press(&mut h, "Basic page", Modifiers::NONE, Key::Enter);
    let steps = h.state().doc.undo.len();
    // Rename: type, then leave the field with Tab.
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("Crate".into()));
    h.run();
    h.key_press(Key::Tab);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.get(id).unwrap().name, "Crate");
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    press(&mut h, "In renders", Modifiers::NONE, Key::Space);
    assert!(h.state().doc.scene.get(id).unwrap().tags.iter().any(|t| matches!(t, Tag::Render { visible: false })));
    press(&mut h, "See-through", Modifiers::NONE, Key::Space);
    assert!(h.state().doc.scene.get(id).unwrap().tags.iter().any(|t| matches!(t, Tag::Display { mode: DisplayMode::SeeThrough })));
    press(&mut h, "Display colour: Red", Modifiers::NONE, Key::Enter);
    assert!(h.state().doc.scene.get(id).unwrap().display_color.is_some());
    assert_eq!(h.state().doc.undo.len(), steps + 4, "one undo step per change");
    press(&mut h, "Display colour: the material's", Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().doc.scene.get(id).unwrap().display_color, None);
}
