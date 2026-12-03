//! Keyboard and accessibility-tree tests of the Clips view (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::{AnimCommand, Command};

use crate::anim_ui::AnimView;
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

fn activate(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
}

#[test]
fn keys_become_a_clip_and_its_strips_are_edited_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for (frame, value) in [(0.0, 0.0), (24.0, 6.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(frame), value: Some(value) })));
    }
    palette(&mut h, "Make Clip from Selection");
    assert!(h.state().status.contains("Clip 1 made"), "{}", h.state().status);
    assert!(h.state().anim.open && h.state().anim.view == AnimView::Clips);
    assert!(h.state().doc.scene.anim.curve(id, "translate.x").is_none(), "the keys moved into the clip");
    assert_eq!(h.state().doc.scene.anim.value_at(id, "translate.x", 24.0), Some(6.0));
    // The strip's bar and its numbers are in the tree.
    h.get_by_label("Clip 1 strip 1 on the timeline");
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Clip 1 strip 1 speed").set_value_accesskit(2.0);
    h.run();
    assert_eq!(h.state().doc.scene.anim.clips.strips[0].speed, 2.0);
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    assert_eq!(h.state().doc.scene.anim.value_at(id, "translate.x", 12.0), Some(6.0), "twice as fast: the end at frame 12");
    // Mute with Space; place it again with Enter; remove the second strip.
    activate(&mut h, Role::CheckBox, "Mute Clip 1 strip 1", Key::Space);
    assert!(h.state().doc.scene.anim.clips.strips[0].mute);
    activate(&mut h, Role::Button, "Add Strip at Current Frame", Key::Enter);
    assert_eq!(h.state().doc.scene.anim.clips.strips.len(), 2);
    activate(&mut h, Role::Button, "Remove Clip 1 strip 2", Key::Enter);
    assert_eq!(h.state().doc.scene.anim.clips.strips.len(), 1);
    // Undo brings the strip back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.anim.clips.strips.len(), 2);
    // With nothing animated selected the action says so and changes nothing.
    h.state_mut().selection.clear();
    let clips = h.state().doc.scene.anim.clips.clips.len();
    palette(&mut h, "Make Clip from Selection");
    assert!(h.state().status.contains("Select objects with keys"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.anim.clips.clips.len(), clips);
}
