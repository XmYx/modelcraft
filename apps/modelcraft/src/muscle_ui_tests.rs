//! Keyboard and accessibility-tree tests of muscles (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::point_deform::PointDeformer;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, RigCommand};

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

fn muscle(h: &Harness<'static, ModelApp>) -> Option<(ObjectId, modelcraft_engine::scene::muscle::Muscle)> {
    h.state().doc.scene.objects().iter().find_map(|o| match &o.kind {
        ObjectKind::PointDeformer { deformer: PointDeformer::Muscle { muscle } } => Some((o.id, *muscle)),
        _ => None,
    })
}

#[test]
fn a_muscle_is_added_from_the_palette_and_tuned_by_keyboard() {
    let mut h = harness();
    h.run();
    let (mesh, origin, insertion) = {
        let app = h.state_mut();
        app.run(Command::AddPrimitive { kind: "cylinder".into(), name: Some("Arm".into()), parent: None });
        let mesh = app.selection[0];
        app.run(Command::Rig(RigCommand::AddJoint { parent: None, position: Some([0.0, -1.0, 0.0]), name: Some("Shoulder".into()) }));
        let a = app.selection[0];
        app.run(Command::Rig(RigCommand::AddJoint { parent: Some(a), position: Some([0.0, 1.0, 0.0]), name: Some("Elbow".into()) }));
        let b = app.selection[0];
        (mesh, a, b)
    };
    h.state_mut().selection = vec![origin, insertion, mesh];
    h.run();
    palette(&mut h, "Add Muscle Between Selected");
    assert!(h.state().status.contains("Muscle added"), "{}", h.state().status);
    let (id, m) = muscle(&h).expect("a muscle");
    assert_eq!((m.origin, m.insertion), (origin, insertion));
    assert!((m.rest_length - 2.0).abs() < 1e-4);
    // Its Properties: the summary, numbers and the rest button.
    h.state_mut().select_only(id);
    h.run();
    h.get_by_label("From Shoulder to Elbow, now 100% of its rest length");
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Muscle thickness").set_value_accesskit(0.4);
    h.run();
    assert!((muscle(&h).unwrap().1.radius - 0.4).abs() < 1e-5);
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    h.state_mut().doc.scene.edit(insertion).unwrap().transform.translation.y = 1.0;
    h.run();
    h.get_by_role_and_label(Role::Button, "Use Current Length as Rest").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!((muscle(&h).unwrap().1.rest_length - 1.0).abs() < 1e-4);
    assert!(!crate::deform_ui::lattice_lines(h.state()).is_empty(), "the muscle is drawn");
    // Without two ends selected the action says what to select.
    h.state_mut().select_only(mesh);
    palette(&mut h, "Add Muscle Between Selected");
    assert!(h.state().status.contains("Select the muscle's origin"), "{}", h.state().status);
}
