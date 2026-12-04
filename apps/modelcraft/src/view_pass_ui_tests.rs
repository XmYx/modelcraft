//! kittest tests of the UI pass's view stream, slice 1: the toolbar skeleton in every workspace,
//! the selection modes on the toolbar, the tool rail, the view's context menu and the radial menu,
//! Switch Between Object and Component Mode, and the mode in the status bar. Everything is driven
//! by the keyboard.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode, Tool, Workspace};
use crate::tool_rail::{mode_name, rail_name};
use crate::ui_tests::{harness, palette};

fn cube() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    assert_eq!(h.state().doc.scene.len(), 1);
    h
}

fn settle(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

/// The first node with `role` and `name` (a name another panel may also use, such as "Add").
fn first<'h>(h: &'h Harness<'static, ModelApp>, role: Role, name: &'h str) -> Node<'h> {
    h.query_all_by_role_and_label(role, name).next().unwrap_or_else(|| panic!("no {role:?} named {name:?}"))
}

/// Focus the node with `role` and `name`, press `key`.
fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    first(h, role, name).focus();
    h.run();
    h.key_press(key);
    settle(h);
}

fn toggled(h: &Harness<'static, ModelApp>, role: Role, name: &str) -> Option<Toggled> {
    first(h, role, name).accesskit_node().toggled()
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn switch_workspace(h: &mut Harness<'static, ModelApp>, ws: Workspace) {
    h.state_mut().set_workspace(ws);
    settle(h);
    assert_eq!(h.state().workspace, ws);
}

#[test]
fn every_workspace_shows_the_four_modes_and_the_transform_tools_on_the_toolbar_and_the_rail() {
    let mut h = cube();
    for ws in crate::dock::WORKSPACES {
        switch_workspace(&mut h, ws);
        let sculpt = ws == Workspace::Sculpt;
        for (m, a, _) in crate::tool_rail::MODES {
            for name in [mode_name(m), a.label()] {
                let node = first(&h, Role::Button, &name);
                let n = node.accesskit_node();
                assert_eq!(n.is_disabled(), sculpt, "{ws:?}: {name} enabled only where modes apply");
                if sculpt {
                    assert!(n.description().is_some_and(|d| d.contains("whole mesh")), "{ws:?}: {name} says why it is off: {:?}", n.description());
                }
            }
        }
        for (_, a, _) in crate::tool_rail::TOOLS {
            for label in [a.label(), rail_name(a)] {
                let n = first(&h, Role::Button, &label);
                assert_eq!(n.accesskit_node().is_disabled(), sculpt, "{ws:?}: {label}");
            }
        }
        first(&h, Role::Button, "Add Object");
        first(&h, Role::Button, "Snap");
        first(&h, Role::Button, "Four Views");
    }
}

#[test]
fn the_toolbar_face_button_switches_mode_by_keyboard_and_shows_it_everywhere() {
    let mut h = cube();
    assert_eq!(toggled(&h, Role::Button, &mode_name(SelectMode::Object)), Some(Toggled::True));
    press(&mut h, Role::Button, &mode_name(SelectMode::Face), Key::Enter);
    assert_eq!(h.state().mode, SelectMode::Face);
    assert_eq!(h.state().workspace, Workspace::Model);
    assert_eq!(toggled(&h, Role::Button, &mode_name(SelectMode::Face)), Some(Toggled::True));
    assert_eq!(toggled(&h, Role::Button, &Action::ModeFace.label()), Some(Toggled::True), "the rail shows it too");
    assert_eq!(toggled(&h, Role::Button, &mode_name(SelectMode::Object)), Some(Toggled::False));
    // The status line (a live region) announces it.
    assert_eq!(h.state().status, crate::tool_rail::mode_status(SelectMode::Face));
    // The tooltip names the key.
    assert!(crate::tool_rail::with_key(h.state(), Action::ModeFace.label(), Action::ModeFace).ends_with("(4)"));
}

#[test]
fn modes_switch_in_place_in_paint_and_uv() {
    let mut h = cube();
    for ws in [Workspace::Paint, Workspace::Uv] {
        switch_workspace(&mut h, ws);
        // The UV Editor that comes with the UV workspace keeps 1-4 for its own UV modes there.
        if ws == Workspace::Paint {
            h.key_press(Key::Num4);
            settle(&mut h);
            assert_eq!(h.state().mode, SelectMode::Face, "{ws:?}: the key works");
        } else {
            press(&mut h, Role::Button, &mode_name(SelectMode::Face), Key::Enter);
            assert_eq!(h.state().mode, SelectMode::Face, "{ws:?}: the toolbar button works");
        }
        assert_eq!(h.state().workspace, ws, "{ws:?}: the workspace stays");
        press(&mut h, Role::Button, &Action::ModeVertex.label(), Key::Space);
        assert_eq!(h.state().mode, SelectMode::Vertex, "{ws:?}: the rail button works");
        assert_eq!(h.state().workspace, ws);
        press(&mut h, Role::Button, &Action::ModeObject.label(), Key::Space);
        assert_eq!(h.state().mode, SelectMode::Object);
    }
}

#[test]
fn sculpt_modes_are_disabled_and_pressing_one_does_nothing() {
    let mut h = cube();
    switch_workspace(&mut h, Workspace::Sculpt);
    press(&mut h, Role::Button, &mode_name(SelectMode::Face), Key::Enter);
    assert_eq!(h.state().workspace, Workspace::Sculpt, "a disabled mode does not leave Sculpt");
    assert_eq!(h.state().mode, SelectMode::Object);
}

#[test]
fn the_grave_key_switches_between_object_and_the_last_component_mode() {
    let mut h = cube();
    assert_eq!(Action::ToggleComponentMode.shortcut_text(h.state()), "`");
    h.key_press(Key::Backtick);
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Face, "Face the first time");
    h.key_press(Key::Backtick);
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Object);
    h.key_press(Key::Num2);
    settle(&mut h);
    h.key_press(Key::Backtick);
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Object, "from Vertex back to Object");
    h.key_press(Key::Backtick);
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Vertex, "the last component mode");
    assert_eq!(h.state().status, crate::tool_rail::mode_status(SelectMode::Vertex));
    // It is in the palette and the Select menu.
    palette(&mut h, &Action::ToggleComponentMode.label());
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Object);
    assert_eq!(Action::ToggleComponentMode.menu(), "Select");
}

