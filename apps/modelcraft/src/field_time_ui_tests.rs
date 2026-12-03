//! kittest tests of a falloff field's time mode: picked from the keyboard, its numbers typed, one
//! undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::field::TimeMode;
use modelcraft_engine::scene::{Field, ObjectKind};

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

fn selected_field(h: &Harness<'static, ModelApp>) -> Field {
    let id = h.state().selection[0];
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Field { field } => field.clone(),
        k => panic!("not a field: {k:?}"),
    }
}

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Focus the combo, Space opens it, Arrow Down enters the list, Tab walks to `option`, Enter picks.
fn pick(h: &mut Harness<'static, ModelApp>, combo: &str, options: &[&str], option: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(focused_label(h).as_deref(), Some(options[0]));
    let at = options.iter().position(|o| *o == option).expect("option");
    for next in &options[1..=at] {
        h.key_press(Key::Tab);
        h.run();
        assert_eq!(focused_label(h).as_deref(), Some(*next));
    }
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.get_by_role_and_label(Role::ComboBox, combo).is_focused(), "focus returns to the combo");
}

/// Set the selected field's time mode by command (one undo step), as the combo does.
fn set_time(h: &mut Harness<'static, ModelApp>, time: TimeMode) {
    let id = h.state().selection[0];
    let field = Field { time, ..selected_field(h) };
    h.state_mut().run(modelcraft_engine::Command::SetField { id, field });
    h.run();
    h.run();
}

#[test]
fn a_fields_time_mode_is_picked_by_keyboard_and_its_numbers_typed() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Twist Deformer");
    palette(&mut h, "Add Sphere Falloff Field");
    h.run();
    assert_eq!(selected_field(&h).time, TimeMode::Now);
    let modes = ["Now", "Delayed", "Trail", "Frozen"];
    let before = h.state().doc.undo.len();
    pick(&mut h, "Read the field", &modes, "Delayed");
    assert_eq!(selected_field(&h).time, TimeMode::Delay { seconds: 0.5, smooth: 0.0 });
    assert_eq!(h.state().doc.undo.len(), before + 1);
    h.get_by_role_and_label(Role::SpinButton, "Delay (seconds)").set_value_accesskit(2.0);
    h.run();
    h.run();
    assert_eq!(selected_field(&h).time, TimeMode::Delay { seconds: 2.0, smooth: 0.0 });
    h.get_by_role_and_label(Role::SpinButton, "Soften over (seconds)");
    set_time(&mut h, TimeMode::Trail { since: 0.0 });
    h.get_by_role_and_label(Role::SpinButton, "Trail since (seconds)").set_value_accesskit(1.0);
    h.run();
    h.run();
    assert_eq!(selected_field(&h).time, TimeMode::Trail { since: 1.0 });
    set_time(&mut h, TimeMode::Freeze { at: 0.0 });
    h.get_by_role_and_label(Role::SpinButton, "Frozen at (seconds)");
    assert!(matches!(selected_field(&h).time, TimeMode::Freeze { .. }));
    // Undo walks back one step at a time.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(selected_field(&h).time, TimeMode::Trail { since: 1.0 });
}
