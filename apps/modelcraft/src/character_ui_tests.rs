//! Keyboard and accessibility-tree tests of controls and character sets (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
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

/// Press Enter on the button named `name`.
fn press(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn controls_and_a_character_set_are_made_and_keyed_by_keyboard() {
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    let mut joints: Vec<ObjectId> = Vec::new();
    for _ in 0..3 {
        h.key_press(Key::J);
        h.run();
        joints.push(h.state().selection[0]);
    }
    h.state_mut().selection = joints.clone();
    palette(&mut h, "Add Control to Joint");
    assert!(h.state().status.contains("3 controls added"), "{}", h.state().status);
    let controls = h.state().selection.clone();
    assert_eq!(controls.len(), 3);
    assert!(controls.iter().all(|c| matches!(h.state().doc.scene.get(*c).map(|o| &o.kind), Some(ObjectKind::Spline { .. }))));
    assert_eq!(h.state().doc.scene.constraints.list().len(), 3, "each joint follows its control");
    // The window takes focus on its name field: type a name and press Enter.
    palette(&mut h, "Character Sets");
    assert!(h.state().characters.open);
    h.event(egui::Event::Text("Hero".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.scene.character_sets.len(), 1);
    assert_eq!(h.state().doc.scene.character_sets[0].name, "Hero");
    h.get_by_label("3 objects, 27 attributes");
    // Key it from its row: every control gets a key at the current frame.
    press(&mut h, "Key Hero");
    for c in &controls {
        assert!(h.state().doc.scene.anim.curve(*c, "rotate.z").is_some(), "control {} keyed", c.0);
    }
    // Select it from its row, then key it again from the palette with the selection.
    h.state_mut().selection.clear();
    press(&mut h, "Select Hero");
    assert_eq!(h.state().selection, controls);
    palette(&mut h, "Key Character Set");
    assert!(h.state().status.contains("Character set Hero keyed"), "{}", h.state().status);
    // Remove, then undo brings it back.
    press(&mut h, "Remove Hero");
    assert!(h.state().doc.scene.character_sets.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.character_sets.len(), 1);
    // Escape closes the window while it has focus.
    h.get_by_role_and_label(Role::TextInput, "Set name").focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().characters.open);
}
