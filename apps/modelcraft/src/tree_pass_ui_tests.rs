//! kittest tests of the scene tree pass (UI pass stream `mcui-tree`): collapse and expand, range
//! selection, rename in the row, the toggle columns' header and sweep, and the layer stripe and
//! colour. Driven by keys wherever the tree has a keyboard path.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{Command, OrganizeCommand};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn settle(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

fn press(h: &mut Harness<'static, ModelApp>, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    settle(h);
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Cube, Sphere and Torus, in that order; the torus is selected.
fn three() -> (Harness<'static, ModelApp>, Vec<ObjectId>) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    palette(&mut h, "Add Torus");
    let ids: Vec<_> = h.state().doc.scene.objects().iter().map(|o| o.id).collect();
    (h, ids)
}

#[test]
fn left_and_right_close_and_open_a_parent_by_keyboard() {
    let (mut h, ids) = three();
    h.state_mut().run(Command::Reparent { id: ids[1], parent: Some(ids[0]) });
    settle(&mut h);
    let cube = h.get_by_role_and_label(Role::TreeItem, "Cube");
    assert_eq!(cube.accesskit_node().data().is_expanded(), Some(true), "a parent starts open");
    cube.focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert!(h.query_by_role_and_label(Role::TreeItem, "Sphere").is_none(), "Left closes the parent");
    assert_eq!(h.get_by_role_and_label(Role::TreeItem, "Cube").accesskit_node().data().is_expanded(), Some(false));
    h.get_by_role_and_label(Role::Button, "Expand Cube");
    assert_eq!(focused_label(&h).as_deref(), Some("Cube"), "the focus stays on the row");
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    h.get_by_role_and_label(Role::TreeItem, "Sphere");
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(focused_label(&h).as_deref(), Some("Sphere"), "Right on an open parent goes to its first child");
    assert_eq!(h.state().selection, vec![ids[1]]);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(focused_label(&h).as_deref(), Some("Cube"), "Left on a child goes to its parent");
    // The arrow closes the branch too, and the tree keeps it closed.
    h.get_by_role_and_label(Role::Button, "Collapse Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    assert!(h.query_by_role_and_label(Role::TreeItem, "Sphere").is_none());
    assert!(h.state().objects.closed.contains(&ids[0]));
}

#[test]
fn shift_arrows_select_a_range_with_the_last_row_active() {
    let (mut h, ids) = three();
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    // A plain arrow sets the anchor; Shift extends from it.
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(h.state().selection, vec![ids[0]]);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(h.state().selection, vec![ids[0], ids[1], ids[2]], "the range runs from the anchor, the torus is active");
    assert_eq!(focused_label(&h).as_deref(), Some("Torus"));
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(h.state().selection, vec![ids[0], ids[1]], "Shift+Up shrinks it");
    for name in ["Cube", "Sphere"] {
        assert_eq!(h.get_by_role_and_label(Role::TreeItem, name).accesskit_node().is_selected(), Some(true));
    }
}

#[test]
fn f2_renames_in_the_row_and_escape_keeps_the_name() {
    let (mut h, ids) = three();
    h.get_by_role_and_label(Role::TreeItem, "Torus").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::F2);
    let field = h.get_by_label("New name");
    assert!(field.is_focused(), "the row's name field takes the focus");
    assert!(h.query_by_role_and_label(Role::Window, "Rename").is_none(), "no rename window while the Scene panel shows");
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("Ring".into()));
    h.run();
    let steps = h.state().doc.undo.len();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().doc.scene.get(ids[2]).map(|o| o.name.as_str()), Some("Ring"));
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert!(h.query_by_label("New name").is_none());
    settle(&mut h);
    assert_eq!(focused_label(&h).as_deref(), Some("Ring"), "the row has the focus back");
    // Escape drops what was typed.
    press(&mut h, Modifiers::NONE, Key::F2);
    press(&mut h, Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("Wrong".into()));
    h.run();
    press(&mut h, Modifiers::NONE, Key::Escape);
    settle(&mut h);
    assert_eq!(h.state().doc.scene.get(ids[2]).map(|o| o.name.as_str()), Some("Ring"));
    assert!(h.query_by_label("New name").is_none());
    assert_eq!(focused_label(&h).as_deref(), Some("Ring"), "Escape returns the focus to the row");
}