#[test]
fn the_tool_rail_is_on_by_default_holds_the_workspace_tools_and_hides_from_the_view_menu() {
    let mut h = cube();
    assert!(h.state().tool_rail);
    // Model: the modelling tools; Measure runs from the rail and shows as on.
    for a in [Action::Extrude, Action::Bevel, Action::LoopCut, Action::Cut(crate::cut_ui::Op::Knife), Action::Cut(crate::cut_ui::Op::Pen)] {
        first(&h, Role::Button, &rail_name(a));
    }
    let measure = rail_name(Action::Snap(crate::snap_ui::Op::Measure));
    press(&mut h, Role::Button, &measure, Key::Enter);
    assert!(h.state().snaps.measuring);
    assert_eq!(toggled(&h, Role::Button, &measure), Some(Toggled::True));
    // The transform tools.
    press(&mut h, Role::Button, &rail_name(Action::ToolRotate), Key::Enter);
    assert_eq!(h.state().tool, Tool::Rotate);
    // Paint: the brushes.
    switch_workspace(&mut h, Workspace::Paint);
    let brush = rail_name(Action::Paint(crate::paint_ui::Op::Brush));
    press(&mut h, Role::Button, &brush, Key::Enter);
    assert!(h.state().paint.brush);
    assert_eq!(toggled(&h, Role::Button, &brush), Some(Toggled::True));
    first(&h, Role::Button, &rail_name(Action::MatPaint(crate::matpaint_ui::Op::Pick)));
    // Sculpt: no tools of its own.
    switch_workspace(&mut h, Workspace::Sculpt);
    assert!(h.query_all_by_role_and_label(Role::Button, &rail_name(Action::Extrude)).next().is_none());
    // View ▸ Tool Rail hides it.
    palette(&mut h, &Action::ToolRail.label());
    settle(&mut h);
    assert!(!h.state().tool_rail);
    assert!(h.query_all_by_role_and_label(Role::Button, &Action::ModeFace.label()).next().is_none(), "the rail is gone");
    first(&h, Role::Button, &mode_name(SelectMode::Face));
}

