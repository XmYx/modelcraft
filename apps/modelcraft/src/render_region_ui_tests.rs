//! kittest tests of the render region (drawn in a viewport after Draw Render Region, dragged on
//! the Render View's picture, cleared from the palette) and of the Render View's exposure, view
//! and colour settings, driven by the palette, the keyboard and the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::stage::{RenderConfig, ViewTransform};
use modelcraft_engine::{Command, StageCommand};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::render_view::Device;
use crate::ui_tests::palette;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    // Small and on the CPU, so the renders are quick and the same everywhere.
    app.render_view.width = 64;
    app.render_view.height = 48;
    app.render_view.samples = 4;
    app.render_view.device = Device::Cpu;
    app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn set_config(h: &mut Harness<'static, ModelApp>, f: impl FnOnce(&mut RenderConfig)) {
    let mut config = h.state().doc.scene.render.clone();
    f(&mut config);
    h.state_mut().run(Command::Stage(StageCommand::SetRenderSettings { config }));
}

/// Drag the primary button from `from` to `to` in screen points.
fn drag(h: &mut Harness<'static, ModelApp>, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(button(from, true));
    h.step();
    for k in 1..=10 {
        h.event(egui::Event::PointerMoved(from.lerp(to, k as f32 / 10.0)));
        h.step();
    }
    h.event(button(to, false));
    h.step();
    h.step();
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

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.03)
}

#[test]
fn draw_render_region_draws_it_in_a_viewport_in_one_undo_step_and_esc_cancels() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Draw Render Region");
    assert!(h.state().render_ui.region.drawing);
    let rect = h.get_by_label_contains("Viewport, Perspective").rect();
    let frame = crate::render_region::frame_of(h.state(), rect);
    let at = |x: f32, y: f32| egui::pos2(frame.left() + x * frame.width(), frame.top() + y * frame.height());
    let undo = h.state().doc.undo.len();
    let (yaw, pitch) = (h.state().views[0].camera.yaw, h.state().views[0].camera.pitch);
    drag(&mut h, at(0.25, 0.25), at(0.75, 0.5));
    let r = h.state().doc.scene.render.region.expect("the drag drew a region");
    assert!(near(r, [0.25, 0.25, 0.75, 0.5]), "{r:?}");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert!(!h.state().render_ui.region.drawing, "one region per Draw Render Region");
    assert_eq!((h.state().views[0].camera.yaw, h.state().views[0].camera.pitch), (yaw, pitch), "the drag did not orbit the view");
    assert!(h.state().status.starts_with("Render region:"), "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.scene.render.region, None);
    // Esc leaves the drawing mode without a region.
    palette(&mut h, "Draw Render Region");
    assert!(h.state().render_ui.region.drawing);
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().render_ui.region.drawing);
    // Clear Render Region from the palette renders the whole picture again, one undo step.
    set_config(&mut h, |c| c.region = Some([0.1, 0.1, 0.4, 0.4]));
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Clear Render Region");
    assert_eq!((h.state().doc.scene.render.region, h.state().doc.undo.len()), (None, undo + 1));
    // Every new action is in the palette and the Rendering menu's list.
    let labels: Vec<String> = crate::render_ui::RenderAction::ALL.iter().map(|a| a.label()).collect();
    for want in ["Draw Render Region", "Clear Render Region", "Choose Look File…", "Choose Colour Config…"] {
        assert!(labels.iter().any(|l| l == want), "{want}");
    }
}

