//! UI tests for the plane tools while sculpting: Split at Plane, a plane at any angle (typed or
//! facing the view) and the Clip, Trim and Split Line tools drawn in the viewport.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::StepOp;

use crate::app::ModelApp;
use crate::sculpt_groups_ui::RegionTool;
use crate::ui_tests::{harness, palette};

fn sculpting(shape: &str) -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, shape);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    h
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run();
    h.get_by_role_and_label(role, label).click();
    h.run();
}

fn steps(h: &Harness<'static, ModelApp>) -> Vec<StepOp> {
    let id = h.state().doc.sculpt.as_ref().expect("still sculpting").id;
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn patches(h: &mut Harness<'static, ModelApp>) -> usize {
    let app = h.state_mut();
    let id = app.doc.sculpt.as_ref().unwrap().id;
    let doc = &mut app.doc;
    let m = doc.eval.evaluate(&doc.scene, id).mesh;
    (0..m.face_count() as u32).map(|f| m.patch(f)).collect::<std::collections::BTreeSet<_>>().len()
}

fn drag(h: &mut Harness<'static, ModelApp>, from: egui::Pos2, to: egui::Pos2, modifiers: Modifiers) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(button(from, true));
    h.step();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(from.lerp(to, k as f32 / 8.0)));
        h.step();
    }
    h.event(button(to, false));
    h.step();
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run();
}

#[test]
fn split_at_a_typed_plane_keeps_both_sides_and_undoes_in_one_step() {
    let mut h = sculpting("Add Quad sphere");
    let before = patches(&mut h);
    let faces = h.state().doc.sculpt.as_ref().unwrap().mesh.triangle_count();
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run();
    h.run();
    assert!(h.get_by_role_and_label(Role::RadioButton, "X axis of the plane").is_focused(), "the dialog takes the focus");
    // A slanted plane: the typed normal (1, 1, 0) through the middle.
    press(&mut h, Role::RadioButton, "Custom axis of the plane");
    for (axis, v) in [("Normal X", 1.0), ("Normal Y", 1.0), ("Normal Z", 0.0)] {
        h.get_by_label(axis).set_value_accesskit(v);
    }
    // Off the middle, so the plane does not run along the quads' own diagonals.
    h.get_by_label("Offset of the plane").set_value_accesskit(0.13);
    h.run();
    press(&mut h, Role::Button, "Split at Plane");
    assert!(h.state().sculpt_groups.plane.is_none());
    let ops = steps(&h);
    let split = ops.iter().find_map(|o| match o {
        StepOp::SplitPlane { normal, apart, .. } => Some((*normal, *apart)),
        _ => None,
    });
    let (normal, apart) = split.expect("a split step");
    assert!(!apart);
    assert!((normal.normalize() - glam::Vec3::new(1.0, 1.0, 0.0).normalize()).length() < 1e-4, "{normal}");
    assert!(h.state().status.starts_with("Split by plane:"), "{}", h.state().status);
    assert!(patches(&mut h) > before, "the far side has patches of its own");
    assert!(h.state().doc.sculpt.as_ref().unwrap().mesh.triangle_count() > faces, "the cut split faces");
    // One undo takes the split back, by the keyboard.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!steps(&h).iter().any(|o| matches!(o, StepOp::SplitPlane { .. })));
    // Apart: two shells.
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run();
    press(&mut h, Role::RadioButton, "Z axis of the plane");
    press(&mut h, Role::CheckBox, "Split: keep the sides apart");
    press(&mut h, Role::Button, "Split at Plane");
    assert!(steps(&h).iter().any(|o| matches!(o, StepOp::SplitPlane { apart: true, cap: true, .. })));
    // A plane that misses says so and changes nothing.
    let n = steps(&h).len();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run();
    h.get_by_label("Offset of the plane").set_value_accesskit(50.0);
    h.run();
    press(&mut h, Role::Button, "Split at Plane");
    assert_eq!(steps(&h).len(), n);
    assert!(h.state().status.contains("does not cross"), "{}", h.state().status);
}

