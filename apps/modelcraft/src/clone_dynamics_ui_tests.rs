//! kittest test of dynamics on clones: a Dynamics clone modifier added from the palette, its
//! settings named, simulated from its Properties button and from the palette, cleared again.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::clone::Mode;
use modelcraft_engine::scene::ObjectKind;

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

fn baked(h: &Harness<'static, ModelApp>, m: modelcraft_engine::scene::ObjectId) -> bool {
    matches!(&h.state().doc.scene.get(m).unwrap().kind, ObjectKind::CloneModifier { modifier, .. } if matches!(&modifier.mode, Mode::Dynamics { baked: Some(_), .. }))
}

#[test]
fn clones_are_simulated_from_the_modifier_and_cleared_again() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Grid Clones");
    palette(&mut h, "Add Dynamics Clone Modifier");
    let m = h.state().selection[0];
    {
        let s = h.state_mut();
        s.doc.scene.anim.time.start = 0.0;
        s.doc.scene.anim.time.end = 12.0;
    }
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Floor");
    h.get_by_role_and_label(Role::SpinButton, "Floor height");
    h.get_by_role_and_label(Role::SpinButton, "Bounce");
    h.get_by_role_and_label(Role::SpinButton, "Friction");
    h.get_by_label_contains("Not simulated yet");
    h.get_by_role_and_label(Role::Button, "Simulate Clones").click();
    h.run();
    h.run();
    assert!(baked(&h, m));
    h.get_by_label_contains("Simulated: 16 clones");
    h.get_by_role_and_label(Role::Button, "Clear Simulation").click();
    h.run();
    h.run();
    assert!(!baked(&h, m));
    // The palette does the same with the generator selected.
    let g = h.state().doc.scene.get(m).unwrap().parent.unwrap();
    h.state_mut().select_only(g);
    palette(&mut h, "Simulate Clones");
    assert!(baked(&h, m));
}
