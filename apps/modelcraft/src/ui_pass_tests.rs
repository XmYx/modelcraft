//! kittest tests of the UI pass's first slice: the in-renders switches keep a Render tag's other
//! settings, every Properties tab and row stays inside the panel, and tool options that do not fit
//! the bar are reached through its More menu by keyboard.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{ObjectId, Tag};
use modelcraft_engine::{Command, OrganizeCommand};

use crate::actions::Action;
use crate::app::{ModelApp, Workspace};
use crate::ui_tests::{harness, palette};

/// The width of the window the harness draws (`ui_tests::harness`); Properties is docked at its
/// right edge.
const WINDOW_W: f32 = 1500.0;

fn cube() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().doc.scene.objects()[0].id;
    (h, id)
}

fn render_tag(h: &Harness<'static, ModelApp>, id: ObjectId) -> Option<Tag> {
    h.state().doc.scene.get(id).and_then(|o| o.tags.iter().find(|t| matches!(t, Tag::Render { .. })).cloned())
}

/// A matte with its own object ID that reflections do not see.
fn matte() -> Tag {
    Tag::Render { visible: true, camera: true, reflections: false, shadows: true, matte: true, object_id: 7 }
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

/// After the switch `name` was pressed twice (out of renders, then back in), the tag is the one
/// the object started with; in between only "visible" differed.
fn switch_keeps_the_tag(h: &mut Harness<'static, ModelApp>, id: ObjectId, name: &str) {
    h.state_mut().run(Command::Organize(OrganizeCommand::SetTag { ids: vec![id], tag: matte() }));
    h.run();
    for visible in [false, true] {
        let steps = h.state().doc.undo.len();
        press(h, Role::CheckBox, name, Key::Space);
        let Some(Tag::Render { visible: now, reflections, matte, object_id, .. }) = render_tag(h, id) else { panic!("the Render tag is gone") };
        assert_eq!((now, reflections, matte, object_id), (visible, false, true, 7), "only the visible switch changed");
        assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    }
    assert_eq!(render_tag(h, id), Some(matte()));
}

#[test]
fn the_tree_in_renders_switch_keeps_a_matte_and_its_object_id() {
    let (mut h, id) = cube();
    switch_keeps_the_tag(&mut h, id, "In renders: Cube");
}

#[test]
fn the_basic_page_in_renders_switch_keeps_a_matte_and_its_object_id() {
    let (mut h, id) = cube();
    h.get_by_label("Basic page").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    switch_keeps_the_tag(&mut h, id, "In renders");
}

#[test]
fn every_properties_tab_is_in_sight() {
    let (h, _) = cube();
    for name in ["All pages", "Basic page", "Coordinates page", "Object page", "Material page", "Rig page", "Tags page", "History page"] {
        let r = h.get_by_label(name).rect();
        assert!(r.width() > 0.0 && r.right() <= WINDOW_W, "{name} is cut off: {r:?}");
    }
}

#[test]
fn the_formula_and_driven_key_rows_stay_inside_properties() {
    let (h, _) = cube();
    for name in ["Set Formula", "Set Driven Key"] {
        let r = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(r.width() > 0.0 && r.right() <= WINDOW_W, "{name} is cut off: {r:?}");
    }
}

#[test]
fn tool_options_that_do_not_fit_are_in_the_more_menu_and_run_by_keyboard() {
    let (mut h, _) = cube();
    h.state_mut().set_workspace(Workspace::Paint);
    h.run();
    h.run();
    // The Paint workspace has more tool options than the bar is wide: the bar ends in More, and
    // More itself is inside the window.
    let more = h.get_by_label("More").rect();
    assert!(more.right() <= WINDOW_W, "More is cut off: {more:?}");
    // A command late in the row is not on the bar (the Paint panel has its own button for it).
    let pick = Action::MatPaint(crate::matpaint_ui::Op::Pick).label();
    let on_screen = h.get_all_by_label_contains(&pick).count();
    h.get_by_label("More").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "Enter opened the More menu");
    assert_eq!(h.get_all_by_label_contains(&pick).count(), on_screen + 1, "the menu lists the command that did not fit");
    // The menu's row is the topmost of them: the menu hangs from the bar.
    let mut rows: Vec<_> = h.get_all_by_label_contains(&pick).collect();
    rows.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    rows[0].focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().status, "Click the mesh", "Enter ran the command from the menu");
    assert!(!egui::Popup::is_any_open(&h.ctx), "running a command closes the menu");
}
