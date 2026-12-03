//! kittest tests of the area-light shapes added in pass 3 (stream mc3-render), driven by the
//! command palette and the keyboard.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::stage::{AreaShape, LightData};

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

fn light(h: &Harness<'static, ModelApp>) -> LightData {
    let id = h.state().selection[0];
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Light { light } => light.clone(),
        _ => panic!("not a light"),
    }
}

#[test]
fn an_area_lights_shape_is_chosen_by_keyboard_and_shows_its_size_fields() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Area Light");
    h.run();
    assert_eq!(light(&h).shape, AreaShape::Rectangle);
    h.get_by_role_and_label(Role::SpinButton, "Width");
    h.get_by_role_and_label(Role::SpinButton, "Height");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::ComboBox, "Shape").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("Sphere").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(light(&h).shape, AreaShape::Sphere);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert!(h.get_by_role_and_label(Role::ComboBox, "Shape").is_focused(), "focus returns to the list");
    // A round shape has one size, across.
    h.get_by_role_and_label(Role::SpinButton, "Diameter");
    assert!(h.query_by_label("Height").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(light(&h).shape, AreaShape::Rectangle);
}