#[test]
fn a_custom_normal_without_a_length_is_refused_and_the_dialog_stays() {
    let mut h = sculpting("Add Quad sphere");
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run();
    press(&mut h, Role::RadioButton, "Custom axis of the plane");
    for axis in ["Normal X", "Normal Y", "Normal Z"] {
        h.get_by_label(axis).set_value_accesskit(0.0);
    }
    h.run();
    let n = steps(&h).len();
    press(&mut h, Role::Button, "Trim at Plane");
    assert_eq!(steps(&h).len(), n);
    assert!(h.state().sculpt_groups.plane.is_some());
    assert_eq!(h.state().status, "The normal needs a length");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().sculpt_groups.plane.is_none());
}

#[test]
fn the_view_plane_clips_the_side_facing_the_viewer() {
    let mut h = sculpting("Add Quad sphere");
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    h.run();
    press(&mut h, Role::RadioButton, "View axis of the plane");
    press(&mut h, Role::Button, "Clip to Plane");
    let app = h.state();
    let back = app.views[app.active_view].camera.back();
    let s = app.doc.sculpt.as_ref().unwrap();
    let inv = app.doc.scene.world_matrix(s.id).inverse();
    let n = inv.transform_vector3(back).normalize();
    assert!(s.mesh.positions.iter().all(|p| p.dot(n) <= 1e-4), "everything toward the viewer moved onto the plane");
    assert_eq!(app.status, "Clip to plane");
}

#[test]
fn line_tools_clip_trim_and_split_along_a_drawn_line() {
    let mut h = sculpting("Add Quad sphere");
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    // The tools are commands: the palette picks them.
    palette(&mut h, "Split Line Tool");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::SplitLine);
    assert!(h.get_by_role_and_label(Role::RadioButton, "Split Line").accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
    // A click without a drag does nothing.
    let n = steps(&h).len();
    drag(&mut h, c, c + egui::vec2(1.0, 0.0), Modifiers::NONE);
    assert_eq!(steps(&h).len(), n);
    // A vertical line up the middle splits the object in two sides, joined.
    let before = patches(&mut h);
    drag(&mut h, c + egui::vec2(0.0, 200.0), c - egui::vec2(0.0, 200.0), Modifiers::NONE);
    assert!(steps(&h).iter().any(|o| matches!(o, StepOp::SplitPlane { apart: false, .. })), "{:?}", h.state().status);
    assert!(patches(&mut h) > before);
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    // Trim Line going up cuts away the right side of the view; with Ctrl the left.
    palette(&mut h, "Trim Line Tool");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::TrimLine);
    let right_of_view = |h: &Harness<'static, ModelApp>| {
        let app = h.state();
        let cam = app.views[app.active_view].camera;
        let rect = h.get_by_label_contains("Viewport, Perspective").rect();
        let s = app.doc.sculpt.as_ref().unwrap();
        let w = app.doc.scene.world_matrix(s.id);
        s.mesh.positions.iter().filter(|p| cam.project(w.transform_point3(**p), rect.aspect_ratio()).is_some_and(|q| q.x > 0.05)).count()
    };
    assert!(right_of_view(&h) > 0);
    drag(&mut h, c + egui::vec2(0.0, 200.0), c - egui::vec2(0.0, 200.0), Modifiers::NONE);
    assert!(steps(&h).iter().any(|o| matches!(o, StepOp::TrimPlane { .. })));
    assert_eq!(right_of_view(&h), 0, "the right side is gone");
    // Clip Line with Ctrl flattens the left side instead.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    palette(&mut h, "Clip Line Tool");
    let undo = h.state().doc.undo.len();
    drag(&mut h, c + egui::vec2(0.0, 200.0), c - egui::vec2(0.0, 200.0), Modifiers::COMMAND);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert_eq!(h.state().status, "Clip to plane");
    assert!(right_of_view(&h) > 0, "the right side stays");
}
