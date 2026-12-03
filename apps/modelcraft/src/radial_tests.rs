//! The radial menu: hold and release, tap then click, the timeline's own ring, and the entries
//! changed in Preferences ▸ Radial Menus by keyboard (`crate::radial`).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::actions::Action;
use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::radial::Ring;
use crate::ui_tests::harness;

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn slice_centre(h: &Harness<'static, ModelApp>, label: &str) -> egui::Pos2 {
    h.get_by_role_and_label(Role::MenuItem, label).rect().center()
}

#[test]
fn holding_the_keys_and_letting_go_over_a_slice_picks_it() {
    let mut h = harness();
    h.run();
    let mid = h.get_by_label_contains("Viewport, Perspective").rect().center();
    h.hover_at(mid);
    h.run();
    h.key_down_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.run();
    assert_eq!(h.state().radial.as_ref().map(|r| r.ring), Some(Ring::Objects));
    let at = slice_centre(&h, &Action::AddPrimitive("sphere").label());
    h.hover_at(at);
    h.run();
    h.key_up_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.run();
    assert!(h.state().radial.is_none(), "letting go picks and closes");
    assert_eq!(h.state().doc.scene.len(), 1, "the slice under the pointer ran");
    let id = h.state().selection[0];
    assert!(h.state().doc.scene.get(id).is_some_and(|o| o.name.starts_with("Sphere")), "a sphere was added");
}

#[test]
fn a_tap_leaves_it_open_for_a_click() {
    let mut h = harness();
    h.run();
    let mid = h.get_by_label_contains("Viewport, Perspective").rect().center();
    h.hover_at(mid);
    h.run();
    h.key_down_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.key_up_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.run();
    assert!(h.state().radial.is_some(), "letting go with no slice aimed at keeps it open");
    h.get_by_role_and_label(Role::MenuItem, &Action::AddPrimitive("torus").label()).click();
    h.run();
    assert!(h.state().radial.is_none());
    assert_eq!(h.state().doc.scene.len(), 1, "the second click picked a slice");
}

#[test]
fn over_the_time_bar_it_offers_playback_and_keys() {
    let mut h = harness();
    h.run();
    let play = h.get_by_label("Play").rect().center();
    h.hover_at(play);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.run();
    assert_eq!(h.state().radial.as_ref().map(|r| r.ring), Some(Ring::Timeline));
    let items = crate::radial::items(h.state());
    assert!(items.contains(&Action::Anim(AnimAction::PlayPause)) && items.contains(&Action::Anim(AnimAction::KeyTransform)), "{items:?}");
    // Its slices are buttons with names, like every ring's; the first has the focus.
    assert!(h.get_by_role_and_label(Role::MenuItem, &Action::Anim(AnimAction::PlayPause).label()).is_focused());
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().radial.is_none());
}

#[test]
fn preferences_change_a_rings_slices_by_keyboard_and_restore_them() {
    let mut h = harness();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    h.run();
    h.get_by_label("Radial Menus").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    // Slice 1 of the objects ring (the first ring): Space opens its list, Down reaches "Empty".
    let name = format!("Slice 1 of the {} radial menu", Ring::Objects.label());
    h.get_by_role_and_label(Role::ComboBox, &name).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(focused_label(&h).as_deref(), Some("Empty"));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let ids = h.state().radial_custom.get("objects").cloned().unwrap_or_default();
    let defaults: Vec<String> = Ring::Objects.defaults().iter().map(|a| a.id()).collect();
    assert_eq!(ids, defaults[1..].to_vec(), "the first slice is gone, the others kept");
    assert_eq!(crate::radial::ring_items(h.state(), Ring::Objects).len(), 7);
    // Saved by id and read back the same; unknown ids are dropped.
    let mut saved = h.state().radial_custom.clone();
    saved.entry("timeline".into()).or_default().push("no.such.action".into());
    let back = crate::radial::cleaned(&saved);
    assert_eq!(back.get("objects"), Some(&ids));
    assert!(!back.contains_key("timeline"), "a ring of unknown ids falls back to its defaults");
    // Restore Default Slices, by keyboard.
    h.get_by_role_and_label(Role::Button, "Restore Default Slices").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(!h.state().radial_custom.contains_key("objects"));
    assert_eq!(crate::radial::ring_items(h.state(), Ring::Objects), Ring::Objects.defaults());
}

#[test]
fn in_a_node_editor_the_ring_offers_node_edits_and_runs_them_there() {
    use crate::node_editor::NodeCommand;
    let mut h = harness();
    h.run();
    crate::ui_tests::palette(&mut h, "Scene Nodes…");
    h.run();
    h.get_by_label_contains("Node graph").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Q);
    h.run();
    h.run();
    assert_eq!(h.state().radial.as_ref().map(|r| r.ring), Some(Ring::Nodes), "the node editor has the focus");
    let items = crate::radial::items(h.state());
    assert_eq!(items.first(), Some(&Action::NodeEdit(NodeCommand::AddNode)), "{items:?}");
    // Its first slice, by number: the editor opens its node browser.
    h.key_press(Key::Num1);
    h.run();
    h.run();
    assert!(h.state().radial.is_none());
    h.get_by_label("Search nodes");
    // Node edits are actions too: in the palette, named and with ids.
    assert!(crate::actions::all().contains(&Action::NodeEdit(NodeCommand::Group)));
    assert_eq!(Action::NodeEdit(NodeCommand::FrameAll).id(), "nodes.frame_all");
}
