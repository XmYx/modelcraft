//! The modeling, UV, bake and spline entries of the object context menu (`crate::model_context`).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};

use crate::actions::Action;
use crate::app::{ModelApp, Workspace};
use crate::spline_ui::SplineAction;
use crate::ui_tests::{harness, palette};
use crate::uv_ui::UvAction;

fn names(h: &Harness<'static, ModelApp>) -> Vec<String> {
    crate::view_menu::groups(h.state()).into_iter().flat_map(|(name, items)| name.into_iter().chain(items.into_iter().map(|a| a.label()))).collect()
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

#[test]
fn a_mesh_gets_the_uv_bake_and_workspace_entries_and_two_objects_get_none() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let one = names(&h);
    for a in [Action::Subdivide, Action::Uv(UvAction::Unwrap), Action::Workspace(Workspace::Sculpt), Action::Workspace(Workspace::Paint)] {
        assert!(one.contains(&a.label()), "{a:?} in {one:?}");
    }
    assert!(!one.contains(&Action::Spline(SplineAction::Reverse).label()), "no spline entries on a mesh: {one:?}");
    palette(&mut h, "Add Sphere");
    palette(&mut h, "Select All");
    assert!(h.state().selection.len() >= 2, "two objects selected");
    assert!(crate::model_context::context_entries(h.state()).is_empty(), "nothing applies to several objects at once");
}

#[test]
fn a_spline_offers_make_editable_only_while_it_is_a_primitive() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Circle Spline");
    let primitive = names(&h);
    let editable = Action::Spline(SplineAction::MakeEditable).label();
    assert!(primitive.contains(&editable), "{primitive:?}");
    assert!(primitive.contains(&Action::Spline(SplineAction::AddGenerator("extrude")).label()), "{primitive:?}");
    assert!(!primitive.contains(&Action::Uv(UvAction::Unwrap).label()), "no UV entries on a spline: {primitive:?}");
    palette(&mut h, &editable);
    let points = names(&h);
    assert!(!points.contains(&editable), "already editable: {points:?}");
    assert!(points.contains(&Action::Spline(SplineAction::Reverse).label()), "{points:?}");
}

#[test]
fn shift_f10_reaches_the_sculpt_workspace_entry_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    let target = Action::Workspace(Workspace::Sculpt).label();
    for _ in 0..150 {
        if focused_label(&h).is_some_and(|l| l.starts_with(&target)) {
            break;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    let focused = h.root().query_all(by()).find(|n| n.is_focused()).map(|n| (n.accesskit_node().role(), n.accesskit_node().label()));
    assert!(focused.as_ref().is_some_and(|(_, l)| l.as_deref().is_some_and(|l| l.starts_with(&target))), "the entry takes the focus: {focused:?}");
    assert!(focused.is_some_and(|(r, _)| r != Role::Canvas), "the focus is in the menu");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().workspace, Workspace::Sculpt, "Enter ran the entry");
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu closed");
}