#[test]
fn the_columns_have_a_named_header_and_a_drag_down_a_column_is_one_undo_step() {
    let (mut h, ids) = three();
    for name in ["Visible column", "Locked column", "Reference only column", "In renders column"] {
        h.get_by_role_and_label(Role::ColumnHeader, name);
    }
    let steps = h.state().doc.undo.len();
    let from = h.get_by_role_and_label(Role::CheckBox, "Visible: Cube").rect().center();
    let to = h.get_by_role_and_label(Role::CheckBox, "Visible: Torus").rect().center();
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(&mut h);
    for id in &ids {
        assert!(h.state().doc.scene.get(*id).is_some_and(|o| !o.visible), "every row the drag crossed is hidden");
    }
    assert_eq!(h.state().doc.undo.len(), steps + 1, "the sweep is one undo step");
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Visible: Sphere").accesskit_node().toggled(), Some(Toggled::False));
    // The keyboard path: Space on one cell.
    h.get_by_role_and_label(Role::CheckBox, "Visible: Sphere").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    assert!(h.state().doc.scene.get(ids[1]).is_some_and(|o| o.visible));
}

#[test]
fn a_layer_shows_as_a_stripe_and_its_colour_is_picked_by_keyboard() {
    let (mut h, ids) = three();
    h.state_mut().run(Command::Organize(OrganizeCommand::AddLayer { name: "Props".into(), ids: vec![ids[0]] }));
    h.state_mut().organize.layers_open = true;
    settle(&mut h);
    let cube = h.get_by_role_and_label(Role::TreeItem, "Cube");
    assert_eq!(cube.accesskit_node().description().as_deref(), Some("Layer Props"), "the stripe's layer is named for screen readers");
    assert!(h.get_by_role_and_label(Role::TreeItem, "Sphere").accesskit_node().description().is_none());
    h.get_by_label("Layer colour of Props").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    h.get_by_label("Layer colour: Red").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    let colour = h.state().doc.scene.layers.first().map(|l| l.color);
    assert_eq!(colour, Some(crate::properties_pages::SWATCHES[0]));
}

fn root_names(h: &Harness<'static, ModelApp>) -> Vec<String> {
    let scene = &h.state().doc.scene;
    scene.roots().iter().filter_map(|id| scene.get(*id).map(|o| o.name.clone())).collect()
}

#[test]
fn alt_arrows_move_a_row_among_its_siblings_and_in_and_out() {
    let (mut h, ids) = three();
    h.get_by_role_and_label(Role::TreeItem, "Torus").focus();
    h.run();
    let steps = h.state().doc.undo.len();
    press(&mut h, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(root_names(&h), ["Cube", "Torus", "Sphere"], "Move Up");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert_eq!(focused_label(&h).as_deref(), Some("Torus"), "the moved row keeps the focus");
    press(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(h.state().doc.scene.get(ids[2]).and_then(|o| o.parent), Some(ids[0]), "Move Under Previous puts it under the cube");
    assert_eq!(focused_label(&h).as_deref(), Some("Torus"));
    press(&mut h, Modifiers::ALT, Key::ArrowLeft);
    assert_eq!(root_names(&h), ["Cube", "Torus", "Sphere"], "Move Out puts it after its old parent");
    press(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(root_names(&h), ["Cube", "Sphere", "Torus"], "Move Down");
    press(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(root_names(&h), ["Cube", "Sphere", "Torus"], "the last row stays last");
    assert!(h.state().status.contains("already last"), "and the status bar says why: {}", h.state().status);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(root_names(&h), ["Cube", "Torus", "Sphere"], "undo puts it back");
}

#[test]
fn the_row_menu_lists_the_moves_with_their_shortcuts() {
    let (mut h, _) = three();
    h.get_by_role_and_label(Role::TreeItem, "Torus").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Menu);
    for name in ["Move Up", "Move Down", "Move Out", "Move Under Previous"] {
        assert!(h.get_all_by_role(Role::Button).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name))), "{name} is in the row menu");
    }
    if let Some(up) = h.get_all_by_role(Role::Button).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Move Up"))) {
        up.focus();
    }
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(root_names(&h), ["Cube", "Torus", "Sphere"]);
}

/// Drags the row `from` to the height `frac` (0 the top, 1 the bottom) of the row `to`.
fn drag_row(h: &mut Harness<'static, ModelApp>, from: &str, to: &str, frac: f32) {
    let start = h.get_by_role_and_label(Role::TreeItem, from).rect().center();
    let rect = h.get_by_role_and_label(Role::TreeItem, to).rect();
    let end = egui::pos2(rect.center().x, rect.top() + rect.height() * frac);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(start + (end - start) * (k as f32 / 8.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(h);
}

#[test]
fn a_drop_in_the_gap_between_rows_places_the_row_there() {
    let (mut h, ids) = three();
    drag_row(&mut h, "Torus", "Cube", 0.05);
    assert_eq!(root_names(&h), ["Torus", "Cube", "Sphere"], "dropped before the cube");
    drag_row(&mut h, "Torus", "Sphere", 0.95);
    assert_eq!(root_names(&h), ["Cube", "Sphere", "Torus"], "dropped after the sphere");
    drag_row(&mut h, "Torus", "Cube", 0.5);
    assert_eq!(h.state().doc.scene.get(ids[2]).and_then(|o| o.parent), Some(ids[0]), "dropped onto the cube, under it");
}
