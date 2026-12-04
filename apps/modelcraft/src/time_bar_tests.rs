//! kittest tests of the time bar under the viewport: shown by default, driven by keyboard, key
//! ticks cached, kept while the Animation panel is open, hidden from View ▸ Time Bar.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let id = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(id);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, name: &str, key: Key) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

fn frame(h: &Harness<'static, ModelApp>) -> f64 {
    h.state().doc.scene.anim.frame
}

#[test]
fn the_bar_is_under_the_view_by_default_and_moves_the_frame_by_keyboard() {
    let mut h = harness();
    for name in ["Go to Start", "Previous Key", "Play", "Next Key", "Go to End"] {
        h.get_by_role_and_label(Role::Button, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Current frame");
    let end = h.state().doc.scene.anim.time.end;
    press(&mut h, Role::Button, "Go to End", Key::Enter);
    assert_eq!(frame(&h), end);
    press(&mut h, Role::Button, "Go to Start", Key::Space);
    assert_eq!(frame(&h), h.state().doc.scene.anim.time.start);
    let before = frame(&h);
    press(&mut h, Role::Slider, "Frame slider", Key::ArrowRight);
    assert_eq!(frame(&h), before + 1.0, "an arrow key steps the slider one frame");
    assert!(crate::time_bar::visible(h.state()));
}

#[test]
fn keys_show_as_ticks_and_the_key_times_are_cached_between_frames() {
    let mut h = harness();
    press(&mut h, Role::Button, "Key Transform", Key::Enter);
    h.state_mut().doc.set_frame(10.0);
    h.run();
    press(&mut h, Role::Button, "Key Transform", Key::Enter);
    assert_eq!(crate::time_bar::key_times(h.state_mut()), &[0.0, 10.0]);
    let collected = h.state().time_bar.collected;
    for _ in 0..5 {
        h.run();
    }
    assert_eq!(h.state().time_bar.collected, collected, "no change, no new collection");
    press(&mut h, Role::Button, "Previous Key", Key::Enter);
    assert_eq!(frame(&h), 0.0);
}

#[test]
fn the_bar_stays_with_the_animation_panel_and_the_view_menu_hides_it() {
    let mut h = harness();
    press(&mut h, Role::Button, "Animation Panel", Key::Enter);
    assert!(h.state().anim.open);
    h.get_by_role_and_label(Role::Slider, "Frame slider");
    assert!(crate::time_bar::visible(h.state()), "the panel has no transport of its own; the bar stays");
    palette(&mut h, "Animation Panel");
    assert!(!h.state().anim.open);
    h.get_by_role_and_label(Role::Slider, "Frame slider");
    palette(&mut h, "Time Bar");
    assert!(h.state().time_bar.hidden);
    assert!(h.query_by_label("Frame slider").is_none());
    palette(&mut h, "Time Bar");
    h.get_by_role_and_label(Role::Slider, "Frame slider");
}

#[test]
fn smooth_playback_is_not_snapped_to_whole_frames_by_the_slider() {
    let mut h = harness();
    h.state_mut().doc.set_frame(3.4);
    for _ in 0..3 {
        h.run();
    }
    assert_eq!(frame(&h), 3.4, "drawing the bar leaves an in-between frame alone");
}
