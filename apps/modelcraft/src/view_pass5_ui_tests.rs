//! kittest tests of the UI pass's view stream, slice 5: point and polygon normals and object
//! origins from the Overlays popover, by keyboard; the normals' length field; the status bar when
//! the normals were cut to their bound. (The selection outline was left out; see `view_helpers`.)

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};
use crate::view_header::Overlay;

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

fn cube() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h
}

#[test]
fn point_and_polygon_normals_turn_on_from_the_overlays_by_keyboard() {
    let mut h = cube();
    assert!(crate::view_helpers::normals_of(h.state_mut(), 0).is_empty(), "off by default");
    press(&mut h, "Overlays, Perspective view", Key::Enter);
    press(&mut h, "Point Normals", Key::Space);
    assert!(Overlay::PointNormals.is_on(h.state(), 0));
    assert_eq!(crate::view_helpers::normals_of(h.state_mut(), 0).len(), 8 * 2, "one line per point of the cube");
    press(&mut h, "Polygon Normals", Key::Space);
    assert_eq!(crate::view_helpers::normals_of(h.state_mut(), 0).len(), (8 + 6) * 2, "and one per polygon");
    // One length for both, in the unit of the preferences.
    let field = h.get_by_role_and_label(Role::SpinButton, "Normal length");
    assert!(field.accesskit_node().numeric_value().is_some_and(|v| (v - 0.1).abs() < 1e-6), "0.1 m by default");
    h.get_by_role_and_label(Role::SpinButton, "Normal length").set_value_accesskit(0.5);
    settle(&mut h);
    assert_eq!(h.state().views[0].options.normal_length, Some(0.5));
    let lines = crate::view_helpers::normals_of(h.state_mut(), 0);
    let (a, b) = (glam::Vec3::from(lines[0].pos), glam::Vec3::from(lines[1].pos));
    assert!(((b - a).length() - 0.5).abs() < 1e-4);
    assert_eq!(h.state().views[0].normals_cut, None, "nothing left out");
}

#[test]
fn object_origins_show_for_every_object_from_the_palette() {
    let mut h = cube();
    assert!(!Overlay::Origins.is_on(h.state(), 0), "only the selected object's origin by default");
    palette(&mut h, &crate::actions::Action::ViewSetting(crate::view_header::ViewCmd::Overlay(Overlay::Origins)).label());
    settle(&mut h);
    assert!(Overlay::Origins.is_on(h.state(), 0));
}

#[test]
fn the_status_bar_says_when_normals_were_cut() {
    let mut h = cube();
    h.state_mut().views[0].options.point_normals = true;
    settle(&mut h);
    assert!(h.query_all_by_label_contains("normals drawn").next().is_none(), "a cube is not cut");
    // The status bar is drawn before the views, so it shows what the views noted last frame: a
    // view that had to leave normals out (the cut itself is tested in `view_helpers`).
    h.state_mut().views[0].normals_cut = Some((crate::view_helpers::MAX_NORMAL_LINES, 320_801));
    h.run();
    assert!(h.query_all_by_label_contains("100,000 of 320,801 normals drawn").next().is_some());
}

#[test]
fn there_is_no_selection_outline_box() {
    let mut h = cube();
    press(&mut h, "Overlays, Perspective view", Key::Enter);
    assert!(h.query_all_by_label("Selection Outline").next().is_none(), "left out: the raster has no outline pass");
    assert!(h.query_all_by_label("Wireframe on Selection").next().is_some());
}
