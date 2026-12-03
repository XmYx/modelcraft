//! kittest tests of the wind, melt and inflate deformers: added from the palette, their numbers
//! typed with one undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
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
fn wind_melt_and_inflate_are_added_from_the_palette_and_set_by_number() {
    for (name, fields) in
        [("Wind", &["Amplitude", "Wavelength", "Speed", "Flutter"][..]), ("Melt", &["Amount", "Spread", "Seed"][..]), ("Inflate", &["Amount"][..])]
    {
        let mut h = harness();
        h.run();
        palette(&mut h, "Add Cube");
        palette(&mut h, &format!("Add {name} Deformer"));
        h.run();
        let id = h.state().selection[0];
        assert!(matches!(h.state().doc.scene.get(id).unwrap().kind, ObjectKind::Deformer { .. }), "{name}");
        h.get_by_role_and_label(Role::TreeItem, name);
        for f in fields {
            h.get_by_role_and_label(Role::SpinButton, f);
        }
        let before = h.state().doc.undo.len();
        h.get_by_role_and_label(Role::SpinButton, fields[0]).set_value_accesskit(0.3);
        h.run();
        h.run();
        assert_eq!(h.state().doc.undo.len(), before + 1, "{name}");
        let path = if name == "Wind" { "deformer.amplitude" } else { "deformer.amount" };
        assert!(h.state().doc.scene.attr(id, path).is_some_and(|v| (v - 0.3).abs() < 1e-6), "{name}");
    }
}
