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

fn tag_kinds(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<modelcraft_engine::scene::TagKind> {
    h.state().doc.scene.get(id).map(|o| o.tags.iter().map(|t| t.kind()).collect()).unwrap_or_default()
}

/// The three objects, with a matte Render tag and a Smoothing tag on the cube.
fn tagged() -> (Harness<'static, ModelApp>, Vec<ObjectId>) {
    use modelcraft_engine::scene::Tag;
    let (mut h, ids) = three();
    let render = Tag::Render { visible: true, camera: true, reflections: true, shadows: true, matte: true, object_id: 0 };
    for tag in [render, Tag::Smoothing { angle: 30.0 }] {
        h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[0]], tag }));
    }
    settle(&mut h);
    (h, ids)
}

#[test]
fn right_walks_into_the_tags_and_enter_edits_the_tag_in_properties() {
    use modelcraft_engine::scene::TagKind;
    let (mut h, ids) = tagged();
    let render = h.get_by_role_and_label(Role::Button, "Render tag");
    assert!(render.accesskit_node().description().is_some_and(|d| d.contains("matte")), "the part says its state");
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(focused_label(&h).as_deref(), Some("Render tag"), "Right goes from the name to the first tag");
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(focused_label(&h).as_deref(), Some("Smoothing tag"));
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().selection, vec![ids[0]], "the tag's object is selected");
    assert_eq!(h.state().objects.active_tag, Some((ids[0], TagKind::Smoothing)));
    assert!(h.state().props_pages.shows(crate::properties_pages::Page::Tags) && !h.state().props_pages.all(), "Properties shows the Tags page");
    h.get_by_label("Smoothing tag settings");
    assert_eq!(focused_label(&h).as_deref(), Some("Smoothing angle"), "the tag's first field has the focus");
    // Back along the row to the name.
    h.get_by_role_and_label(Role::Button, "Smoothing tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(focused_label(&h).as_deref(), Some("Cube"));
}

#[test]
fn space_delete_and_alt_arrows_on_a_focused_tag() {
    use modelcraft_engine::scene::{Tag, TagKind};
    let (mut h, ids) = tagged();
    h.get_by_role_and_label(Role::Button, "Render tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    let render = h.state().doc.scene.tag(ids[0], TagKind::Render).cloned();
    assert!(matches!(render, Some(Tag::Render { visible: false, matte: true, .. })), "Space takes it out of renders and keeps the matte: {render:?}");
    let steps = h.state().doc.undo.len();
    press(&mut h, Modifiers::ALT, Key::ArrowRight);
    assert_eq!(tag_kinds(&h, ids[0]), [TagKind::Smoothing, TagKind::Render], "Alt+Right moves the tag, not the row");
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    assert_eq!(h.state().doc.scene.roots(), ids, "the rows stay in place");
    assert_eq!(focused_label(&h).as_deref(), Some("Render tag"), "the moved tag keeps the focus");
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(tag_kinds(&h, ids[0]), [TagKind::Smoothing], "Delete removes the focused tag");
    assert!(h.state().doc.scene.get(ids[0]).is_some(), "and not the object");
    assert_eq!(focused_label(&h).as_deref(), Some("Smoothing tag"), "the focus moves to the next tag");
}

#[test]
fn copy_tag_and_paste_it_onto_the_selection_as_one_step() {
    use modelcraft_engine::scene::TagKind;
    let (mut h, ids) = tagged();
    h.get_by_role_and_label(Role::Button, "Smoothing tag").focus();
    h.run();
    press(&mut h, Modifiers::COMMAND, Key::C);
    // Sphere and torus selected, by keyboard, then paste from the torus's row.
    h.get_by_role_and_label(Role::TreeItem, "Sphere").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(h.state().selection, vec![ids[1], ids[2]]);
    let steps = h.state().doc.undo.len();
    press(&mut h, Modifiers::COMMAND, Key::V);
    assert_eq!(tag_kinds(&h, ids[1]), [TagKind::Smoothing]);
    assert_eq!(tag_kinds(&h, ids[2]), [TagKind::Smoothing]);
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step for every object");
}

#[test]
fn the_tag_menu_switches_one_render_setting_and_the_plus_adds_a_tag() {
    use modelcraft_engine::scene::{Tag, TagKind};
    let (mut h, ids) = tagged();
    h.get_by_role_and_label(Role::Button, "Render tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Menu);
    for name in ["Edit", "Copy Tag", "Cut Tag", "Remove Tag", "Move Left", "Move Right", "In Renders", "Visible to Camera", "In Reflections", "Casts Shadows"] {
        assert!(h.get_all_by_role(Role::Button).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with(name))), "{name} is in the tag's menu");
    }
    if let Some(b) = h.get_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some("Casts Shadows")) {
        b.focus();
    }
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    let render = h.state().doc.scene.tag(ids[0], TagKind::Render).cloned();
    assert!(matches!(render, Some(Tag::Render { shadows: false, matte: true, visible: true, .. })), "{render:?}");
    // The plus at the end of the selected row opens the kinds the object lacks.
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    h.get_by_role_and_label(Role::Button, "Add Tag to Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    assert!(h.query_by_label("Render Tag").is_none(), "a kind the object has is not offered");
    h.get_by_label("Display Tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(tag_kinds(&h, ids[0]).contains(&TagKind::Display));
}

#[test]
fn the_look_at_tag_has_a_target_picker_and_an_enabled_switch() {
    use modelcraft_engine::scene::{Tag, TagKind};
    let (mut h, ids) = three();
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[0]], tag: Tag::LookAt { target: ids[1], constraint: 0 } }));
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Look At tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    settle(&mut h);
    assert_eq!(focused_label(&h).as_deref(), Some("Look At target: Sphere"));
    h.get_by_label("Look At enabled").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Space);
    let c = match h.state().doc.scene.tag(ids[0], TagKind::LookAt) {
        Some(Tag::LookAt { constraint, .. }) => *constraint,
        _ => 0,
    };
    assert_eq!(h.state().doc.scene.constraints.get(c).map(|c| c.enabled), Some(false));
    assert!(h.get_by_role_and_label(Role::Button, "Look At tag").accesskit_node().description().is_some_and(|d| d.contains("switched off")));
}

