//! kittest tests of the render controls added in pass 3 (stream mc3-render), driven by the
//! keyboard and read back through the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::render_view::Device;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    app.render_view.device = Device::Cpu;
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

/// Open Render Settings on one of its categories, by keyboard.
fn settings_category(h: &mut Harness<'static, ModelApp>, category: &str) {
    h.run();
    palette(h, "Render Settings");
    h.run();
    h.get_by_role_and_label(Role::Button, category).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn bounce_limits_by_kind_are_set_by_keyboard_in_one_undo_step_each() {
    let mut h = harness();
    settings_category(&mut h, "Quality");
    assert_eq!(h.state().doc.scene.render.lobe_bounces, [64; 3]);
    let undo = h.state().doc.undo.len();
    for (k, name) in ["Diffuse bounces", "Glossy bounces", "Transmission bounces"].into_iter().enumerate() {
        let field = h.get_by_role_and_label(Role::SpinButton, name);
        assert_eq!(field.accesskit_node().numeric_value(), Some(64.0), "{name}");
        field.focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::SpinButton, name).is_focused());
        // A focused number field takes typed text: select what is there, type, confirm.
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run();
        h.event(egui::Event::Text("2".into()));
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.run();
        assert_eq!(h.state().doc.scene.render.lobe_bounces[k], 2, "{name}");
        assert_eq!(h.state().doc.undo.len(), undo + k + 1, "{name} is one undo step");
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.lobe_bounces, [2, 2, 64]);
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

#[test]
fn a_cameras_lens_and_white_balance_are_set_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Camera");
    let cam = h.state().selection[0];
    let lens = |h: &Harness<'static, ModelApp>| match &h.state().doc.scene.get(cam).unwrap().kind {
        modelcraft_engine::scene::ObjectKind::Camera { camera } => camera.clone(),
        _ => panic!("not a camera"),
    };
    let undo = h.state().doc.undo.len();
    type_into(&mut h, "Aperture blades (0 for round)", "6");
    type_into(&mut h, "Lens distortion", "0.1");
    type_into(&mut h, "White balance (kelvin)", "3200");
    let c = lens(&h);
    assert_eq!((c.blades, c.white_balance), (6, 3200.0));
    assert!((c.distortion - 0.1).abs() < 1e-6);
    assert_eq!(h.state().doc.undo.len(), undo + 3, "one undo step each");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(lens(&h).white_balance, modelcraft_engine::scene::stage::NEUTRAL_KELVIN);
}

#[test]
fn half_float_exr_is_a_keyboard_toggle_that_needs_the_exr_format() {
    let mut h = harness();
    let exr = modelcraft_engine::scene::stage::RenderConfig { format: modelcraft_engine::scene::stage::OutputFormat::Exr, ..Default::default() };
    settings_category(&mut h, "Save");
    let png_box = h.get_by_role_and_label(Role::CheckBox, "Half floats (16-bit EXR)");
    assert!(png_box.accesskit_node().is_disabled(), "a PNG has no half floats");
    h.state_mut().doc.execute(Command::Stage(modelcraft_engine::StageCommand::SetRenderSettings { config: exr })).unwrap();
    h.run();
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "Half floats (16-bit EXR)").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.render.exr_half);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Half floats (16-bit EXR)").is_focused());
}

#[test]
fn the_render_view_saves_a_finished_render_as_exr_with_its_layers() {
    let mut h = harness();
    h.state_mut().render_view.width = 32;
    h.state_mut().render_view.height = 24;
    h.state_mut().render_view.samples = 2;
    h.run();
    let dir = std::env::temp_dir().join(format!("mc3-render-exr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("view.exr");
    h.key_press(Key::F9);
    for _ in 0..1500 {
        h.step();
        if !h.state().render_view.rendering() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.step();
    crate::render_view::save_image(h.state_mut(), &path);
    let bytes = std::fs::read(&path).unwrap();
    // An OpenEXR file: its magic number, and the header's channel list names each layer as a
    // NUL-terminated string (the layers' contents are checked in modelcraft-render's tests).
    assert_eq!(bytes.get(..4), Some(&[0x76, 0x2f, 0x31, 0x01][..]));
    for want in ["albedo.R", "N.X", "motion.X", "variance"] {
        let needle = [want.as_bytes(), &[0]].concat();
        assert!(bytes.windows(needle.len()).any(|w| w == needle.as_slice()), "{want} is a layer");
    }
    // A PNG name still saves the picture as shown.
    crate::render_view::save_image(h.state_mut(), &dir.join("view.png"));
    assert!(std::fs::metadata(dir.join("view.png")).is_ok_and(|m| m.len() > 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_view_transform_is_chosen_by_keyboard_in_one_undo_step() {
    let mut h = harness();
    settings_category(&mut h, "Save");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::ComboBox, "View transform").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("Film curve").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.view, modelcraft_engine::scene::stage::ViewTransform::FilmCurve);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::ComboBox, "View transform").is_focused(), "focus returns to the list");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.view, modelcraft_engine::scene::stage::ViewTransform::Standard);
}

#[test]
fn a_multi_part_exr_is_a_keyboard_toggle_in_one_undo_step() {
    let mut h = harness();
    let exr = modelcraft_engine::scene::stage::RenderConfig { format: modelcraft_engine::scene::stage::OutputFormat::Exr, ..Default::default() };
    h.state_mut().doc.execute(Command::Stage(modelcraft_engine::StageCommand::SetRenderSettings { config: exr })).unwrap();
    settings_category(&mut h, "Save");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "One part per layer (multi-part EXR)").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.render.exr_parts);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::CheckBox, "One part per layer (multi-part EXR)").is_focused());
}
