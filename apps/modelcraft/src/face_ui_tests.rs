//! Keyboard and accessibility-tree tests of the facial rigging tools (egui_kittest).

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind, Source};
use modelcraft_engine::{Command, RigCommand};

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

fn named(h: &Harness<'static, ModelApp>, name: &str) -> Option<ObjectId> {
    h.state().doc.scene.objects().iter().find(|o| o.name == name).map(|o| o.id)
}

#[test]
fn a_face_rig_and_shape_sliders_come_from_the_palette() {
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    for _ in 0..2 {
        h.key_press(Key::J);
        h.run();
    }
    // The selected joint is the head.
    palette(&mut h, "Add Face Rig to Head Joint");
    assert!(h.state().status.contains("Face rig added"), "{}", h.state().status);
    for n in ["Jaw", "Eye_L", "Eye_R", "Eyes target", "Jaw control"] {
        assert!(named(&h, n).is_some(), "{n}");
    }
    h.get_by_role_and_label(Role::TreeItem, "Eyes target");
    // Sliders for a mesh with a blend shape.
    palette(&mut h, "Add Cube");
    let face = h.state().selection[0];
    {
        let app = h.state_mut();
        let mut m = app.doc.eval.evaluate(&app.doc.scene, face).mesh.as_ref().clone();
        let mut pts = m.positions().to_vec();
        pts[0] += glam::Vec3::Y;
        m.set_positions(&pts).unwrap();
        let shape = app.doc.scene.add("Smile", ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(m) }, steps: Vec::new() }, None).unwrap();
        assert!(app.run(Command::Rig(RigCommand::AddShape { mesh: face, from: shape, name: Some("Smile".into()), target: None, at: 1.0 })));
        app.select_only(face);
    }
    h.run();
    palette(&mut h, "Add Sliders for Blend Shapes");
    assert!(h.state().status.contains("Sliders added"), "{}", h.state().status);
    assert!(named(&h, "Smile knob").is_some());
    // Without a mesh selected the action says what to select and changes nothing.
    h.state_mut().selection.clear();
    let n = h.state().doc.scene.len();
    palette(&mut h, "Add Sliders for Blend Shapes");
    assert!(h.state().status.contains("Select a mesh with blend shapes"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.len(), n);
}
