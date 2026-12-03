//! kittest test of a deformer's point weights: set from Properties by keyboard, the brush
//! switched on and off from the palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1100.0))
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

fn press(h: &mut Harness<'static, ModelApp>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn points(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> Vec<glam::Vec3> {
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).mesh.positions().to_vec()
}

#[test]
fn weights_are_set_by_keyboard_and_the_brush_toggles_from_the_palette() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cylinder");
    let rod = h.state().selection[0];
    let rest = points(&mut h, rod);
    palette(&mut h, "Add Twist Deformer");
    let twist = h.state().selection[0];
    let full = points(&mut h, rod);
    assert_ne!(rest, full);
    // Open the section, set the weight to 0 and fill.
    h.get_by_label("Point weights").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label("Every point takes the full move.");
    assert!(h.get_by_role_and_label(Role::Button, "Invert").accesskit_node().is_disabled(), "nothing to invert yet");
    h.get_by_role_and_label(Role::SpinButton, "Weight").set_value_accesskit(0.0);
    h.run();
    let steps = h.state().doc.undo.len();
    press(&mut h, "Fill");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert_eq!(points(&mut h, rod), rest, "weight 0 everywhere: the twist moves nothing");
    let count = rest.len();
    h.get_by_label(&format!("Weights painted for {count} points."));
    // Invert gives full weight back.
    press(&mut h, "Invert");
    for (p, f) in points(&mut h, rod).iter().zip(&full) {
        assert!((*p - *f).length() < 1e-5, "{p} vs {f}");
    }
    // The brush: on from the palette (the deformer is selected), its settings appear, off again.
    h.state_mut().selection = vec![twist];
    palette(&mut h, "Paint Deformer Weights");
    assert!(h.state().deform_brush.is_some());
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Brush radius");
    h.get_by_role_and_label(Role::Button, "Stop Painting");
    palette(&mut h, "Paint Deformer Weights");
    assert!(h.state().deform_brush.is_none());
    // Clear, then undo restores the map.
    press(&mut h, "Clear");
    assert!(matches!(&h.state().doc.scene.get(twist).unwrap().kind, ObjectKind::Deformer { weights: None, .. }));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(&h.state().doc.scene.get(twist).unwrap().kind, ObjectKind::Deformer { weights: Some(_), .. }));
}
