//! The Tree over Properties layout preset (View ▸ Panels and the command palette), picked and
//! reset by keyboard. The default layouts stay as they are.

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::app::{ModelApp, PanelId, Workspace};
use crate::dock::stacked_layout;
use crate::ui_tests::{harness, palette};

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_string(a).ok() == serde_json::to_string(b).ok()
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Press `key` until the focused widget is `label` (at most 40 presses).
fn move_to(h: &mut Harness<'static, ModelApp>, key: Key, label: &str) {
    for _ in 0..40 {
        // An entry's name starts with its label; a shortcut may follow.
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            return;
        }
        h.key_press(key);
        h.run();
    }
    panic!("never reached {label:?}; focus is on {:?}", focused_label(h));
}

/// View ▸ Panels ▸ `entry`, by keyboard.
fn view_panels(h: &mut Harness<'static, ModelApp>, entry: &str) {
    h.get_by_label("View").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    move_to(h, Key::ArrowDown, "Panels");
    h.key_press(Key::ArrowRight);
    h.run();
    h.run();
    move_to(h, Key::ArrowDown, entry);
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn the_palette_stacks_the_tree_over_properties_and_reset_panels_restores_the_default() {
    let mut h = harness();
    h.run();
    let ws = h.state().workspace;
    assert_eq!(ws, Workspace::Model);
    let default = h.state().layouts.get(ws).clone();
    assert!(!h.state().layouts.shown(ws, PanelId::Coordinates), "the default stays: no Coordinates at start");
    palette(&mut h, "Tree over Properties Layout");
    h.run();
    assert!(same(h.state().layouts.get(ws), &stacked_layout()), "{:?}", h.state().layouts.get(ws));
    for p in [PanelId::Tree, PanelId::History, PanelId::Properties, PanelId::Coordinates] {
        assert!(h.state().layouts.shown(ws, p), "{p:?} shown");
    }
    // The column is to the right of the view: the tree over Properties over Coordinates.
    let tree = h.get_by_label("Panel options: Scene").rect();
    let props = h.get_by_label("Panel options: Properties").rect();
    let coords = h.get_by_label("Panel options: Coordinates").rect();
    let view = h.get_by_label_contains("Viewport, Perspective").rect();
    assert!(tree.left() > view.right() - 1.0 && props.left() > view.right() - 1.0, "on the right of the view");
    assert!(tree.top() < props.top() && props.top() < coords.top(), "tree over Properties over Coordinates");
    view_panels(&mut h, "Reset Panels");
    assert!(same(h.state().layouts.get(ws), &default), "Reset Panels restores the default");
}

#[test]
fn the_view_panels_menu_has_the_preset_and_it_is_saved_like_any_layout() {
    let mut h = harness();
    h.run();
    view_panels(&mut h, "Tree over Properties Layout");
    let ws = h.state().workspace;
    assert!(same(h.state().layouts.get(ws), &stacked_layout()));
    let back = crate::dock::Layouts::from_saved(&h.state().layouts.to_saved());
    assert!(same(back.get(ws), &stacked_layout()), "it comes back from the preferences");
}
