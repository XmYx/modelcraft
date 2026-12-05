//! kittest tests of the icon palette by the mouse: every button of its first rows adds its object
//! on a click, the first column included (the dock once reached over it, so those buttons took
//! the keyboard only).

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};

use crate::app::ModelApp;
use crate::args::Cli;
use crate::shot_state::ShotState;

/// The app with the icon palette shown, drawn in frames of 1/60 s.
fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli { screenshot_state: Some(ShotState::IconPalettes), ..Cli::default() });
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    steps(&mut h, 10);
    h
}

fn steps(h: &mut Harness<'static, ModelApp>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

/// A mouse click at `at`: move there, press, hold six frames, release.
fn click_at(h: &mut Harness<'static, ModelApp>, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    steps(h, 3);
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    steps(h, 6);
    h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    steps(h, 8);
}

/// The palette's square buttons that add an object, row by row.
fn add_buttons(h: &Harness<'static, ModelApp>) -> Vec<(String, egui::Rect)> {
    let mut found: Vec<(String, egui::Rect)> = h
        .query_all(By::new().predicate(|n| n.role() == Role::Button && n.raw_bounds().is_some()))
        .filter_map(|n| {
            let label = n.accesskit_node().label().unwrap_or_default();
            let rect = n.rect();
            let square = (rect.width() - rect.height()).abs() < 0.5 && rect.width() < 40.0;
            (label.starts_with("Add ") && square && rect.center().x > 1000.0).then_some((label, rect))
        })
        .collect();
    found.sort_by(|a, b| (a.1.min.y, a.1.min.x).partial_cmp(&(b.1.min.y, b.1.min.x)).unwrap_or(std::cmp::Ordering::Equal));
    found
}

#[test]
fn every_button_of_the_icon_palette_answers_a_mouse_click() {
    let buttons = add_buttons(&harness());
    assert!(buttons.len() >= 9, "the palette's first rows are found: {}", buttons.len());
    for (label, rect) in buttons.into_iter().take(9) {
        let mut h = harness();
        let before = h.state().doc.scene.len();
        click_at(&mut h, rect.center());
        assert_eq!(h.state().doc.scene.len(), before + 1, "a click on {label:?} at {rect:?} adds its object");
    }
}
