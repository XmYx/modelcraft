//! Looking through a camera object: the view takes the camera's roll and its near and far planes,
//! and moving the view by keyboard moves the camera without levelling it (`stage_ui`).

use egui::Key;
use egui_kittest::kittest::Queryable;
use glam::{Quat, Vec3};
use modelcraft_engine::scene::{ObjectKind, Transform};
use modelcraft_engine::{Command, StageCommand};

use crate::ui_tests::{harness, palette};

#[test]
fn a_rolled_camera_is_looked_through_with_its_roll_and_clip_planes_and_keeps_its_roll() {
    let mut h = harness();
    h.run();
    let roll = 0.4_f32;
    let transform = Transform { translation: Vec3::new(0.0, 1.0, 6.0), rotation: Quat::from_rotation_z(roll), scale: Vec3::ONE };
    assert!(h.state_mut().run(Command::Stage(StageCommand::AddCamera { name: Some("Tilted".into()), parent: None, transform: Some(transform) })));
    let id = h.state().selection[0];
    let mut data = match h.state().doc.scene.get(id).map(|o| o.kind.clone()) {
        Some(ObjectKind::Camera { camera }) => camera,
        other => panic!("a camera: {other:?}"),
    };
    data.near = 0.5;
    data.far = 30.0;
    assert!(h.state_mut().run(Command::Stage(StageCommand::SetCamera { id, camera: data })));
    h.run();
    palette(&mut h, "Look Through Selected Camera");
    h.run();
    let cam = h.state().views[h.state().active_view.min(3)].camera;
    assert!((cam.roll - roll).abs() < 1e-3, "the view is rolled like the camera: {}", cam.roll);
    assert_eq!(cam.near_far(), (0.5, 30.0), "the view clips where the camera does");
    // Orbit the view by keyboard: the camera object follows, still rolled.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press(Key::ArrowLeft);
    h.run();
    h.run();
    let o = h.state().doc.scene.get(id).map(|o| o.transform).unwrap_or_default();
    assert!(o.translation.distance(Vec3::new(0.0, 1.0, 6.0)) > 1e-3, "the camera moved with the view");
    let (p, _) = h.state().doc.scene.camera_view(id).expect("still a camera");
    let right = p.forward.cross(Vec3::Y).normalize();
    let level = right.cross(p.forward);
    let turned = level.cross(p.up).dot(p.forward).atan2(level.dot(p.up)).abs();
    assert!((turned - roll).abs() < 1e-2, "orbiting kept the camera's roll: {turned}");
}
