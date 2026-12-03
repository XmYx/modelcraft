//! Keyboard and accessibility-tree tests of the Camera Sequencer (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::stage::StageCommand;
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

fn camera(h: &mut Harness<'static, ModelApp>, name: &str) -> ObjectId {
    assert!(h.state_mut().run(Command::Stage(StageCommand::AddCamera { name: Some(name.into()), parent: None, transform: None })));
    h.state().selection[0]
}

#[test]
fn shots_are_added_edited_and_followed_by_keyboard() {
    let mut h = harness();
    h.run();
    let wide = camera(&mut h, "Wide");
    let close = camera(&mut h, "Close");
    // The window takes focus on Add Shot: Enter adds a shot of the selected camera.
    h.state_mut().selection = vec![wide];
    palette(&mut h, "Camera Sequencer");
    assert!(h.state().sequencer.open);
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.scene.shots.len(), 1);
    assert_eq!(h.state().doc.scene.shots[0].camera, wide);
    // A second shot after it, of the other camera.
    h.state_mut().selection = vec![close];
    h.get_by_role_and_label(Role::Button, "Add Shot").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.scene.shots.len(), 2);
    let second_start = h.state().doc.scene.shots[1].start;
    assert_eq!(second_start, h.state().doc.scene.shots[0].end + 1.0);
    // Its last frame by number, one undo step.
    let steps = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Shot 2 last frame").set_value_accesskit(second_start + 10.0);
    h.run();
    assert_eq!(h.state().doc.scene.shots[1].end, second_start + 10.0);
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    // Renders cut by frame; with View Follows Shots the view looks through the shot's camera.
    h.get_by_role_and_label(Role::CheckBox, "View Follows Shots").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert!(h.state().sequencer.follow);
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetTime { frame: second_start + 2.0 })));
    h.run();
    assert_eq!(h.state().doc.scene.render_camera(), Some(close));
    assert_eq!(crate::stage_ui::looking_at(h.state(), h.state().active_view.min(3)), Some(close));
    // Remove the second shot by keyboard; Escape closes the window.
    h.get_by_role_and_label(Role::Button, "Remove Shot 2").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.scene.shots.len(), 1);
    h.get_by_role_and_label(Role::Button, "Add Shot").focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().sequencer.open);
}
