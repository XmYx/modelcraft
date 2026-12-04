//! Keyboard and accessibility-tree tests of cached playback (egui_kittest).

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::{AnimCommand, Command};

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

/// Open the transport's More menu by keyboard.
fn more(h: &mut Harness<'static, ModelApp>) {
    h.get_by_role_and_label(Role::Button, "More time controls").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn step(h: &mut Harness<'static, ModelApp>, frames: usize) {
    for _ in 0..frames {
        palette(h, "Next Frame");
    }
}

#[test]
fn cached_playback_reads_frames_back_and_is_switched_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Sphere");
    let id = h.state().selection[0];
    // The sphere's radius changes every frame, so every frame is a new mesh to evaluate.
    for (frame, value) in [(0.0, 0.5), (4.0, 2.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "primitive.radius".into(), frame: Some(frame), value: Some(value) })));
    }
    h.state_mut().anim.open = true;
    h.run();
    palette(&mut h, "Cached Playback");
    assert!(h.state().status.contains("Cached playback on"), "{}", h.state().status);
    assert!(h.state().doc.eval.playback_cache().is_some());
    // Stepping through frames fills it. (Reading frames back during playback is covered by the
    // engine tests.)
    step(&mut h, 4);
    let filled = h.state().doc.eval.playback_cache().map_or(0, |c| c.len());
    assert!(filled >= 4, "{filled}");
    // The switch is in the transport's More menu, which says how much the cache holds.
    more(&mut h);
    let switch = h.get_by_role_and_label(Role::CheckBox, "Cached Playback");
    assert_eq!(switch.accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_label_contains("cached,");
    h.key_press(Key::Escape);
    h.run();
    // Clear it, then switch it off with Space: its memory goes.
    palette(&mut h, "Clear Playback Cache");
    assert!(h.state().doc.eval.playback_cache().is_some_and(|c| c.is_empty()));
    more(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Cached Playback").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert!(h.state().doc.eval.playback_cache().is_none());
    assert!(!h.state().anim.cached);
}
