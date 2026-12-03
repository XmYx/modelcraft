//! kittest tests of the material controls added in pass 3 (stream mc3-render): ready-made
//! materials and the tint light takes inside, driven by the keyboard and the command palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::{MaterialPreset, ObjectId};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let a = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let b = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(a);
    app.selection.push(b);
    let h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    (h, a, b)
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
fn a_material_preset_from_the_palette_sets_every_selected_object_in_one_undo_step() {
    let (mut h, a, b) = harness();
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Material Preset: Water");
    h.run();
    let water = MaterialPreset::Water.material();
    for id in [a, b] {
        assert_eq!(h.state().doc.scene.get(id).unwrap().material, water);
    }
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step for the whole selection");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    for id in [a, b] {
        assert_ne!(h.state().doc.scene.get(id).unwrap().material, water);
    }
}

#[test]
fn the_tint_distance_is_named_and_set_by_keyboard() {
    let (mut h, a, _) = harness();
    h.state_mut().select_only(a);
    h.run();
    let section = h.get_by_label("Material");
    section.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let roles: Vec<Role> = h.get_all_by_label("Tint colour").map(|n| n.accesskit_node().role()).collect();
    assert!(roles.contains(&Role::ColorWell), "the tint colour picker is named Tint colour: {roles:?}");
    let field = h.get_by_role_and_label(Role::SpinButton, "Tint distance");
    assert_eq!(field.accesskit_node().numeric_value(), Some(0.0));
    field.focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, "Tint distance").is_focused());
    h.key_press(Key::ArrowUp);
    h.run();
    h.run();
    let d = h.state().doc.scene.get(a).unwrap().material.transmission_depth;
    assert!(d > 0.0, "the arrow key raised the distance: {d}");
}
