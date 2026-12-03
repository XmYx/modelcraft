//! kittest tests of editing a lattice's control points in the viewport: the tool switched on from
//! the palette and the Properties button, points picked by a ray (Shift adds), and a move of the
//! picked points as one undo step.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::Vec3;
use modelcraft_engine::scene::pick::Ray;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::lattice_pick_ui::{move_picked, pick, point_at, world_points};

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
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

fn top(h: &mut Harness<'static, ModelApp>, id: modelcraft_engine::scene::ObjectId) -> f32 {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh.positions().iter().map(|p| p.y).fold(f32::MIN, f32::max)
}

#[test]
fn lattice_points_are_picked_by_ray_and_moved_as_one_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let mesh = h.state().selection[0];
    let high = top(&mut h, mesh);
    palette(&mut h, "Add Lattice");
    let lattice = h.state().selection[0];
    palette(&mut h, "Edit Lattice Points");
    assert_eq!(h.state().lattice_edit.as_ref().map(|e| e.id), Some(lattice));
    h.run();
    h.get_by_role_and_label(Role::Button, "Stop Editing Points");
    // A ray straight down at the top corner control point (index 26) picks it.
    let pts = world_points(h.state(), lattice).expect("a lattice");
    let corner = pts[26];
    let down = |p: Vec3| Ray { origin: p + Vec3::Y * 10.0, dir: Vec3::NEG_Y };
    // Straight down, the top point is nearer than the ones under it.
    assert_eq!(point_at(h.state(), lattice, &down(corner)), Some(26));
    assert_eq!(point_at(h.state(), lattice, &down(corner + Vec3::X * 5.0)), None, "nothing there");
    // Shift adds a second top point; picking again without Shift keeps only it.
    let other = pts[24];
    let mut edit = h.state().lattice_edit.clone().unwrap();
    pick(&mut edit, 26, false);
    pick(&mut edit, point_at(h.state(), lattice, &down(other)).unwrap(), true);
    assert_eq!(edit.picked, vec![26, 24]);
    pick(&mut edit, 24, true);
    assert_eq!(edit.picked, vec![26]);
    // Moving the picked point up is one step and lifts the mesh's top.
    let steps = h.state().doc.undo.len();
    assert!(move_picked(h.state_mut(), lattice, &[26, 24], Vec3::Y));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    assert!(top(&mut h, mesh) > high + 0.05);
    let moved = world_points(h.state(), lattice).unwrap();
    assert!((moved[26] - corner - Vec3::Y).length() < 1e-4);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!((top(&mut h, mesh) - high).abs() < 1e-5);
    // The palette action switches it off again.
    palette(&mut h, "Edit Lattice Points");
    assert!(h.state().lattice_edit.is_none());
}

#[test]
fn the_tool_needs_a_lattice_and_toggles_from_properties() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Edit Lattice Points");
    assert!(h.state().lattice_edit.is_none());
    assert_eq!(h.state().status, "Select a lattice to edit its points in the viewport");
    palette(&mut h, "Add Lattice");
    h.run();
    h.get_by_role_and_label(Role::Button, "Edit Lattice Points").click();
    h.run();
    assert!(h.state().lattice_edit.is_some());
    h.get_by_role_and_label(Role::Button, "Stop Editing Points").click();
    h.run();
    assert!(h.state().lattice_edit.is_none());
}
