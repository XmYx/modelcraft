//! kittest tests of the UI pass's view stream, slice 3: the adaptive grid in every view, an
//! orthographic view that stays orthographic when orbited (and says so), the draggable triad and
//! zoom towards the pointer.

use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_render::buffers::{GRID_MAX_PX, GRID_MIN_PX};
use modelcraft_render::{Projection, ViewPreset};

use crate::app::ModelApp;
use crate::ui_tests::harness;

fn settle(h: &mut Harness<'static, ModelApp>) {
    h.run();
    h.run();
}

fn view_rect(h: &Harness<'static, ModelApp>) -> Rect {
    h.get_by_label_contains("Viewport, ").rect()
}

#[test]
fn every_view_has_a_grid_in_its_own_plane_spaced_8_to_80_points() {
    let mut h = harness();
    h.run();
    let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 600.0));
    for preset in ViewPreset::ALL {
        h.state_mut().set_view_of(0, preset);
        let lines = crate::viewport::grid_lines(h.state_mut(), 0, rect);
        assert!(!lines.is_empty(), "{preset:?} has a grid");
        let axis = match preset {
            ViewPreset::Front | ViewPreset::Back => 2,
            ViewPreset::Right | ViewPreset::Left => 0,
            _ => 1,
        };
        assert!(lines.iter().all(|v| v.pos[axis].abs() < 1e-6), "{preset:?}: the grid faces the view");
        let v = h.state().views[0];
        let px = v.grid_step / v.camera.world_per_pixel(v.camera.target, rect.height());
        assert!((GRID_MIN_PX * 0.999..GRID_MAX_PX * 1.001).contains(&px), "{preset:?}: {px} points apart");
    }
    // Zooming far in or out changes the spacing by powers of ten, not the spacing on screen.
    h.state_mut().set_view_of(0, ViewPreset::Perspective);
    crate::viewport::grid_lines(h.state_mut(), 0, rect);
    let near = h.state().views[0].grid_step;
    h.state_mut().views[0].camera.zoom(100.0);
    crate::viewport::grid_lines(h.state_mut(), 0, rect);
    let far = h.state().views[0].grid_step;
    assert!((far / near - 100.0).abs() < 1.0, "{near} → {far}");
    // Off for the view, nothing is drawn.
    h.state_mut().views[0].options.grid = Some(false);
    assert!(crate::viewport::grid_lines(h.state_mut(), 0, rect).is_empty());
}

#[test]
fn an_orbited_front_view_stays_orthographic_and_is_named_so() {
    let mut h = harness();
    h.run();
    h.state_mut().set_view_of(0, ViewPreset::Front);
    settle(&mut h);
    h.get_by_label_contains("Viewport, Front").focus();
    h.run();
    h.key_press(Key::ArrowRight);
    settle(&mut h);
    let v = h.state().views[0];
    assert_eq!(v.camera.projection, Projection::Orthographic, "orbiting keeps the projection");
    assert_eq!(v.preset, ViewPreset::Perspective, "no longer the front");
    assert_eq!(crate::view_header::view_name(h.state(), 0), "Orthographic");
    h.get_by_label_contains("Viewport, Orthographic");
    h.get_by_label("Orthographic view menu");
}

#[test]
fn a_drag_on_the_triad_orbits_and_its_ends_still_work_by_keyboard() {
    let mut h = harness();
    h.run();
    let rect = view_rect(&h);
    let o = rect.left_bottom() + egui::vec2(40.0, -40.0);
    // A corner of the triad's square, away from the axis ends and the centre.
    let start = o + egui::vec2(-28.0, 28.0);
    let yaw = h.state().views[0].camera.yaw;
    h.hover_at(start);
    h.run();
    h.event(egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=5 {
        h.event(egui::Event::PointerMoved(start + egui::vec2(10.0 * k as f32, 0.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(50.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    settle(&mut h);
    assert_ne!(h.state().views[0].camera.yaw, yaw, "the drag orbited");
    assert!(h.state().selection.is_empty(), "and selected nothing");
    // The ends stay buttons: Back from the keyboard.
    h.get_by_role_and_label(Role::Button, &crate::nav_triad::Side::NegZ.label()).focus();
    h.run();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().views[0].preset, ViewPreset::Back);
}

fn wheel(h: &mut Harness<'static, ModelApp>, at: egui::Pos2) {
    h.hover_at(at);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 120.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    });
    for _ in 0..30 {
        h.run();
    }
}

#[test]
fn the_wheel_zooms_towards_the_pointer_unless_the_preference_is_off() {
    let mut h = harness();
    h.run();
    let rect = view_rect(&h);
    let at = rect.center() + egui::vec2(rect.width() * 0.25, 0.0);
    let before = h.state().views[0].camera;
    wheel(&mut h, at);
    let after = h.state().views[0].camera;
    assert!(after.distance < before.distance, "the wheel zoomed in");
    assert!(after.target != before.target, "towards the pointer: the target moved");
    // Off: towards the view's centre.
    h.state_mut().zoom_to_pointer = false;
    let before = h.state().views[0].camera;
    wheel(&mut h, at);
    let after = h.state().views[0].camera;
    assert!(after.distance < before.distance);
    assert_eq!(after.target, before.target, "the centre stays");
    // The preference is in Preferences ▸ Navigation.
    assert!(crate::prefs::Prefs::default().zoom_to_pointer, "on by default");
}
