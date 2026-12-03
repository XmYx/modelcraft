//! The rig and animation entries of the object menu, reached by keyboard (Shift+F10 on the
//! view): they appear only for selections they apply to and run the same actions as the palette.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::{AnimCommand, Command};

use crate::actions::Action;
use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::rig_ui::RigAction;
use crate::ui_tests::{harness, palette};

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn open_menu(h: &mut Harness<'static, ModelApp>) {
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
}

/// Press Down until the focused entry starts with `label`; `false` when the menu has no such entry.
fn down_to(h: &mut Harness<'static, ModelApp>, label: &str) -> bool {
    for _ in 0..60 {
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            return true;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    false
}

#[test]
fn a_joint_menu_has_the_rig_tools_and_runs_them() {
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    for _ in 0..3 {
        h.key_press(Key::J);
        h.run();
    }
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddSplineIk).label()), "spline IK is offered for a joint");
    // Add IK from the menu: it makes a goal and an IK constraint.
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddIk).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.constraints.list().len(), 1, "IK added from the menu");
}

#[test]
fn a_cube_menu_keys_it_and_offers_ghosts_only_once_it_moves() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Anim(AnimAction::Ghosts).label()), "a still cube has no ghosts entry");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Rig(RigAction::AddIk).label()), "no joint tools for a cube");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::KeyTransform).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.curve(id, "translate.x").is_some(), "keyed from the menu");
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(10.0), value: Some(2.0) })));
    assert_eq!(h.state().selection, vec![id], "the menu closed and kept the selection");
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::Ghosts).label()), "a moving cube has ghosts");
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().anim.ghosts);
    assert!(matches!(h.state().doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })));
}

/// An arm of three joints with a skinned cylinder over them, the elbow bent; the cylinder is
/// selected.
fn skinned_arm(h: &mut Harness<'static, ModelApp>) -> (modelcraft_engine::scene::ObjectId, Vec<modelcraft_engine::scene::ObjectId>) {
    use modelcraft_engine::{BindMethod, RigCommand};
    let app = h.state_mut();
    app.run(Command::AddPrimitive { kind: "cylinder".into(), name: Some("Arm".into()), parent: None });
    let mesh = app.selection[0];
    let mut joints = Vec::new();
    for (y, name) in [(-2.0, "Shoulder"), (0.0, "Elbow"), (2.0, "Wrist")] {
        let parent = joints.last().copied();
        app.run(Command::Rig(RigCommand::AddJoint { parent, position: Some([0.0, y, 0.0]), name: Some(name.into()) }));
        joints.push(app.selection[0]);
    }
    app.run(Command::Rig(RigCommand::BindSkin { mesh, joints: joints.clone(), method: BindMethod::Distance, influences: 2, dual_quaternion: false }));
    if let Some(o) = app.doc.scene.edit(joints[1]) {
        o.transform.rotation = glam::Quat::from_rotation_z(1.2);
    }
    app.select_only(mesh);
    (mesh, joints)
}

#[test]
fn a_skinned_mesh_menu_makes_a_posed_copy_then_a_corrective_and_a_muscle() {
    let mut h = harness();
    h.run();
    let (mesh, joints) = skinned_arm(&mut h);
    h.run();
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Rig(RigAction::AddCorrective).label()), "no corrective before there is a copy");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::PosedCopy).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().status.contains("Posed copy made"), "{}", h.state().status);
    let copy = h.state().selection[0];
    assert_ne!(copy, mesh);
    // The sculpted copy, then the skinned mesh: the menu offers the corrective.
    h.state_mut().selection = vec![copy, mesh];
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddCorrective).label()), "a copy and the skinned mesh offer the corrective");
    h.key_press(Key::Escape);
    h.run();
    // Two joints, then the mesh: a muscle between them.
    h.state_mut().selection = vec![joints[0], joints[2], mesh];
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddMuscle).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().status.contains("Muscle added"), "{}", h.state().status);
}

#[test]
fn a_moving_mesh_menu_edits_its_path_and_makes_a_clip_and_a_camera_menu_opens_the_sequencer() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for (frame, x) in [(0.0, 0.0), (10.0, 2.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(x) })));
    }
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::ExportPointCache).label()), "a moving mesh can be cached");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::EditMotionPath).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().path_edit.open, "the Motion Path window opened from the menu");
    h.state_mut().select_only(id);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::MakeClip).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.anim.clips.clips.len(), 1, "a clip made from the menu");
    // A camera's menu opens the Camera Sequencer.
    palette(&mut h, "Add Camera");
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::CameraSequencer).label()), "a camera offers the sequencer");
}

#[test]
fn the_time_bar_menu_switches_cached_playback() {
    use egui::accesskit::Role;
    let mut h = harness();
    h.run();
    h.get_by_role_and_label(Role::Slider, "Frame slider").focus();
    h.run();
    h.key_press(Key::Menu);
    h.run();
    h.run();
    assert!(!h.state().anim.cached);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::CachedPlayback).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().anim.cached, "cached playback switched on from the time bar's menu");
}

#[test]
fn a_joint_menu_adds_a_face_rig_and_controls_and_a_set_member_keys_its_set() {
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    for _ in 0..2 {
        h.key_press(Key::J);
        h.run();
    }
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddControl).label()), "a joint offers a control");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddFaceRig).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().status.contains("Face rig added"), "{}", h.state().status);
    // The jaw control belongs to the face's set: its menu keys the set.
    let ctl = h.state().doc.scene.objects().iter().find(|o| o.name == "Jaw control").map(|o| o.id).unwrap();
    h.state_mut().select_only(ctl);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::KeyCharacterSet).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let keyed = modelcraft_engine::scene::anim::TRANSFORM_PATHS.iter().any(|p| h.state().doc.scene.anim.curve(ctl, p).is_some());
    assert!(keyed, "the set was keyed: {}", h.state().status);
    // Two objects offer a new set.
    let target = h.state().doc.scene.objects().iter().find(|o| o.name == "Eyes target").map(|o| o.id).unwrap();
    h.state_mut().selection = vec![target, ctl];
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::MakeCharacterSet).label()));
}

#[test]
fn a_mesh_with_blend_shapes_offers_sliders() {
    use modelcraft_engine::RigCommand;
    use modelcraft_engine::scene::Source;
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let face = h.state().selection[0];
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Rig(RigAction::AddShapeSliders).label()), "no sliders without shapes");
    h.key_press(Key::Escape);
    h.run();
    {
        let app = h.state_mut();
        let mut m = app.doc.eval.evaluate(&app.doc.scene, face).mesh.as_ref().clone();
        let mut pts = m.positions().to_vec();
        pts[0] += glam::Vec3::Y;
        m.set_positions(&pts).unwrap();
        let shape = app.doc.scene.add("Smile", ObjectKind::Mesh { source: Source::Mesh { mesh: std::sync::Arc::new(m) }, steps: Vec::new() }, None).unwrap();
        assert!(app.run(Command::Rig(RigCommand::AddShape { mesh: face, from: shape, name: Some("Smile".into()), target: None, at: 1.0 })));
        app.select_only(face);
    }
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddShapeSliders).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().status.contains("Sliders added"), "{}", h.state().status);
}