#[test]
fn the_render_view_renders_only_the_region_and_redraws_exposure_and_view_without_rendering_again() {
    let mut h = harness();
    h.run();
    set_config(&mut h, |c| c.region = Some([0.5, 0.0, 1.0, 0.5]));
    h.key_press(Key::F9);
    wait_until_done(&mut h);
    let (pixels, size) = h.state().render_view.image().unwrap();
    assert_eq!(size, [64, 48], "the picture keeps its size");
    let px = |p: &[u8], x: usize, y: usize| [p[(y * 64 + x) * 4], p[(y * 64 + x) * 4 + 1], p[(y * 64 + x) * 4 + 2]];
    let region_sum =
        |p: &[u8]| (0..24).flat_map(|y| (32..64).map(move |x| (x, y))).map(|(x, y)| px(p, x, y).iter().map(|v| u32::from(*v)).sum::<u32>()).sum::<u32>();
    for y in 0..48 {
        for x in 0..64 {
            if x < 32 || y >= 24 {
                assert_eq!(px(&pixels, x, y), [0, 0, 0], "{x},{y} lies outside the region and is not rendered");
            }
        }
    }
    assert!(region_sum(&pixels) > 0, "the region is rendered");
    let image = h.get_by_role(Role::Image);
    assert!(image.accesskit_node().label().is_some_and(|l| l.contains("region 0.50, 0.00 to 1.00, 0.50")));
    // Exposure, by its spin button: one undo step, a brighter picture, and no new render.
    let (starts, undo) = (h.state().render_view.starts, h.state().doc.undo.len());
    h.get_by_role_and_label(Role::SpinButton, "Exposure (stops)").set_value_accesskit(2.0);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.exposure, 2.0);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let bright = h.state().render_view.image().unwrap().0;
    assert!(region_sum(&bright) > region_sum(&pixels), "two stops brighter");
    assert_eq!(h.state().render_view.starts, starts, "showing the light differently renders nothing again");
    // The view, from its list by keyboard.
    h.get_by_role_and_label(Role::ComboBox, "View").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("ACES-style filmic").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.view, ViewTransform::AcesStyle);
    assert_eq!(h.state().doc.undo.len(), undo + 2);
    assert_ne!(h.state().render_view.image().unwrap().0, bright);
    assert_eq!(h.state().render_view.starts, starts);
    // Dragging inside the region on the picture moves it: one undo step, and a new render.
    let r = h.get_by_role(Role::Image).rect();
    let at = |x: f32, y: f32| egui::pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let undo = h.state().doc.undo.len();
    drag(&mut h, at(0.75, 0.25), at(0.5, 0.5));
    let moved = h.state().doc.scene.render.region.unwrap();
    assert!(near(moved, [0.25, 0.25, 0.75, 0.75]), "{moved:?}");
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.state().render_view.starts > starts, "a new region renders again");
    wait_until_done(&mut h);
    // Dragging outside it draws a new one.
    drag(&mut h, at(0.05, 0.05), at(0.2, 0.3));
    assert!(near(h.state().doc.scene.render.region.unwrap(), [0.05, 0.05, 0.2, 0.3]));
    wait_until_done(&mut h);
    h.get_by_role_and_label(Role::Button, "Clear Region").click();
    // Clearing the region starts a whole-picture render, whose repaint requests `run` would wait
    // out (and give up on when the render takes more than a few frames): `step`, as above.
    h.step();
    assert_eq!(h.state().doc.scene.render.region, None);
    wait_until_done(&mut h);
}

#[test]
fn a_live_render_restarts_during_a_sculpt_stroke_at_most_every_interval() {
    let mut h = crate::ui_tests::harness();
    h.state_mut().render_view.width = 32;
    h.state_mut().render_view.height = 24;
    h.state_mut().render_view.samples = 2;
    h.state_mut().render_view.device = Device::Cpu;
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    h.key_press(Key::F9);
    wait_until_done(&mut h);
    std::thread::sleep(crate::render_view::STROKE_RESTART);
    let brush = h.state().brush.clone();
    assert!(h.state_mut().doc.stroke_begin(brush));
    let dab = modelcraft_engine::sculpt::Dab { center: glam::Vec3::Y, view_dir: -glam::Vec3::Y, pressure: 1.0, grab_delta: glam::Vec3::ZERO, scale: 1.0 };
    h.state_mut().doc.stroke_dab(dab);
    h.step();
    assert_eq!(h.state().render_view.stroke_restarts, 1, "the stroke so far renders");
    assert!(!h.state().doc.sculpt.as_ref().unwrap().unsynced, "the restart took the stroke into the scene");
    // More dabs right away wait for the interval instead of restarting with each one.
    for _ in 0..4 {
        h.state_mut().doc.stroke_dab(dab);
        h.step();
    }
    assert!(h.state().render_view.stroke_restarts < 5, "{}", h.state().render_view.stroke_restarts);
    std::thread::sleep(crate::render_view::STROKE_RESTART);
    h.step();
    assert!(!h.state().doc.sculpt.as_ref().unwrap().unsynced, "the last dabs render once the interval is over");
    h.state_mut().doc.stroke_end();
    h.state_mut().render_view.stop();
}

#[test]
fn the_colour_page_chooses_a_working_space_by_keyboard_and_reports_missing_files() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Render Settings");
    let colour = h.get_by_role_and_label(Role::Button, "Colour");
    colour.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::ComboBox, "Working colour space").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("ACEScg").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.working_space, "acescg");
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    assert!(h.get_by_role_and_label(Role::ComboBox, "Working colour space").is_focused(), "focus returns to the list");
    for name in ["Choose Look file", "Choose Colour config", "Clear Look file", "Clear Colour config"] {
        h.get_by_role_and_label(Role::Button, name);
    }
    // A look that is not there is said on a live line, and nothing breaks.
    set_config(&mut h, |c| c.look = "/nonexistent/grade.cube".into());
    h.run();
    h.run();
    let line = h.get_by_label_contains("Colour settings:");
    assert_eq!(line.accesskit_node().live(), egui::accesskit::Live::Polite);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Colour settings:").is_none());
}
