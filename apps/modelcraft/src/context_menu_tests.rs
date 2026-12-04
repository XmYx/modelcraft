//! Context menus by keyboard (Shift+F10 and the Menu key) and by right click: the viewport and
//! the Scene tree rows (`crate::context_menu`, `crate::view_menu`).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode};
use crate::ui_tests::{harness, palette};

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn viewport_focused(h: &Harness<'static, ModelApp>) -> bool {
    h.root().query_all(by()).find(|n| n.is_focused()).is_some_and(|n| n.accesskit_node().role() == Role::Canvas)
}

fn focus_viewport(h: &mut Harness<'static, ModelApp>) {
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    assert!(viewport_focused(h), "the view has the focus");
}

/// Press Down until the focused entry is `label` (at most 40 presses).
fn down_to(h: &mut Harness<'static, ModelApp>, label: &str) {
    for _ in 0..40 {
        // An entry's name starts with its label; its shortcut follows.
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            return;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    panic!("no entry {label:?} in the menu; focus is on {:?}", focused_label(h));
}

#[test]
fn shift_f10_on_the_view_opens_its_menu_on_the_first_entry_and_enter_runs_it() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    focus_viewport(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    // The menu starts with the row of selection modes; its first entry takes the focus.
    assert_eq!(focused_label(&h), Some(crate::tool_rail::mode_name(crate::app::SelectMode::Object)), "the first entry takes the focus");
    down_to(&mut h, &Action::Rename.label());
    down_to(&mut h, &Action::Duplicate.label());
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.len(), 2, "Duplicate ran from the menu");
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu closed");
    h.run();
    assert!(viewport_focused(&h), "the focus is back on the view");
}

#[test]
fn escape_closes_the_menu_returns_the_focus_and_keeps_the_selection() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection.clone();
    focus_viewport(&mut h);
    h.key_press(Key::Menu);
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "the Menu key opens it");
    assert!(!viewport_focused(&h), "the focus is in the menu");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert!(!egui::Popup::is_any_open(&h.ctx), "Esc closes it");
    assert_eq!(h.state().selection, cube, "Esc in a menu does not clear the selection");
    assert!(viewport_focused(&h), "the focus is back on the view");
}

#[test]
fn the_view_menu_offers_what_applies() {
    let mut h = harness();
    h.run();
    let names = |h: &Harness<'static, ModelApp>| -> Vec<String> {
        crate::view_menu::groups(h.state()).into_iter().flat_map(|(name, items)| name.into_iter().chain(items.into_iter().map(|a| a.label()))).collect()
    };
    // Nothing selected: Create's groups and the view presets, nothing that needs a selection.
    let empty = names(&h);
    assert!(empty.contains(&Action::ViewFront.label()), "{empty:?}");
    assert!(!empty.contains(&Action::Delete.label()), "nothing to delete: {empty:?}");
    palette(&mut h, "Add Cube");
    let one = names(&h);
    for a in [Action::Rename, Action::Duplicate, Action::Delete, Action::ModeFace] {
        assert!(one.contains(&a.label()), "{a:?} in {one:?}");
    }
    assert!(!one.contains(&crate::object_manager::Op::PasteAttributes.label()), "nothing copied yet: no dead Paste");
    h.key_press(Key::Num4);
    h.run();
    assert_eq!(h.state().mode, SelectMode::Face);
    let faces = names(&h);
    assert!(faces.contains(&Action::Extrude.label()), "{faces:?}");
    // The modes are the row at the top: all four, the one it is in checked.
    let row = crate::view_menu::mode_row_entries(h.state());
    let row: Vec<(Action, bool)> = row.into_iter().map(|(a, _, on)| (a, on)).collect();
    assert_eq!(row, vec![(Action::ModeObject, false), (Action::ModeVertex, false), (Action::ModeEdge, false), (Action::ModeFace, true)]);
}

#[test]
fn a_right_click_on_the_view_opens_the_menu_and_keeps_a_selection_on_empty_space() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection.clone();
    // Near the corner of the view is empty space.
    let vp = h.get_by_label_contains("Viewport, Perspective").rect();
    let at = vp.left_top() + egui::vec2(30.0, vp.height() - 60.0);
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "a right click opens the menu");
    assert_eq!(h.state().selection, cube, "a right click on empty space keeps the selection");
    let delete = Action::Delete.label();
    assert!(h.get_all_by_role(Role::Button).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&delete))), "the object entries are in the menu");
}

#[test]
fn the_menu_key_on_a_tree_row_selects_it_and_offers_the_object_actions() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    let sphere = h.state().selection.clone();
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    h.key_press(Key::Menu);
    h.run();
    h.run();
    assert_ne!(h.state().selection, sphere, "the row the menu opened on is selected");
    let cube = h.state().selection.clone();
    down_to(&mut h, &crate::view_extras::ViewAction::HideSelected.label());
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.get(cube[0]).is_some_and(|o| !o.visible), "Hide Selected ran on the cube from its row's menu");
    h.run();
    assert_eq!(focused_label(&h).as_deref(), Some("Cube"), "the focus is back on the row");
}

#[test]
fn the_object_menu_adds_and_removes_tags_that_apply() {
    use crate::organize_ui::Op;
    use modelcraft_engine::scene::TagKind;
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    let groups = |h: &Harness<'static, ModelApp>| crate::view_menu::groups(h.state());
    let add_groups = groups(&h).into_iter().filter(|(n, _)| n.as_deref() == Some("Add Tag")).count();
    assert_eq!(add_groups, 1, "one Add Tag submenu, the tags' own");
    assert!(!groups(&h).iter().any(|(n, _)| n.as_deref() == Some("Remove Tag")), "no tags yet, nothing to remove");
    // Shift+F10 on the view, down to Add Tag, open it, run Add Render Tag.
    focus_viewport(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    down_to(&mut h, "Add Tag");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let render = Action::Organize(Op::AddTag(TagKind::Render)).label();
    // An entry's name starts with its label; its shortcut text may follow.
    let shown = |h: &Harness<'static, ModelApp>| h.root().query_all(by()).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&render)));
    if !shown(&h) {
        // The submenu did not open on Enter: open it as a pointer does (the focus is on it).
        if let Some(n) = h.root().query_all(by()).find(|n| n.is_focused()) {
            n.click();
        }
        h.run();
        h.run();
    }
    assert!(shown(&h), "the Add Tag submenu offers {render}");
    if let Some(n) = h.root().query_all(by()).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(&render))) {
        n.focus();
    }
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.tag(cube, TagKind::Render).is_some(), "the render tag was added from the menu");
    // Now the menu offers to remove it and no longer to add it.
    let g = groups(&h);
    let remove = Action::Organize(Op::RemoveTag(TagKind::Render));
    assert!(g.iter().any(|(n, a)| n.as_deref() == Some("Remove Tag") && a.contains(&remove)), "{:?}", g.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>());
    let add_render = Action::Organize(Op::AddTag(TagKind::Render));
    assert!(!g.iter().any(|(_, a)| a.contains(&add_render)), "no second render tag on offer");
}
