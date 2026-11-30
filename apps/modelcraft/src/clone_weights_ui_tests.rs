//! kittest tests of the honeycomb layout and a clone modifier's weight map, by keyboard.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::clone::Layout;
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder().with_size(egui::vec2(1500.0, 1100.0)).build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn generator(h: &Harness<'static, ModelApp>) -> ObjectId {
    h.state().doc.scene.objects().iter().find(|o| matches!(o.kind, ObjectKind::Cloner { .. })).map(|o| o.id).expect("a generator")
}

fn heights(h: &mut Harness<'static, ModelApp>) -> Vec<f32> {
    let id = generator(h);
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).instances.map_or(Vec::new(), |i| i.clones.instances.iter().map(|c| c.matrix.w_axis.y).collect())
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, label: &str, key: Key) {
    h.get_by_role_and_label(role, label).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn the_honeycomb_layout_is_added_from_the_palette_and_set_by_name() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Honeycomb Clones");
    let g = generator(&h);
    let Some(ObjectKind::Cloner { cloner, .. }) = h.state().doc.scene.get(g).map(|o| o.kind.clone()) else { panic!("no generator") };
    assert!(matches!(cloner.layout, Layout::Honeycomb { count: [6, 6], .. }));
    assert_eq!(heights(&mut h).len(), 36);
    h.get_by_role_and_label(Role::SpinButton, "Count across");
    h.get_by_role_and_label(Role::ComboBox, "Across axis");
    // Type a new row count into the field.
    h.get_by_role_and_label(Role::SpinButton, "Rows").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("2".into()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(heights(&mut h).len(), 12);
}

#[test]
fn a_weight_map_is_typed_set_and_cleared_from_the_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Linear Clones");
    palette(&mut h, "Add Plain Clone Modifier");
    let m = h.state().selection[0];
    assert_eq!(heights(&mut h), vec![0.5; 5]);
    // Open the section and type the clone numbers.
    press(&mut h, Role::Button, "Clone weights", Key::Enter);
    h.get_by_label("Acts on every clone (5 now).");
    h.get_by_role_and_label(Role::TextInput, "Clone numbers").focus();
    h.run();
    h.event(egui::Event::Text("0, 2-3".into()));
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Weight");
    let steps = h.state().doc.undo.len();
    press(&mut h, Role::Button, "Set Weight", Key::Enter);
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert_eq!(heights(&mut h), vec![0.5, 0.0, 0.5, 0.5, 0.0]);
    h.get_by_label("Acts on 3 of 5 clones, by their weights.");
    // A list that does not read says why and cannot be set.
    h.get_by_role_and_label(Role::TextInput, "Clone numbers").focus();
    h.run();
    h.key_press(Key::End);
    h.event(egui::Event::Text("x".into()));
    h.run();
    assert!(h.get_by_role_and_label(Role::Button, "Set Weight").accesskit_node().is_disabled());
    h.get_by_label("\"3x\" is not a clone number");
    // Back to every clone; undo returns the map.
    press(&mut h, Role::Button, "Use Every Clone", Key::Enter);
    assert_eq!(heights(&mut h), vec![0.5; 5]);
    assert!(matches!(&h.state().doc.scene.get(m).unwrap().kind, ObjectKind::CloneModifier { modifier, .. } if modifier.weights.is_none()));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(heights(&mut h), vec![0.5, 0.0, 0.5, 0.5, 0.0]);
}
