//! kittest tests of the toon shading and contour lines of renders: the Render Settings page, the
//! command palette toggles and the Render View, driven by the keyboard and the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::stage::MAX_CONTOUR_WIDTH;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::render_view::Device;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let v = &mut app.render_view;
    (v.width, v.height, v.samples, v.device) = (64, 48, 2, Device::Cpu);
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

#[test]
fn the_palette_turns_toon_shading_and_contour_lines_on_and_off_one_undo_step_each() {
    let mut h = harness();
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Toon Shading for Renders");
    assert!(h.state().doc.scene.render.toon.enabled);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert_eq!(h.state().status, "Renders use toon shading");
    palette(&mut h, "Contour Lines for Renders");
    assert!(h.state().doc.scene.render.contours.enabled);
    assert_eq!(h.state().status, "Renders draw contour lines");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!h.state().doc.scene.render.contours.enabled && h.state().doc.scene.render.toon.enabled);
    palette(&mut h, "Toon Shading for Renders");
    assert!(!h.state().doc.scene.render.toon.enabled);
    assert_eq!(h.state().status, "Renders use physically based light");
}

#[test]
fn the_toon_and_contours_page_is_reached_and_edited_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Render Settings");
    let page = h.get_by_role_and_label(Role::Button, "Toon and contours");
    page.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    // Off by default: the style's own fields wait for it.
    assert!(h.get_by_role_and_label(Role::SpinButton, "Tone bands").accesskit_node().is_disabled());
    assert!(h.get_by_role_and_label(Role::SpinButton, "Line width (pixels)").accesskit_node().is_disabled());
    let undo = h.state().doc.undo.len();
    let toon = h.get_by_role_and_label(Role::CheckBox, "Toon shading");
    toon.focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.render.toon.enabled);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Toon shading").is_focused(), "focus stays on the checkbox");
    let bands = h.get_by_role_and_label(Role::SpinButton, "Tone bands");
    assert!(!bands.accesskit_node().is_disabled());
    bands.set_value_accesskit(4.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.toon.bands, 4);
    h.get_by_role_and_label(Role::SpinButton, "Rim light").set_value_accesskit(0.5);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.toon.rim, 0.5);
    // Contour lines, with hostile values held in range.
    let lines = h.get_by_role_and_label(Role::CheckBox, "Contour lines");
    lines.focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.render.contours.enabled);
    h.get_by_role_and_label(Role::SpinButton, "Line width (pixels)").set_value_accesskit(1e9);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.contours.width, MAX_CONTOUR_WIDTH);
    h.get_by_role_and_label(Role::SpinButton, "Line red").set_value_accesskit(1.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.contours.color, [1.0, 0.0, 0.0]);
    for name in ["Tone softness", "Shadow tone", "Line green", "Line blue", "Depth step", "Crease angle (degrees)"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    // The contour layer is one of the passes an EXR can keep.
    let passes = h.get_by_role_and_label(Role::Button, "Passes");
    passes.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Contour lines");
    // Undo walks back one change at a time.
    let width_undo = h.state().doc.undo.len();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.undo.len(), width_undo - 1);
    assert_eq!(h.state().doc.scene.render.contours.color, [0.0; 3]);
    assert_eq!(h.state().doc.scene.render.contours.width, MAX_CONTOUR_WIDTH);
}

#[test]
fn the_render_view_draws_the_projects_toon_shading_and_lines() {
    let mut h = harness();
    h.run();
    let render = |h: &mut Harness<'static, ModelApp>| {
        h.key_press(Key::F9);
        for _ in 0..1500 {
            h.step();
            if !h.state().render_view.rendering() && h.state().render_view.image().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let image = h.state().render_view.image().unwrap().0;
        // F9 again closes the view; the next F9 renders anew.
        h.key_press(Key::F9);
        h.step();
        assert!(!h.state().render_view.open);
        image
    };
    let plain = render(&mut h);
    palette(&mut h, "Toon Shading for Renders");
    palette(&mut h, "Contour Lines for Renders");
    let mut c = h.state().doc.scene.render.clone();
    c.contours.color = [1.0, 0.0, 0.0];
    h.state_mut().doc.execute(Command::Stage(modelcraft_engine::StageCommand::SetRenderSettings { config: c })).unwrap();
    let styled = render(&mut h);
    assert_ne!(plain, styled);
    let red = |p: &[u8]| p[0] > 200 && p[1] < 40 && p[2] < 40;
    assert!(styled.chunks(4).any(red), "red contour lines round the cube");
    assert!(!plain.chunks(4).any(red));
}