/// Drags from the centre of node `from` to the centre of node `to` (found by role and name),
/// releasing with `mods` held.
fn drag_node(h: &mut Harness<'static, ModelApp>, from: (Role, &str), to: (Role, &str), mods: Modifiers) {
    let start = h.get_by_role_and_label(from.0, from.1).rect().center();
    let end = h.get_by_role_and_label(to.0, to.1).rect().center();
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(start + (end - start) * (k as f32 / 8.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: mods });
    settle(h);
}

#[test]
fn a_tag_drags_to_another_row_to_move_with_ctrl_to_copy_and_along_its_row_to_reorder() {
    use modelcraft_engine::scene::TagKind;
    let (mut h, ids) = tagged();
    let steps = h.state().doc.undo.len();
    drag_node(&mut h, (Role::Button, "Smoothing tag"), (Role::TreeItem, "Sphere"), Modifiers::NONE);
    assert_eq!(tag_kinds(&h, ids[1]), [TagKind::Smoothing], "the tag moved to the sphere");
    assert_eq!(tag_kinds(&h, ids[0]), [TagKind::Render], "and left the cube");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "as one undo step");
    drag_node(&mut h, (Role::Button, "Render tag"), (Role::TreeItem, "Torus"), Modifiers::COMMAND);
    assert_eq!(tag_kinds(&h, ids[2]), [TagKind::Render], "Ctrl copies");
    assert_eq!(tag_kinds(&h, ids[0]), [TagKind::Render], "and the cube keeps its tag");
    // Along its own row: onto the tag before it.
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[0]], tag: modelcraft_engine::scene::Tag::Smoothing { angle: 20.0 } }));
    settle(&mut h);
    let cube = h.get_by_role_and_label(Role::TreeItem, "Cube").rect();
    let on_cube_row = |name: &str| {
        h.get_all_by_role(Role::Button)
            .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
            .map(|n| n.rect())
            .find(|r| (r.center().y - cube.center().y).abs() < 4.0)
    };
    let (smoothing, render) = (on_cube_row("Smoothing tag"), on_cube_row("Render tag"));
    let (Some(from), Some(to)) = (smoothing, render) else { panic!("the cube's tags are on its row") };
    h.event(egui::Event::PointerMoved(from.center()));
    h.event(egui::Event::PointerButton { pos: from.center(), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(from.center() + (to.center() - from.center()) * (k as f32 / 8.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: to.center(), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(&mut h);
    assert_eq!(tag_kinds(&h, ids[0]), [TagKind::Smoothing, TagKind::Render], "reordered along the row");
}

#[test]
fn a_look_at_tag_cannot_land_on_its_own_target_and_says_why() {
    use modelcraft_engine::scene::{Tag, TagKind};
    let (mut h, ids) = three();
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![ids[0]], tag: Tag::LookAt { target: ids[1], constraint: 0 } }));
    settle(&mut h);
    drag_node(&mut h, (Role::Button, "Look At tag"), (Role::TreeItem, "Sphere"), Modifiers::NONE);
    assert!(h.state().doc.scene.tag(ids[1], TagKind::LookAt).is_none());
    assert!(h.state().doc.scene.tag(ids[0], TagKind::LookAt).is_some(), "the tag stays where it was");
    assert!(h.state().status.contains("look at itself"), "{}", h.state().status);
}

