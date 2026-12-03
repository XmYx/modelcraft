//! Copy Skin Weights to Selected from the keyboard (egui_kittest).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{BindMethod, Command, RigCommand};

use crate::app::ModelApp;
use crate::args::Cli;

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

/// A cube bound to a joint and an unbound sphere.
fn harness() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let j = app.doc.execute(Command::Rig(RigCommand::AddJoint { parent: None, position: None, name: Some("Root".into()) })).unwrap().created[0];
    let body = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Body".into()), parent: None }).unwrap().created[0];
    app.doc
        .execute(Command::Rig(RigCommand::BindSkin { mesh: body, joints: vec![j], method: BindMethod::Distance, influences: 4, dual_quaternion: false }))
        .unwrap();
    let shirt = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Shirt".into()), parent: None }).unwrap().created[0];
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    (h, body, shirt)
}

#[test]
fn the_palette_copies_weights_from_the_first_selected_to_the_active_mesh() {
    let (mut h, body, shirt) = harness();
    h.state_mut().select_only(body);
    h.state_mut().selection.push(shirt);
    h.run();
    palette(&mut h, "Copy Skin Weights to Selected");
    assert!(h.state().status.contains("Weights copied"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.skins_of(shirt).len(), 1);
    // Undo by keyboard takes the new skin away.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(h.state().doc.scene.skins_of(shirt).is_empty());
}

#[test]
fn without_a_bound_mesh_it_says_what_to_select() {
    let (mut h, _, shirt) = harness();
    h.state_mut().select_only(shirt);
    h.run();
    palette(&mut h, "Copy Skin Weights to Selected");
    assert!(h.state().status.contains("Select the bound mesh"), "{}", h.state().status);
    assert!(h.state().doc.scene.skins_of(shirt).is_empty());
}