#[test]
fn the_add_menu_button_opens_by_keyboard_and_adds() {
    let mut h = harness();
    h.run();
    press(&mut h, Role::Button, "Add Object", Key::Enter);
    assert!(egui::Popup::is_any_open(&h.ctx), "Enter opens the Add menu");
    // A menu row, whatever role the menu gives it.
    let sphere = Action::AddPrimitive("sphere").label();
    let found = h.query_all_by_label_contains(&sphere).next().map(|n| n.id());
    let Some(row) = found else {
        let named: Vec<String> = h.root().query_all(by()).filter_map(|n| n.accesskit_node().label()).filter(|l| l.contains("Add")).collect();
        panic!("no {sphere} in the menu; named: {named:?}");
    };
    h.root().query_all(by()).find(|n| n.id() == row).expect("the row").focus();
    h.run();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().doc.scene.len(), 1);
}

#[test]
fn the_view_menu_starts_with_the_four_modes() {
    let mut h = cube();
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    settle(&mut h);
    assert_eq!(focused_label(&h), Some(mode_name(SelectMode::Object)));
    for (m, _, _) in crate::tool_rail::MODES {
        let want = if m == SelectMode::Object { Toggled::True } else { Toggled::False };
        assert_eq!(toggled(&h, Role::MenuItemRadio, &mode_name(m)), Some(want), "{m:?}");
    }
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert_eq!(focused_label(&h), Some(mode_name(SelectMode::Edge)));
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().mode, SelectMode::Edge);
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu closed");
}

#[test]
fn the_radial_menu_carries_the_modes_in_the_object_and_component_rings() {
    let mut h = cube();
    let mid = h.get_by_label_contains("Viewport, Perspective").rect().center();
    h.hover_at(mid);
    h.run();
    palette(&mut h, &Action::RadialMenu.label());
    settle(&mut h);
    assert!(h.state().radial.is_some());
    assert_eq!(toggled(&h, Role::MenuItemRadio, &mode_name(SelectMode::Object)), Some(Toggled::True));
    press(&mut h, Role::MenuItemRadio, &mode_name(SelectMode::Vertex), Key::Enter);
    assert!(h.state().radial.is_none(), "picking a mode closes the menu");
    assert_eq!(h.state().mode, SelectMode::Vertex);
    // The Components ring has them too.
    assert!(crate::radial::has_modes(crate::radial::view_ring(h.state())));
    palette(&mut h, &Action::RadialMenu.label());
    settle(&mut h);
    assert_eq!(toggled(&h, Role::MenuItemRadio, &mode_name(SelectMode::Vertex)), Some(Toggled::True));
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(h.state().radial.is_none());
}

#[test]
fn the_status_bar_names_the_mode() {
    let mut h = cube();
    h.key_press(Key::Num3);
    settle(&mut h);
    // Not the status message: the item on the right of the bar.
    h.state_mut().status = String::new();
    settle(&mut h);
    first(&h, Role::Label, &crate::tool_rail::mode_status(SelectMode::Edge));
}

#[test]
fn a_narrow_window_keeps_the_modes_and_moves_the_rest_into_more() {
    let mut h = cube();
    h.set_size(egui::vec2(640.0, 700.0));
    settle(&mut h);
    for (m, _, _) in crate::tool_rail::MODES {
        first(&h, Role::Button, &mode_name(m));
    }
    assert!(h.query_all_by_role_and_label(Role::Button, "Snap").next().is_none(), "Snap moved into More");
    h.get_all_by_label("More").next().expect("a More menu");
}