#[test]
fn the_model_demo_shows_tags_without_adding_undo_steps() {
    use modelcraft_engine::scene::TagKind;
    let mut doc = modelcraft_engine::Document::new();
    let body = crate::demo::model(&mut doc);
    let steps = doc.undo.len();
    let kinds =
        |name: &str| doc.scene.objects().iter().find(|o| o.name == name).map(|o| o.tags.iter().map(|t| t.kind()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(kinds("Body"), [TagKind::Smoothing, TagKind::Protection]);
    assert_eq!(kinds("Torus"), [TagKind::Display]);
    assert_eq!(kinds("Cylinder"), [TagKind::Render]);
    assert!(body.is_some());
    // The tags are part of building the scene: undoing the last step leaves them on.
    assert_eq!(doc.undo.len(), steps);
}

#[test]
fn shift_arrows_across_a_closed_branch_select_only_the_rows_shown() {
    let (mut h, ids) = three();
    // Sphere under the cube, the cube closed: the rows shown are Cube and Torus.
    h.state_mut().run(Command::Reparent { id: ids[1], parent: Some(ids[0]) });
    settle(&mut h);
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowLeft);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(h.state().selection, vec![ids[0], ids[2]], "the hidden sphere is not in the range");
    assert_eq!(focused_label(&h).as_deref(), Some("Torus"));
    // Opened again, the same range takes the sphere.
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(h.state().selection, vec![ids[0], ids[1], ids[2]]);
}

#[test]
fn attached_data_shows_as_parts_that_open_where_it_is_edited() {
    use crate::properties_pages::Page;
    let (mut h, ids) = three();
    let expr = Command::Rig(modelcraft_engine::RigCommand::SetExpression { target: ids[0], path: "translate.y".into(), expr: "1".into() });
    assert!(h.state_mut().run(expr), "{}", h.state().status);
    settle(&mut h);
    assert!(h.query_by_label("Formulas of Sphere").is_none(), "only what an object carries shows");
    let fx = h.get_by_role_and_label(Role::Button, "Formulas of Cube");
    assert!(fx.accesskit_node().description().is_some_and(|d| d.contains("1 formulas")));
    fx.focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().selection, vec![ids[0]]);
    assert!(h.state().props_pages.shows(Page::Rig) && !h.state().props_pages.all(), "Enter opens Properties at Rig");
    h.get_by_role_and_label(Role::Button, "Material tag of Sphere").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(h.state().selection, vec![ids[1]]);
    assert!(h.state().props_pages.shows(Page::Material));
}

#[test]
fn the_picture_states_open_the_active_tag_and_a_tag_menu() {
    use crate::shot_state::{ShotState, apply};
    use modelcraft_engine::scene::TagKind;
    let (mut h, ids) = tagged();
    let ctx = h.ctx.clone();
    apply(h.state_mut(), &ctx, ShotState::ActiveTag);
    settle(&mut h);
    assert_eq!(h.state().objects.active_tag, Some((ids[0], TagKind::Render)));
    h.get_by_label("Render tag settings");
    apply(h.state_mut(), &ctx, ShotState::TagMenu);
    settle(&mut h);
    assert!(h.state().objects.tag_menu.is_none(), "the menu request is used once");
    assert!(h.get_all_by_role(Role::Button).any(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Copy Tag"))), "the tag's menu is open");
}

#[test]
fn add_tag_ends_the_selected_row_and_the_smoothing_angle_is_labelled() {
    let (mut h, _) = tagged();
    h.get_by_role_and_label(Role::TreeItem, "Cube").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    let add = h.get_by_role_and_label(Role::Button, "Add Tag to Cube").rect();
    let material = h.get_by_role_and_label(Role::Button, "Material tag of Cube").rect();
    let smoothing = h.get_by_role_and_label(Role::Button, "Smoothing tag").rect();
    assert!(add.left() > material.right() && add.left() > smoothing.right(), "Add Tag is last on the row");
    h.get_by_role_and_label(Role::Button, "Smoothing tag").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    h.get_by_label("Angle");
}
