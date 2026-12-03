//! Keyboard and accessibility-tree tests of Edit Motion Path and mesh ghosts (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::Vec3;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn a_path_point_is_moved_by_typing_in_the_motion_path_window() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for (frame, value) in [(0.0, 0.0), (12.0, 3.0), (24.0, 6.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(value) })));
    }
    h.run();
    palette(&mut h, "Edit Motion Path");
    assert!(h.state().path_edit.open && h.state().anim.show_paths);
    // The window takes focus on its first field; the rows are the three key frames.
    let first = h.get_by_role_and_label(Role::SpinButton, "Frame 0 path point X");
    assert!(first.is_focused(), "the first field has focus");
    h.get_by_role_and_label(Role::SpinButton, "Frame 24 path point Z");
    let steps = h.state().doc.undo.len();
    let start_before = h.state().doc.scene.world_matrix_at(id, 0.0).transform_point3(Vec3::ZERO);
    h.get_by_role_and_label(Role::SpinButton, "Frame 12 path point Y").set_value_accesskit(2.0);
    h.run();
    let at = h.state().doc.scene.world_matrix_at(id, 12.0).transform_point3(Vec3::ZERO);
    assert!((at.x - 3.0).abs() < 1e-4 && (at.y - 2.0).abs() < 1e-4 && (at.z - start_before.z).abs() < 1e-4, "{at:?}");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert!(h.state().status.contains("frame 12"), "{}", h.state().status);
    // The neighbouring keys stay where they were.
    let start = h.state().doc.scene.world_matrix_at(id, 0.0).transform_point3(Vec3::ZERO);
    assert!((start - start_before).length() < 1e-4);
    // Escape closes the window while it has focus.
    h.get_by_role_and_label(Role::SpinButton, "Frame 0 path point X").focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().path_edit.open);
}

#[test]
fn mesh_ghosts_draw_the_mesh_edges_at_the_ghost_frames() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for (frame, value) in [(0.0, 0.0), (24.0, 6.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(value) })));
    }
    h.state_mut().anim.show_paths = false;
    palette(&mut h, "Show Ghosts");
    let lines = crate::anim_ui::path_lines(h.state());
    assert_eq!(lines.len(), 6 * 12, "six ghosts of the cube's 12 edges");
    // The ghost three frames ahead is shifted by that frame's position.
    let frame = h.state().doc.scene.anim.frame + 3.0;
    let shift = h.state().doc.scene.world_matrix_at(id, frame).transform_point3(Vec3::ZERO).x;
    let xs: Vec<f32> = lines.iter().map(|(a, _, _)| a[0]).collect();
    let local = h.state().path_edit.ghost_edges.get(&id).map(|(_, e)| e[0].0.x).unwrap();
    assert!(xs.iter().any(|x| (x - (shift + local)).abs() < 1e-3), "{shift} {local} {xs:?}");
    palette(&mut h, "Show Ghosts");
    assert!(crate::anim_ui::path_lines(h.state()).is_empty());
    assert!(h.state().path_edit.ghost_edges.is_empty(), "the edge cache is dropped with the ghosts");
}
