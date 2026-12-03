//! kittest tests of the grouped Mesh menu, the Window menu and the Create menu's Materials and
//! Tags groups, opened and used from the keyboard.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, Tag, TagKind};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn the_mesh_menu_keeps_every_tool_in_a_submenu() {
    let groups = crate::menus::mesh_groups();
    let all: Vec<Action> = groups.iter().flat_map(|g| g.items.iter().copied()).collect();
    for a in [
        Action::Extrude,
        Action::Inset,
        Action::Bevel,
        Action::LoopCut,
        Action::Merge,
        Action::Bridge,
        Action::FillHole,
        Action::Mirror(0),
        Action::Mirror(1),
        Action::Mirror(2),
        Action::Subdivide,
        Action::Triangulate,
        Action::Flip,
        Action::Collapse,
    ] {
        assert!(all.contains(&a), "{a:?} is in a submenu");
    }
    for o in crate::cut_ui::ALL {
        assert!(all.contains(&Action::Cut(o)));
    }
    for o in crate::poly_ui::ALL {
        assert!(all.contains(&Action::Poly(o)));
    }
    let mut names: Vec<_> = groups.iter().map(|g| g.name.clone()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), groups.len(), "submenu names do not repeat");

    // Open Mesh ▸ Add Geometry from the keyboard: Extrude and Extrude Along Spline are in it.
    let mut h = harness();
    h.run();
    press(&mut h, Role::Button, "Mesh", Key::Enter);
    h.get_by_label("Add Geometry").click();
    h.run();
    h.run();
    h.get_by_label_contains("Extrude Along Spline");
    assert!(h.get_all_by_label_contains("Extrude").count() >= 2);
}

#[test]
fn the_window_menu_lists_every_window_and_opens_one_by_keyboard() {
    let mut h = harness();
    h.run();
    press(&mut h, Role::Button, "Window", Key::Enter);
    // A menu item's name is its label, then its shortcut.
    // Some windows also have a button elsewhere (the time bar opens the Animation panel), so
    // each label must be found at least once.
    for a in crate::menus::windows() {
        assert!(h.get_all_by_label_contains(&a.label()).next().is_some(), "{} is in the Window menu", a.label());
    }
    h.get_by_role_and_label(Role::Button, "Panels");
    h.get_by_label_contains(&Action::Render(crate::render_ui::RenderAction::Settings).label()).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label("Render Settings");
}

fn tags(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<TagKind> {
    h.state().doc.scene.get(id).map(|o| o.tags.iter().map(|t| t.kind()).collect()).unwrap_or_default()
}

#[test]
fn the_create_menu_adds_tags_to_the_selection() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Sphere");
    let ids: Vec<_> = h.state().doc.scene.objects().iter().map(|o| o.id).collect();
    h.state_mut().selection = ids.clone();
    palette(&mut h, "Add Display Tag");
    assert!(ids.iter().all(|id| tags(&h, *id).contains(&TagKind::Display)));
    palette(&mut h, "Add Look At Tag");
    let cube = h.state().doc.scene.get(ids[0]).unwrap();
    assert!(cube.tags.iter().any(|t| matches!(t, Tag::LookAt { target, .. } if *target == ids[1])), "the cube looks at the sphere");
    assert!(!tags(&h, ids[1]).contains(&TagKind::LookAt), "the target itself gets no tag");
    // The Create menu shows both new groups.
    press(&mut h, Role::Button, "Create", Key::Enter);
    h.get_by_role_and_label(Role::Button, "Tags");
    h.get_by_role_and_label(Role::Button, "Materials");
}

fn status_hint(h: &Harness<'static, ModelApp>) -> Option<String> {
    use egui_kittest::kittest::NodeT;
    h.root()
        .query_all(egui_kittest::kittest::by())
        .flat_map(|n| [n.accesskit_node().label(), n.accesskit_node().value()])
        .flatten()
        .find(|l| l.contains(": drag") || l.starts_with("Select: "))
}

#[test]
fn the_status_line_says_what_the_tool_does() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.state_mut().tool = crate::app::Tool::Move;
    h.run();
    let hint = status_hint(&h).unwrap_or_default();
    assert!(hint.starts_with("Move: drag an axis handle"), "{hint}");
    assert!(hint.contains("Ctrl+T"), "names the real shortcut: {hint}");
    h.state_mut().tool = crate::app::Tool::Select;
    h.run();
    assert!(status_hint(&h).unwrap_or_default().starts_with("Select: click objects"));
}
