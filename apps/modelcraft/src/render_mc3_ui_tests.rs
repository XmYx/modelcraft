//! kittest tests of the render controls added in pass 3 (stream mc3-render), driven by the
//! keyboard and read back through the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::render_view::Device;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    app.render_view.device = Device::Cpu;
    app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
    Harness::builder().with_size(egui::vec2(1500.0, 950.0)).build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// Open Render Settings on one of its categories, by keyboard.
fn settings_category(h: &mut Harness<'static, ModelApp>, category: &str) {
    h.run();
    palette(h, "Render Settings");
    h.run();
    h.get_by_role_and_label(Role::Button, category).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn bounce_limits_by_kind_are_set_by_keyboard_in_one_undo_step_each() {
    let mut h = harness();
    settings_category(&mut h, "Quality");
    assert_eq!(h.state().doc.scene.render.lobe_bounces, [64; 3]);
    let undo = h.state().doc.undo.len();
    for (k, name) in ["Diffuse bounces", "Glossy bounces", "Transmission bounces"].into_iter().enumerate() {
        let field = h.get_by_role_and_label(Role::SpinButton, name);
        assert_eq!(field.accesskit_node().numeric_value(), Some(64.0), "{name}");
        field.focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::SpinButton, name).is_focused());
        // A focused number field takes typed text: select what is there, type, confirm.
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run();
        h.event(egui::Event::Text("2".into()));
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.run();
        assert_eq!(h.state().doc.scene.render.lobe_bounces[k], 2, "{name}");
        assert_eq!(h.state().doc.undo.len(), undo + k + 1, "{name} is one undo step");
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.lobe_bounces, [2, 2, 64]);
}

/// Focus a named number field, type a value and confirm it.
fn type_into(h: &mut Harness<'static, ModelApp>, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, name).is_focused(), "{name}");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(text.into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn a_cameras_lens_and_white_balance_are_set_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Camera");
    let cam = h.state().selection[0];
    let lens = |h: &Harness<'static, ModelApp>| match &h.state().doc.scene.get(cam).unwrap().kind {
        modelcraft_engine::scene::ObjectKind::Camera { camera } => camera.clone(),
        _ => panic!("not a camera"),
    };
    let undo = h.state().doc.undo.len();
    type_into(&mut h, "Aperture blades (0 for round)", "6");
    type_into(&mut h, "Lens distortion", "0.1");
    type_into(&mut h, "White balance (kelvin)", "3200");
    let c = lens(&h);
    assert_eq!((c.blades, c.white_balance), (6, 3200.0));
    assert!((c.distortion - 0.1).abs() < 1e-6);
    assert_eq!(h.state().doc.undo.len(), undo + 3, "one undo step each");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(lens(&h).white_balance, modelcraft_engine::scene::stage::NEUTRAL_KELVIN);
}
