//! kittest tests of the Time clone modifier: added from the palette, set by number with one undo
//! step, and following the timeline.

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

fn generator(h: &Harness<'static, ModelApp>) -> ObjectId {
    h.state().doc.scene.objects().iter().find(|o| matches!(o.kind, ObjectKind::Cloner { .. })).map(|o| o.id).expect("a generator")
}

fn heights(h: &mut Harness<'static, ModelApp>) -> Vec<f32> {
    let id = generator(h);
    let s = h.state_mut();
    s.doc.eval.evaluate(&s.doc.scene, id).instances.map_or(Vec::new(), |i| i.clones.instances.iter().map(|c| c.matrix.w_axis.y).collect())
}

#[test]
fn a_time_modifier_grows_its_change_with_the_seconds_and_its_rate_is_typed() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Linear Clones");
    palette(&mut h, "Add Time Clone Modifier");
    h.run();
    let m = h.state().selection[0];
    assert!(matches!(&h.state().doc.scene.get(m).unwrap().kind, ObjectKind::CloneModifier { modifier, .. } if modifier.kind() == "time"));
    h.get_by_role_and_label(Role::TreeItem, "Time modifier");
    h.get_by_label_contains("Follows the timeline");
    let fps = h.state().doc.scene.anim.time.fps;
    // Move Y 0.5 at a rate of 1: 0.5 up each second.
    h.state_mut().doc.set_frame(0.0);
    assert_eq!(heights(&mut h), vec![0.0; 5]);
    h.state_mut().doc.set_frame(fps * 2.0);
    assert!(heights(&mut h).iter().all(|y| (y - 1.0).abs() < 1e-4), "{:?}", heights(&mut h));
    // The rate by number, one undo step.
    let before = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Change per second").set_value_accesskit(0.5);
    h.run();
    h.run();
    assert_eq!(h.state().doc.undo.len(), before + 1);
    assert!(heights(&mut h).iter().all(|y| (y - 0.5).abs() < 1e-4), "{:?}", heights(&mut h));
    h.get_by_role_and_label(Role::SpinButton, "Start (seconds)");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(heights(&mut h).iter().all(|y| (y - 1.0).abs() < 1e-4));
}
