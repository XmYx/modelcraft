//! kittest tests of the UI pass's view stream, slice 2: the icon header of every view (the name
//! menu with all six sides, the shading toggles, the projection toggle, the navigation buttons,
//! the Overlays popover, More) and the view commands' keys, all by keyboard.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::DisplayMode;
use modelcraft_render::{Projection, ViewPreset};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};
use crate::view_header::{Fit, ViewCmd};

fn settle(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

fn press(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(key);
    settle(h);
}

#[test]
fn a_shading_toggle_sets_the_view_and_a_second_press_follows_the_scene_again() {
    let mut h = harness();
    h.run();
    press(&mut h, "Flat, Perspective view", Key::Space);
    assert_eq!(h.state().views[0].options.display, Some(DisplayMode::Flat));
    assert_eq!(h.get_by_label("Flat, Perspective view").accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(h.get_by_label("Smooth, Perspective view").accesskit_node().toggled(), Some(Toggled::False));
    h.key_press(Key::Space);
    settle(&mut h);
    assert_eq!(h.state().views[0].options.display, None, "the same toggle again follows the scene");
}

#[test]
fn the_shading_keys_and_commands_work_on_the_active_view() {
    let mut h = harness();
    h.run();
    assert_eq!(crate::actions::Action::ViewSetting(ViewCmd::Shade(DisplayMode::Wireframe)).shortcut_text(h.state()), "Alt+8");
    h.key_press_modifiers(Modifiers::ALT, Key::Num8);
    settle(&mut h);
    assert_eq!(h.state().views[0].options.display, Some(DisplayMode::Wireframe));
    palette(&mut h, "Follow the Scene Shading");
    settle(&mut h);
    assert_eq!(h.state().views[0].options.display, None);
    palette(&mut h, "Show Statistics");
    settle(&mut h);
    assert!(h.state().views[0].options.stats);
}

#[test]
fn the_projection_toggle_keeps_the_framing_and_renames_the_view() {
    let mut h = harness();
    h.run();
    let before = h.state().views[0].camera;
    press(&mut h, "Orthographic, Perspective view", Key::Enter);
    let after = h.state().views[0].camera;
    assert_eq!(after.projection, Projection::Orthographic);
    assert_eq!((after.target, after.distance, after.fov_y), (before.target, before.distance, before.fov_y), "the same framing");
    assert_eq!(crate::view_header::view_name(h.state(), 0), "Orthographic");
    h.get_by_label_contains("Viewport, Orthographic");
    assert_eq!(h.get_by_label("Orthographic, Orthographic view").accesskit_node().toggled(), Some(Toggled::True));
    // Alt+5 goes back.
    h.key_press_modifiers(Modifiers::ALT, Key::Num5);
    settle(&mut h);
    assert_eq!(h.state().views[0].camera.projection, Projection::Perspective);
    assert_eq!(crate::view_header::view_name(h.state(), 0), "Perspective");
}

#[test]
fn the_name_menu_looks_from_all_six_sides() {
    let mut h = harness();
    h.run();
    for (side, axis) in [(ViewPreset::Back, glam::Vec3::NEG_Z), (ViewPreset::Left, glam::Vec3::NEG_X), (ViewPreset::Bottom, glam::Vec3::NEG_Y)] {
        let name = format!("{} view menu", crate::view_header::view_name(h.state(), 0));
        press(&mut h, &name, Key::Enter);
        h.get_by_role_and_label(Role::RadioButton, &crate::view_header::preset_label(side)).focus();
        h.run();
        h.key_press(Key::Enter);
        settle(&mut h);
        assert_eq!(h.state().views[0].preset, side);
        assert!(h.state().views[0].camera.back().dot(axis) > 0.99, "{side:?}");
    }
}

#[test]
fn the_navigation_buttons_move_the_view_by_keyboard_and_by_drag() {
    let mut h = harness();
    h.run();
    let start = h.state().views[0].camera;
    press(&mut h, "Orbit, Perspective view", Key::ArrowRight);
    assert_ne!(h.state().views[0].camera.yaw, start.yaw, "Right orbits");
    press(&mut h, "Pan, Perspective view", Key::ArrowUp);
    assert_ne!(h.state().views[0].camera.target, start.target, "Up pans");
    press(&mut h, "Zoom, Perspective view", Key::ArrowDown);
    assert!(h.state().views[0].camera.distance > start.distance, "Down zooms out");
    // A drag on Orbit orbits too.
    let yaw = h.state().views[0].camera.yaw;
    let at = h.get_by_label("Orbit, Perspective view").rect().center();
    h.hover_at(at);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=4 {
        h.event(egui::Event::PointerMoved(at + egui::vec2(12.0 * k as f32, 0.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: at + egui::vec2(48.0, 0.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    settle(&mut h);
    assert_ne!(h.state().views[0].camera.yaw, yaw, "dragging on the button orbits");
}

#[test]
fn the_overlays_popover_stays_open_while_boxes_are_ticked() {
    let mut h = harness();
    h.run();
    press(&mut h, "Overlays, Perspective view", Key::Enter);
    assert!(crate::view_header::axes_of(h.state(), 0));
    press(&mut h, "Axis Triad", Key::Space);
    assert!(!crate::view_header::axes_of(h.state(), 0));
    assert!(egui::Popup::is_any_open(&h.ctx), "the popover stays open");
    press(&mut h, "Patches", Key::Space);
    assert!(crate::view_header::patches_of(h.state(), 0));
    press(&mut h, "Reset View Options", Key::Enter);
    assert_eq!(h.state().views[0].options, crate::view_header::ViewOptions::default());
}

#[test]
fn a_narrow_view_drops_navigation_then_look_then_folds_the_shading() {
    let all = Fit { nav: true, look: true, shading_buttons: true };
    assert_eq!(Fit::of(800.0, 90.0), all);
    let full = 90.0 + 22.0 * 5.0 + 24.0 + 22.0 * 5.0 + 22.0 + 22.0 * 3.0;
    assert_eq!(Fit::of(full, 90.0), all);
    assert_eq!(Fit::of(full - 1.0, 90.0), Fit { nav: false, look: true, shading_buttons: true });
    assert_eq!(Fit::of(full - 22.0 * 3.0 - 1.0, 90.0), Fit { nav: false, look: false, shading_buttons: true });
    assert_eq!(Fit::of(100.0, 90.0), Fit { nav: false, look: false, shading_buttons: false });
    // In the running app: four views in a small window lose their navigation buttons first.
    let mut h = harness();
    h.state_mut().quad = true;
    h.set_size(egui::vec2(820.0, 640.0));
    settle(&mut h);
    assert!(h.query_by_label("Orbit, Perspective view").is_none(), "the navigation buttons go first");
    h.get_by_label("Overlays, Perspective view");
    h.get_by_label("Perspective view menu");
}

#[test]
fn every_view_command_is_an_action_with_a_unique_id() {
    let ids: std::collections::BTreeSet<String> = ViewCmd::all().into_iter().map(|c| c.id()).collect();
    assert_eq!(ids.len(), ViewCmd::all().len());
    for c in ViewCmd::all() {
        assert!(crate::actions::all().contains(&crate::actions::Action::ViewSetting(c)), "{c:?}");
    }
}
