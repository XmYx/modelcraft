//! Keyboard and accessibility-tree tests of corrective shapes (egui_kittest).

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::{Quat, Vec3};
use modelcraft_engine::scene::point_deform::PointDeformer;
use modelcraft_engine::scene::{ObjectId, ObjectKind, Source};
use modelcraft_engine::{BindMethod, Command, RigCommand};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1200.0))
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

fn driver_cone(h: &Harness<'static, ModelApp>, mesh: ObjectId) -> Option<f32> {
    let scene = &h.state().doc.scene;
    scene.children(mesh).into_iter().find_map(|c| match scene.get(c).map(|o| &o.kind) {
        Some(ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets } }) => targets.first().and_then(|t| t.driver).map(|d| d.cone),
        _ => None,
    })
}

#[test]
fn a_corrective_is_made_from_a_posed_copy_and_tuned_by_keyboard() {
    let mut h = harness();
    h.run();
    let (mesh, elbow) = {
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
        app.doc.scene.edit(joints[1]).unwrap().transform.rotation = Quat::from_rotation_z(1.2);
        (mesh, joints[1])
    };
    h.state_mut().select_only(mesh);
    h.run();
    palette(&mut h, "Copy Posed Mesh for Corrective");
    assert!(h.state().status.contains("Posed copy made"), "{}", h.state().status);
    let copy = h.state().selection[0];
    assert_ne!(copy, mesh);
    // Sculpt the copy a little near the elbow.
    {
        let app = h.state_mut();
        if let ObjectKind::Mesh { source: Source::Mesh { mesh: m }, .. } = &mut app.doc.scene.edit(copy).unwrap().kind {
            let moved: Vec<Vec3> = m.positions().iter().map(|p| *p * 1.2).collect();
            Arc::make_mut(m).set_positions(&moved).unwrap();
        }
    }
    // The copy first, the skinned mesh last; the joint turned most drives it.
    h.state_mut().selection = vec![copy, mesh];
    h.run();
    palette(&mut h, "Add Corrective Shape from Mesh");
    assert!(h.state().status.contains("driven by the pose of Elbow"), "{}", h.state().status);
    assert_eq!(driver_cone(&h, mesh), Some(60.0));
    h.state_mut().select_only(mesh);
    h.run();
    h.get_by_label("Elbow corrective: driven by the pose of Elbow, now 1.00");
    // The cone by number, one undo step.
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Elbow corrective cone in degrees").set_value_accesskit(30.0);
    h.run();
    assert_eq!(driver_cone(&h, mesh), Some(30.0));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    // Turn the elbow back: the shape fades out.
    h.state_mut().doc.scene.edit(elbow).unwrap().transform.rotation = Quat::IDENTITY;
    h.run();
    h.get_by_label("Elbow corrective: driven by the pose of Elbow, now 0.00");
    // Stop driving it with the keyboard.
    h.get_by_role_and_label(Role::Button, "Stop Driving Elbow corrective").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(driver_cone(&h, mesh), None);
    h.get_by_role_and_label(Role::SpinButton, "Shape Elbow corrective");
}
