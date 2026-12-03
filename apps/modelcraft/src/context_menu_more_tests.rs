//! Context menus on Properties fields, the time bar, Layers window rows and selection sets, opened
//! by keyboard (Shift+F10 or the Menu key) and driven with the arrows and Enter.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::app::ModelApp;
use crate::key_marker::KeyState;
use crate::ui_tests::{harness, palette};

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Open the context menu of the widget named `name` with `key` (Shift+F10 when `shift`).
fn open_on(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key, shift: bool) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    if shift {
        h.key_press_modifiers(Modifiers::SHIFT, key);
    } else {
        h.key_press(key);
    }
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu of {name} opened");
}

/// Open the context menu of the widget whose name is `name`, whatever its role.
fn open_on_label(h: &mut Harness<'static, ModelApp>, name: &str, key: Key, shift: bool) {
    h.get_by_label(name).focus();
    h.run();
    if shift {
        h.key_press_modifiers(Modifiers::SHIFT, key);
    } else {
        h.key_press(key);
    }
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu of {name} opened");
}

/// Press Down until the focused entry is `label`, then Enter.
fn pick(h: &mut Harness<'static, ModelApp>, label: &str) {
    for _ in 0..30 {
        // An entry's name starts with its label; its shortcut follows.
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            h.key_press(Key::Enter);
            h.run();
            h.run();
            return;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    panic!("no entry {label:?}; focus is on {:?}", focused_label(h));
}

#[test]
fn a_field_is_keyed_and_its_value_copied_and_pasted_from_its_menu() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    h.get_by_role_and_label(Role::SpinButton, "Position X").set_value_accesskit(1.5);
    h.run();
    h.run();
    open_on(&mut h, Role::SpinButton, "Position X", Key::F10, true);
    assert!(focused_label(&h).is_some_and(|l| l.starts_with("Set Key")), "the first entry has the focus");
    pick(&mut h, "Set Key");
    assert_eq!(crate::key_marker::state_of(&h.state().doc.scene, id, "translate.x"), KeyState::Keyed, "keyed from the field's menu");
    open_on(&mut h, Role::SpinButton, "Position X", Key::Menu, false);
    pick(&mut h, "Copy Value");
    open_on(&mut h, Role::SpinButton, "Position Y", Key::Menu, false);
    pick(&mut h, "Paste Value (1.500)");
    let y = h.state().doc.scene.get(id).map(|o| o.transform.translation.y).unwrap_or_default();
    assert!((y - 1.5).abs() < 1e-4, "pasted: {y}");
}

#[test]
fn the_time_bar_menu_goes_to_the_end() {
    let mut h = harness();
    h.run();
    open_on(&mut h, Role::Slider, "Frame slider", Key::Menu, false);
    pick(&mut h, &crate::anim_ui::AnimAction::LastFrame.label());
    let anim = &h.state().doc.scene.anim;
    assert_eq!(anim.frame, anim.time.end, "Go to End from the time bar's menu");
}

#[test]
fn a_layer_is_hidden_and_a_selection_set_removed_from_their_menus() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "New Layer from Selection");
    palette(&mut h, "Layers…");
    let layer = h.state().doc.scene.layers[0].name.clone();
    open_on_label(&mut h, &format!("Layer name: {layer}"), Key::F10, true);
    pick(&mut h, "Hide Layer");
    assert!(!h.state().doc.scene.layers[0].visible, "the layer is hidden from its menu");
    h.key_press(Key::Escape);
    h.run();
    palette(&mut h, "Save Selection as Set");
    let set = h.state().doc.scene.sets[0].name.clone();
    // The section was shown empty, so it is folded: open it by keyboard.
    h.get_by_label("Selection Sets").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    open_on(&mut h, Role::Button, &format!("Select set {set}"), Key::Menu, false);
    pick(&mut h, "Remove Set");
    assert!(h.state().doc.scene.sets.is_empty(), "the set is removed from its menu");
}

#[test]
fn a_history_row_goes_back_to_its_step_and_a_brush_goes_on_the_quick_bar_from_their_menus() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    assert_eq!(h.state().doc.scene.len(), 2);
    let row = h
        .get_all_by_role(Role::Button)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("History step 1:")))
        .map(|n| n.accesskit_node().label().unwrap_or_default());
    let row = row.expect("the first history row");
    open_on_label(&mut h, &row, Key::Menu, false);
    pick(&mut h, "Go to This Step");
    assert_eq!(h.state().doc.scene.len(), 1, "back to step 1: the sphere is undone");
    // A brush button's menu puts its brush on the Quick Bar.
    h.state_mut().set_workspace(crate::app::Workspace::Sculpt);
    h.run();
    h.run();
    let clay = crate::actions::brush_label(modelcraft_engine::sculpt::BrushKind::Clay);
    open_on_label(&mut h, &clay, Key::F10, true);
    pick(&mut h, "Add to the Quick Bar");
    let id = crate::actions::Action::Brush(modelcraft_engine::sculpt::BrushKind::Clay).id();
    assert!(h.state().shelf.contains(&id), "{:?}", h.state().shelf);
}
