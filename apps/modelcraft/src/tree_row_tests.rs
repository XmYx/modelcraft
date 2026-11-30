//! kittest tests of the scene tree's row columns: the in-renders switch by keyboard, the tag
//! column and the material swatch that copies a material by dragging.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{DisplayMode, ObjectId, Tag};
use modelcraft_engine::{Command, OrganizeCommand};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn two_objects() -> (Harness<'static, ModelApp>, Vec<ObjectId>) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    let ids: Vec<_> = h.state().doc.scene.objects().iter().map(|o| o.id).collect();
    (h, ids)
}

fn kept_out(h: &Harness<'static, ModelApp>, id: ObjectId) -> bool {
    h.state().doc.scene.get(id).is_some_and(|o| o.tags.iter().any(|t| matches!(t, Tag::Render { visible: false })))
}

#[test]
fn the_in_renders_switch_works_by_keyboard_as_one_undo_step_and_shows_a_tag() {
    let (mut h, ids) = two_objects();
    let steps = h.state().doc.undo.len();
    let switch = h.get_by_role_and_label(Role::CheckBox, "In renders: Cube");
    assert_eq!(switch.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    switch.focus();
    h.run();
    h.key_press(egui::Key::Space);
    h.run();
    h.run();
    assert!(kept_out(&h, ids[0]));
    assert!(!kept_out(&h, ids[1]));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    h.get_by_label("Render tag");
    h.get_by_role_and_label(Role::CheckBox, "In renders: Cube").focus();
    h.run();
    h.key_press(egui::Key::Space);
    h.run();
    h.run();
    assert!(!kept_out(&h, ids[0]), "the switch takes the tag off again");
    assert!(h.query_by_label("Render tag").is_none());
}

#[test]
fn every_tag_shows_in_the_row_by_name() {
    let (mut h, ids) = two_objects();
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[1]], tag: Tag::Display { mode: DisplayMode::Wireframe } }));
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[1]], tag: Tag::Protection { position: true, rotation: false, scale: false } }));
    h.run();
    h.get_by_label("Display tag");
    h.get_by_label("Protection tag");
    h.get_by_label("Material of Cube");
    h.get_by_label("Material of Sphere");
}

#[test]
fn dragging_a_swatch_onto_a_row_copies_the_material() {
    let (mut h, ids) = two_objects();
    let mut m = h.state().doc.scene.get(ids[0]).unwrap().material.clone();
    m.base_color = [0.9, 0.1, 0.1, 1.0];
    h.state_mut().run(Command::SetMaterial { id: ids[0], material: m.clone() });
    h.run();
    let from = h.get_by_label("Material of Cube").rect().center();
    let to = h.get_by_role_and_label(Role::TreeItem, "Sphere").rect().center();
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.get(ids[1]).unwrap().material.base_color, m.base_color);
    assert_eq!(h.state().doc.scene.get(ids[1]).unwrap().parent, None, "a material drop does not reparent");
}
