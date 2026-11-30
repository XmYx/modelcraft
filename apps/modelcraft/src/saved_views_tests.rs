//! kittest tests of saved views: saved from the palette, gone back to from a view's View menu by
//! keyboard, removed and undone, and kept in the project file.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn press(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn a_saved_view_is_kept_and_gone_back_to_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let steps = h.state().doc.undo.len();
    let at = h.state().views[0].camera;
    palette(&mut h, "Save View");
    assert_eq!(h.state().doc.scene.views.len(), 1);
    assert_eq!(h.state().doc.scene.views[0].name, "View 1");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "saving is one undo step");
    // Move away, then go back from the view's own View menu.
    h.state_mut().views[0].camera.yaw += 1.0;
    h.state_mut().views[0].camera.distance *= 2.0;
    press(&mut h, "View menu of the Perspective view", Key::Enter);
    h.get_by_role_and_label(Role::Button, "Go to saved view View 1").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let back = h.state().views[0].camera;
    assert!((back.yaw - at.yaw).abs() < 1e-5 && (back.distance - at.distance).abs() < 1e-5);
    assert_eq!(h.state().doc.undo.len(), steps + 1, "going to a view is not an undo step");
}

#[test]
fn a_saved_view_is_removed_and_the_removal_undone() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Save View");
    palette(&mut h, "Save View");
    let names: Vec<_> = h.state().doc.scene.views.iter().map(|v| v.name.clone()).collect();
    assert_eq!(names, ["View 1", "View 2"]);
    h.get_by_label("View menu of the Perspective view").click();
    h.run();
    h.run();
    h.get_by_label("Remove Saved View").click();
    h.run();
    h.run();
    h.get_by_label("Remove saved view View 1").click();
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.views.len(), 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.views.len(), 2, "undo brings it back");
}

#[test]
fn saved_views_are_written_with_the_project() {
    let d = std::env::temp_dir().join(format!("mc-saved-views-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let file = d.join("views.modelcraft");
    {
        let mut h = harness();
        h.run();
        palette(&mut h, "Save View");
        h.state_mut().doc.save_as(&file).unwrap();
    }
    let mut h = harness();
    h.run();
    h.state_mut().open_path(file.clone());
    h.run();
    assert_eq!(h.state().doc.scene.views.len(), 1);
    assert_eq!(h.state().doc.scene.views[0].name, "View 1");
    let _ = std::fs::remove_dir_all(&d);
}
