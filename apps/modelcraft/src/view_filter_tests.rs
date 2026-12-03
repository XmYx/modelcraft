//! kittest tests of each view's Filter and Panel menus: a filter hides a kind of thing in that
//! view only (drawing and picking), and the Panel menu switches between one and four views.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::view_header::Part;

fn harness(quad: bool) -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli { quad, ..Cli::default() });
    let id = app.doc.execute(modelcraft_engine::Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(id);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h
}

fn press(h: &mut Harness<'static, ModelApp>, name: &str, key: Key) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(key);
    h.run();
    h.run();
}

#[test]
fn a_filter_hides_a_kind_in_its_own_view_only() {
    let mut h = harness(true);
    press(&mut h, "Filter menu of the Right view", Key::Enter);
    press(&mut h, "Meshes, generators and clones", Key::Space);
    let app = h.state();
    assert!(!crate::view_header::shows(app, 2, Part::Geometry));
    for i in [0, 1, 3] {
        assert!(crate::view_header::shows(app, i, Part::Geometry), "view {i} keeps its meshes");
    }
    press(&mut h, "Show Everything", Key::Enter);
    assert!(crate::view_header::shows(h.state(), 2, Part::Geometry));
}

#[test]
fn the_panel_menu_switches_between_one_and_four_views() {
    let mut h = harness(true);
    assert!(h.state().quad);
    press(&mut h, "Panel menu of the Top view", Key::Enter);
    press(&mut h, "Show This View Alone", Key::Enter);
    assert!(!h.state().quad);
    assert_eq!(h.state().active_view, 3, "the Top view is the one left");
    press(&mut h, "Panel menu of the Top view", Key::Enter);
    h.get_by_role_and_label(Role::RadioButton, "Four Views").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().quad);
}
