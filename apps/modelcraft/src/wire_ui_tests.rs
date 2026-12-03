//! kittest tests of the wire, wrinkle and push-sphere deformers: added from the palette, the
//! wire's spline picked and bound by keyboard, numbers typed with one undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::deform::Deformer;
use modelcraft_engine::scene::ObjectKind;

use crate::app::ModelApp;
use crate::args::Cli;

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

#[test]
fn a_wire_is_given_its_spline_and_bound_from_the_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Circle Spline");
    palette(&mut h, "Add Plane");
    palette(&mut h, "Add Wire Deformer");
    h.run();
    let wire = h.state().selection[0];
    assert!(h.get_by_role_and_label(Role::Button, "Bind Wire").accesskit_node().is_disabled(), "no spline yet");
    // Pick the spline: focus the combo, open it, walk to the circle, Enter.
    h.get_by_role_and_label(Role::ComboBox, "Spline").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(matches!(&h.state().doc.scene.get(wire).unwrap().kind, ObjectKind::Deformer { target: Some(_), .. }));
    // Bind with the keyboard.
    h.get_by_role_and_label(Role::Button, "Bind Wire").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(matches!(&h.state().doc.scene.get(wire).unwrap().kind, ObjectKind::Deformer { deformer: Deformer::Wire { rest: Some(_), .. }, .. }));
    h.get_by_role_and_label(Role::Button, "Bind Again");
    h.get_by_role_and_label(Role::SpinButton, "Reach");
}

#[test]
fn wrinkle_and_push_sphere_are_added_and_set_by_number() {
    for (name, field, path) in [("Wrinkle", "Depth", "deformer.depth"), ("Push Sphere", "Radius", "deformer.radius")] {
        let mut h = harness();
        h.run();
        palette(&mut h, "Add Cube");
        palette(&mut h, &format!("Add {name} Deformer"));
        h.run();
        let id = h.state().selection[0];
        let before = h.state().doc.undo.len();
        h.get_by_role_and_label(Role::SpinButton, field).set_value_accesskit(0.3);
        h.run();
        h.run();
        assert_eq!(h.state().doc.undo.len(), before + 1, "{name}");
        assert!(h.state().doc.scene.attr(id, path).is_some_and(|v| (v - 0.3).abs() < 1e-6), "{name}");
    }
}
