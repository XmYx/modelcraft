//! kittest tests of the Along Spline and Explode deformers, by keyboard: added from the palette,
//! the spline picked in a combo box, the explosion's strength typed into its field.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::ops::deform::Deformer;
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1000.0))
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

fn press(h: &mut Harness<'static, ModelApp>, k: Key) {
    h.key_press(k);
    h.run();
    h.run();
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn deformer_of(h: &Harness<'static, ModelApp>, id: ObjectId) -> (Deformer, Option<ObjectId>) {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Deformer { deformer, target, .. } => (deformer.clone(), *target),
        k => panic!("not a deformer: {k:?}"),
    }
}

#[test]
fn an_along_spline_deformer_follows_a_spline_chosen_by_keyboard() {
    let mut h = harness();
    h.run();
    let arc = h
        .state_mut()
        .doc
        .execute(Command::Spline(modelcraft_engine::spline::SplineCommand::Add { kind: "arc".into(), parent: None, name: Some("Path".into()) }))
        .unwrap()
        .created[0];
    palette(&mut h, "Add Cylinder");
    let rod = h.state().selection[0];
    palette(&mut h, "Add Along Spline Deformer");
    let d = h.state().selection[0];
    assert!(matches!(deformer_of(&h, d).0, Deformer::AlongSpline { .. }));
    h.get_by_label("Choose the spline to follow.");
    h.get_by_role_and_label(Role::SpinButton, "Start on the spline");
    h.get_by_role_and_label(Role::ComboBox, "Along the spline");
    // Open the spline picker and choose the arc.
    h.get_by_role_and_label(Role::ComboBox, "Spline").focus();
    h.run();
    press(&mut h, Key::Space);
    press(&mut h, Key::ArrowDown);
    for _ in 0..6 {
        if focused_label(&h).as_deref() == Some("Path") {
            break;
        }
        press(&mut h, Key::ArrowDown);
    }
    assert_eq!(focused_label(&h).as_deref(), Some("Path"));
    press(&mut h, Key::Enter);
    assert_eq!(deformer_of(&h, d).1, Some(arc));
    let e = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, rod)
    };
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    // Laid on the half circle of radius 1 around the origin.
    let mean_radius = e.mesh.positions().iter().map(|p| (p.x * p.x + p.y * p.y).sqrt()).sum::<f32>() / e.mesh.vertex_count() as f32;
    assert!((mean_radius - 1.0).abs() < 0.2, "{mean_radius}");
}

#[test]
fn an_explosion_strength_is_typed_and_undone() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Explode Deformer");
    let d = h.state().selection[0];
    h.get_by_label("Breaks the mesh into its faces; runs after the other deformers.");
    // Set Strength to 1 through the field's value (as assistive technology does).
    h.get_by_role_and_label(Role::SpinButton, "Strength").set_value_accesskit(1.0);
    h.run();
    h.run();
    assert!(matches!(deformer_of(&h, d).0, Deformer::Explode { strength, .. } if strength == 1.0));
    let faces = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, cube).mesh.vertex_count()
    };
    assert_eq!(faces, 24, "six faces with four corners each");
    h.get_by_role_and_label(Role::SpinButton, "Spin");
    h.get_by_role_and_label(Role::SpinButton, "Fall");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(deformer_of(&h, d).0, Deformer::Explode { strength, .. } if strength == 0.5));
}
