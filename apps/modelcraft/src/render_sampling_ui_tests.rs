//! kittest tests of the Sampling page of Render Settings (adaptive sampling, the time limit and
//! buckets) and of the Render View rendering with them, driven by the keyboard and read back
//! through the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::stage::{BucketOrder, RenderConfig};
use modelcraft_engine::{Command, StageCommand};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::render_view::Device;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    // Small and on the CPU, so renders are quick and the same everywhere.
    (app.render_view.width, app.render_view.height, app.render_view.samples, app.render_view.device) = (64, 48, 4, Device::Cpu);
    app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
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

/// Open Render Settings on the Sampling page, by keyboard.
fn sampling_page(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Render Settings");
    h.run();
    h.get_by_role_and_label(Role::Button, "Sampling").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

/// Focus a named number field, type a value and confirm it.
fn type_into(h: &mut Harness<'static, ModelApp>, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::SpinButton, name).is_focused(), "{name}");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text(text.into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

/// Focus a named check box and press Space.
fn toggle(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
}

#[test]
fn adaptive_sampling_and_its_threshold_are_set_by_keyboard_in_undo_steps() {
    let mut h = harness();
    sampling_page(&mut h);
    let disabled = |h: &Harness<'static, ModelApp>, name: &str| h.get_by_role_and_label(Role::SpinButton, name).accesskit_node().is_disabled();
    assert!(disabled(&h, "Noise threshold") && disabled(&h, "Minimum samples"), "off until adaptive sampling is on");
    let undo = h.state().doc.undo.len();
    toggle(&mut h, "Adaptive sampling");
    assert!(h.state().doc.scene.render.adaptive);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Adaptive sampling").is_focused());
    assert!(!disabled(&h, "Noise threshold") && !disabled(&h, "Minimum samples"));
    type_into(&mut h, "Noise threshold", "0.05");
    assert_eq!(h.state().doc.scene.render.noise_threshold, 0.05);
    type_into(&mut h, "Minimum samples", "32");
    assert_eq!(h.state().doc.scene.render.min_samples, 32);
    assert_eq!(h.state().doc.undo.len(), undo + 3, "each change is one undo step");
    // Hostile numbers are held in range.
    h.get_by_role_and_label(Role::SpinButton, "Noise threshold").set_value_accesskit(1e9);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.noise_threshold, 1.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.noise_threshold, 0.05);
    // Esc closes the window from the page.
    h.get_by_role_and_label(Role::CheckBox, "Adaptive sampling").focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().render_ui.open);
}

#[test]
fn the_time_limit_and_buckets_are_keyboard_controls_saved_with_the_project() {
    let mut h = harness();
    sampling_page(&mut h);
    type_into(&mut h, "Time limit (seconds)", "2.5");
    assert_eq!(h.state().doc.scene.render.time_limit, 2.5);
    h.get_by_role_and_label(Role::SpinButton, "Time limit (seconds)").set_value_accesskit(-40.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.time_limit, 0.0, "a negative limit is no limit");
    assert!(h.get_by_role_and_label(Role::SpinButton, "Bucket size (pixels)").accesskit_node().is_disabled());
    toggle(&mut h, "Buckets");
    assert!(h.state().doc.scene.render.buckets);
    type_into(&mut h, "Bucket size (pixels)", "5");
    assert_eq!(h.state().doc.scene.render.bucket_size, 16, "held at the smallest bucket");
    // The order is a list opened with Space and chosen with Enter; focus returns to it.
    h.get_by_role_and_label(Role::ComboBox, "Bucket order").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("Rows").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.bucket_order, BucketOrder::Rows);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Bucket order").is_focused());
    // Saved with the project: the settings survive the trip through the project's JSON.
    let json = serde_json::to_string(&h.state().doc.scene.render).unwrap();
    let back: RenderConfig = serde_json::from_str(&json).unwrap();
    assert!(back.buckets && back.bucket_order == BucketOrder::Rows && back.time_limit == 0.0 && back.bucket_size == 16);
}

fn wait_until_done(h: &mut Harness<'static, ModelApp>) {
    // `step`, not `run`: a running render asks for repaints, which `run` would wait out.
    for _ in 0..1500 {
        h.step();
        if !h.state().render_view.rendering() {
            h.step();
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the render did not finish: {}", h.state().render_view.state);
}

#[test]
fn the_render_view_renders_with_the_projects_buckets_and_adaptive_sampling() {
    let mut h = harness();
    h.run();
    let config = RenderConfig { buckets: true, bucket_size: 16, adaptive: true, noise_threshold: 1.0, min_samples: 2, ..RenderConfig::default() };
    h.state_mut().doc.execute(Command::Stage(StageCommand::SetRenderSettings { config })).unwrap();
    h.state_mut().render_view.samples = 64;
    h.key_press(Key::F9);
    h.step();
    h.step();
    wait_until_done(&mut h);
    let state = h.state().render_view.state.clone();
    // Every pixel stopped long before 64 samples: the line says the most and the average.
    assert!(state.starts_with("Render finished: 64 samples at most,") && state.contains("on average"), "{state}");
    let film = h.state().render_view.film().unwrap();
    assert!(film.total_samples() < 64 * 64 * 48, "adaptive sampling saved samples");
    assert_eq!(h.state().render_view.bucket_progress(), Some((12, 12)), "4 × 3 buckets of 16 pixels");
    // The state line (a polite live region) carries the result.
    h.get_by_label(&state);
}

#[test]
fn a_time_limit_ends_the_render_view_and_says_so() {
    let mut h = harness();
    h.run();
    let config = RenderConfig { time_limit: 0.001, ..RenderConfig::default() };
    h.state_mut().doc.execute(Command::Stage(StageCommand::SetRenderSettings { config })).unwrap();
    h.state_mut().render_view.samples = 1 << 20;
    h.key_press(Key::F9);
    h.step();
    h.step();
    wait_until_done(&mut h);
    let state = h.state().render_view.state.clone();
    assert!(state.starts_with("Render reached its time limit:"), "{state}");
    let (done, target) = h.state().render_view.progress();
    assert!(done >= 1 && done < target, "{done} of {target}");
    assert_eq!(h.state().pictures.history.len(), 1, "a picture ended by its limit is kept");
}
