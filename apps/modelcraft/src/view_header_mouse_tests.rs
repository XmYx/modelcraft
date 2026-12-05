//! kittest tests of the view headers by the mouse: every icon button of a header answers a click
//! (the pointer moves over it, the button goes down in one frame and comes up a few frames later),
//! and the view under the header takes no part in it.
//!
//! The headers' other tests drive them from the keyboard, which a view lying under the buttons
//! does not disturb; these are the ones that fail when a click on a header reaches the view.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::DisplayMode;
use modelcraft_render::Projection;

use crate::app::ModelApp;
use crate::args::Cli;

/// The app with a selected cube, drawn in frames of 1/60 s.
fn harness(quad: bool) -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli { quad, ..Cli::default() });
    let id = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(id);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    steps(&mut h, 8);
    h
}

fn steps(h: &mut Harness<'static, ModelApp>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn canvases() -> [egui::Id; 4] {
    [0usize, 1, 2, 3].map(|i| egui::Id::unique(("viewport", i)))
}

/// Whether the pointer, where it is, hovers a view.
fn over_a_view(h: &Harness<'static, ModelApp>) -> bool {
    h.ctx.interaction_snapshot(|s| canvases().iter().any(|id| s.hovered.contains(id)))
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

fn click(h: &mut Harness<'static, ModelApp>, name: &str) {
    let at = h.get_by_label(name).rect().center();
    click_at(h, at);
}

fn shows(h: &Harness<'static, ModelApp>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

const VIEWS: [&str; 4] = ["Perspective", "Front", "Right", "Top"];

#[test]
fn the_shading_toggles_of_every_header_answer_a_mouse_click() {
    for (i, view) in VIEWS.iter().enumerate() {
        let mut h = harness(true);
        // Another view is the active one, so the click also has to make this one active.
        h.state_mut().active_view = (i + 1) % 4;
        steps(&mut h, 4);
        click(&mut h, &format!("Wireframe, {view} view"));
        let app = h.state();
        assert_eq!(app.views[i].options.display, Some(DisplayMode::Wireframe), "a click shades the {view} view as wireframe");
        assert_eq!(app.active_view, i, "the {view} view is the active one after a click on its header");
        for other in (0..4).filter(|o| *o != i) {
            assert_eq!(app.views[other].options.display, None, "view {other} keeps its shading");
        }
        // A second click goes back to the scene's shading.
        click(&mut h, &format!("Wireframe, {view} view"));
        assert_eq!(h.state().views[i].options.display, None, "a second click on the {view} toggle follows the scene again");
    }
}

#[test]
fn the_header_of_a_single_view_answers_a_mouse_click() {
    let mut h = harness(false);
    click(&mut h, "Flat, Perspective view");
    assert_eq!(h.state().views[0].options.display, Some(DisplayMode::Flat));
    click(&mut h, "Orthographic, Perspective view");
    assert!(h.state().views[0].camera.projection == Projection::Orthographic, "the projection toggle answers a click");
    click(&mut h, "Orthographic, Orthographic view");
    assert!(h.state().views[0].camera.projection == Projection::Perspective, "and a second click goes back");
    let before = h.state().views[0].camera.eye();
    h.state_mut().views[0].camera.zoom(3.0);
    steps(&mut h, 2);
    let moved = h.state().views[0].camera.eye();
    assert_ne!(moved, before, "the camera was moved away");
    click(&mut h, "Frame, Perspective view");
    assert_ne!(h.state().views[0].camera.eye(), moved, "Frame answers a click and frames the selection");
    click(&mut h, "Back to Four Views, Perspective view");
    assert!(h.state().quad, "Back to Four Views answers a click");
    click(&mut h, "Show This View Alone, Front view");
    assert!(!h.state().quad, "Show This View Alone answers a click");
    assert_eq!(h.state().active_view, 1, "and shows the view it was clicked in");
}

#[test]
fn the_menus_of_a_header_open_by_a_mouse_click() {
    for (quad, view) in [(false, "Perspective"), (true, "Front"), (true, "Top")] {
        for (button, row) in [("Look", "Clay"), ("Overlays", "Statistics"), ("More", "Reset Camera")] {
            let mut h = harness(quad);
            assert!(!egui::Popup::is_any_open(&h.ctx), "nothing is open before the click");
            click(&mut h, &format!("{button}, {view} view"));
            assert!(egui::Popup::is_any_open(&h.ctx), "a click opens {button} of the {view} view");
            assert!(shows(&h, row), "{button} of the {view} view shows {row}");
        }
    }
    // A row of an open menu answers the mouse too.
    let mut h = harness(false);
    click(&mut h, "Look, Perspective view");
    let at = h.get_by_role_and_label(Role::RadioButton, "Clay").rect().center();
    click_at(&mut h, at);
    assert!(h.state().views[0].options.look == modelcraft_render::gpu::Look::Clay, "the Look menu's row sets the look");
}

#[test]
fn no_button_of_a_header_has_the_view_under_it() {
    for quad in [false, true] {
        let mut h = harness(quad);
        let buttons: Vec<(String, egui::Pos2)> = h
            .query_all(By::new().predicate(|n| n.role() == Role::Button))
            .filter(|n| n.accesskit_node().raw_bounds().is_some())
            .filter_map(|n| {
                let label = n.accesskit_node().label().unwrap_or_default();
                let of_a_header = VIEWS.iter().any(|v| label.ends_with(&format!(", {v} view")) || label == format!("{v} view menu"));
                of_a_header.then(|| (label, n.rect().center()))
            })
            .collect();
        assert!(buttons.len() >= if quad { 40 } else { 10 }, "the headers' buttons are found: {}", buttons.len());
        for (label, at) in buttons {
            h.event(egui::Event::PointerMoved(at));
            steps(&mut h, 3);
            assert!(!over_a_view(&h), "the pointer over {label:?} does not hover the view under the header");
        }
    }
}

#[test]
fn a_click_on_the_empty_part_of_a_header_leaves_the_view_alone() {
    let mut h = harness(true);
    let cube = h.state().selection.clone();
    h.state_mut().active_view = 0;
    steps(&mut h, 4);
    // Between the Overlays button and the navigation buttons of the Front view's header.
    let left = h.get_by_label("Overlays, Front view").rect();
    let right = h.get_by_label("Orbit, Front view").rect();
    assert!(right.left() - left.right() > 30.0, "the header has an empty stretch at this size");
    let at = egui::pos2((left.right() + right.left()) * 0.5, left.center().y);
    click_at(&mut h, at);
    assert_eq!(h.state().selection, cube, "a click on the header's empty part keeps the selection");
    assert_eq!(h.state().active_view, 0, "and does not reach the view under it");
    // The view itself still answers: a click just under the header makes it the active one.
    let view = h.get_by_label_contains("Viewport, Front").rect();
    click_at(&mut h, egui::pos2(view.left() + 12.0, view.top() + crate::view_header::HEADER_H + 12.0));
    assert_eq!(h.state().active_view, 1, "a click under the header reaches the view");
}
