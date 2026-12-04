//! Keyboard and accessibility-tree tests of the Quad Remesh window (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;

use crate::actions::Action;
use crate::app::{ModelApp, SelectMode};
use crate::ui_tests::{harness, palette};

/// Step until the remesh running on its worker has been applied (or has stopped).
pub(crate) fn wait(h: &mut Harness<'static, ModelApp>) {
    for _ in 0..6000 {
        h.step();
        if h.state().quad_remesh.as_ref().is_none_or(|w| !w.busy()) {
            h.step();
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the quad remesh did not finish: {}", h.state().status);
}

#[test]
fn quad_remesh_runs_from_a_window_driven_by_keyboard_and_undoes_in_one_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Quad Remesh");
    assert_eq!(h.state().status, "Select a mesh to remesh first");
    assert!(h.state().quad_remesh.is_none());
    palette(&mut h, "Add Cube");
    let n = h.state().doc.scene.len();
    palette(&mut h, "Quad Remesh");
    h.run();
    assert!(h.state().quad_remesh.is_some(), "the window opens: {}", h.state().status);
    // The window takes the focus on its first field and names every control.
    assert!(h.get_by_role_and_label(Role::SpinButton, "Target faces").is_focused(), "the first field has the focus");
    h.get_by_role_and_label(Role::SpinButton, "Crease angle");
    h.get_by_role_and_label(Role::CheckBox, "Aim for a face count");
    h.get_by_role_and_label(Role::CheckBox, "Mirror-symmetric across X");
    h.get_by_role_and_label(Role::CheckBox, "Follow the selected edges (0)");
    h.get_by_role_and_label(Role::Button, "Remesh");
    // Escape closes it without making anything.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().quad_remesh.is_none());
    assert_eq!(h.state().doc.scene.len(), n);
    // Open again, type a face count, and Shift+Enter remeshes.
    palette(&mut h, "Quad Remesh");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Target faces").set_value_accesskit(96.0);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    wait(&mut h);
    assert_eq!(h.state().doc.scene.len(), n + 1, "{}", h.state().status);
    assert!(h.state().status.starts_with("Quad Remesh: "), "{}", h.state().status);
    assert!(h.state().status.contains("% quads"), "{}", h.state().status);
    assert!(h.state().quad_remesh.is_none(), "remeshing closes the window");
    let made = h.state().doc.scene.objects().iter().find(|o| o.name == "Cube quads").map(|o| o.id).expect("a new object named after the source");
    assert_eq!(h.state().selection, vec![made], "the new object is selected");
    let app = h.state_mut();
    let mesh = app.doc.eval.evaluate(&app.doc.scene, made).mesh;
    let quads = (0..mesh.face_count() as u32).filter(|f| mesh.face_len(*f) == 4).count();
    assert!(quads * 100 >= mesh.face_count() * 95 && (70..=130).contains(&mesh.face_count()), "{} faces, {quads} quads", mesh.face_count());
    // One undo step takes it away again.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.len(), n);
}

#[test]
fn selected_edges_become_guides_and_the_options_reach_the_command() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    let id = h.state().selection[0];
    {
        let app = h.state_mut();
        app.mode = SelectMode::Edge;
        app.components = [0u32, 1, 2].into_iter().collect();
    }
    palette(&mut h, "Quad Remesh");
    h.run();
    let guides = h.get_by_role_and_label(Role::CheckBox, "Follow the selected edges (3)");
    assert_eq!(guides.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True), "on when edges are selected");
    // Switch to an edge length and symmetry by keyboard: the check boxes take Space.
    h.get_by_role_and_label(Role::CheckBox, "Mirror-symmetric across X").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Aim for a face count").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Edge length").set_value_accesskit(0.25);
    h.run();
    let cmd = h.state().quad_remesh.as_ref().unwrap().command();
    match cmd {
        Command::QuadRemesh { id: src, target_faces, edge_length, guides, symmetry, .. } => {
            assert_eq!(src, id);
            assert_eq!(target_faces, 0, "an edge length instead of a count");
            assert!((edge_length - 0.25).abs() < 1e-6);
            assert_eq!(guides, vec![0, 1, 2]);
            assert!(symmetry);
        }
        other => panic!("{other:?}"),
    }
    h.get_by_role_and_label(Role::Button, "Remesh").click();
    h.run();
    wait(&mut h);
    assert!(h.state().status.starts_with("Quad Remesh: "), "{}", h.state().status);
}

#[test]
fn quad_remesh_works_while_sculpting_and_sculpting_moves_to_the_result() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    let src = h.state().doc.sculpt.as_ref().map(|s| s.id).expect("sculpting");
    palette(&mut h, "Quad Remesh");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Target faces").set_value_accesskit(300.0);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    wait(&mut h);
    assert!(h.state().status.starts_with("Quad Remesh: "), "{}", h.state().status);
    let now = h.state().doc.sculpt.as_ref().map(|s| s.id).expect("still sculpting");
    assert_ne!(now, src, "sculpting moved on to the new object");
    assert!(h.state().doc.scene.get(src).is_some(), "the source stays");
}

#[test]
fn quad_remesh_is_in_the_mesh_menu_and_the_palette() {
    assert!(crate::menus::mesh_groups().iter().any(|g| g.items.contains(&Action::QuadRemesh)));
    assert!(crate::actions::all().contains(&Action::QuadRemesh));
    assert_eq!(Action::QuadRemesh.id(), "mesh.quad_remesh");
}
