//! Keyboard and accessibility-tree tests of the Quad Remesh window's density, spline guide,
//! progress and stop controls (egui_kittest).

use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::quad_remesh::DensitySource;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{Command, SplineCommand};

use crate::app::ModelApp;
use crate::quad_remesh_ui_tests::wait;
use crate::ui_tests::{harness, palette};

/// A circle spline, then a quad sphere (selected), and the Quad Remesh window open.
fn open_with_a_spline() -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    let ring = h.state_mut().doc.execute(Command::Spline(SplineCommand::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    palette(&mut h, "Add Quad sphere");
    palette(&mut h, "Quad Remesh");
    h.run();
    assert!(h.state().quad_remesh.is_some(), "the window opens: {}", h.state().status);
    (h, ring)
}

/// Move the keyboard focus to a control and press Space on it.
fn space(h: &mut Harness<'static, ModelApp>, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).focus();
    h.run();
    assert!(h.get_by_role_and_label(role, name).is_focused(), "{name} takes the focus");
    h.key_press(Key::Space);
    h.run();
}

fn toggled(h: &Harness<'static, ModelApp>, role: Role, name: &str) -> Option<Toggled> {
    h.get_by_role_and_label(role, name).accesskit_node().toggled()
}

#[test]
fn density_and_spline_controls_are_named_and_reach_the_command_by_keyboard() {
    let (mut h, ring) = open_with_a_spline();
    // Every new control is there, named after its visible label.
    assert_eq!(toggled(&h, Role::CheckBox, "Face size by region"), Some(Toggled::False));
    for name in ["Density from the sculpt mask", "Density from vertex colours"] {
        assert!(h.get_by_role_and_label(Role::RadioButton, name).accesskit_node().is_disabled(), "{name} waits for the density check box");
    }
    h.get_by_role_and_label(Role::SpinButton, "Density strength");
    h.get_by_role_and_label(Role::SpinButton, "Density range");
    h.get_by_role_and_label(Role::CheckBox, "Invert density");
    assert_eq!(toggled(&h, Role::CheckBox, "Follow Circle"), Some(Toggled::False), "the spline is listed, not yet followed");
    // Turn the density on, pick the vertex colours, invert, and follow the spline: all by Space.
    space(&mut h, Role::CheckBox, "Face size by region");
    assert_eq!(toggled(&h, Role::CheckBox, "Face size by region"), Some(Toggled::True));
    assert!(!h.get_by_role_and_label(Role::RadioButton, "Density from vertex colours").accesskit_node().is_disabled());
    space(&mut h, Role::RadioButton, "Density from vertex colours");
    space(&mut h, Role::CheckBox, "Invert density");
    space(&mut h, Role::CheckBox, "Follow Circle");
    assert_eq!(toggled(&h, Role::CheckBox, "Follow Circle"), Some(Toggled::True));
    h.get_by_role_and_label(Role::SpinButton, "Density strength").set_value_accesskit(0.5);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Density range").set_value_accesskit(3.0);
    h.run();
    match h.state().quad_remesh.as_ref().unwrap().command() {
        Command::QuadRemesh { density: Some(d), guide_splines, .. } => {
            assert_eq!(d.source, DensitySource::VertexColor);
            assert!(d.invert);
            assert!((d.strength - 0.5).abs() < 1e-6 && (d.range - 3.0).abs() < 1e-6, "{d:?}");
            assert!(d.weights.is_empty());
            assert_eq!(guide_splines, vec![ring]);
        }
        other => panic!("{other:?}"),
    }
    // The sphere has no vertex colours: the remesh is refused with a message, the window stays.
    let n = h.state().doc.scene.len();
    h.get_by_role_and_label(Role::Button, "Remesh").click();
    h.run();
    assert!(h.state().status.contains("vertex colours"), "{}", h.state().status);
    assert!(h.state().quad_remesh.as_ref().is_some_and(|w| !w.busy()));
    // Nor a sculpt mask.
    space(&mut h, Role::RadioButton, "Density from the sculpt mask");
    h.get_by_role_and_label(Role::Button, "Remesh").click();
    h.run();
    assert!(h.state().status.contains("sculpt mask"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.len(), n);
    // Without the density, the spline alone guides the remesh: one new object.
    space(&mut h, Role::CheckBox, "Face size by region");
    h.get_by_role_and_label(Role::SpinButton, "Target faces").set_value_accesskit(300.0);
    h.run();
    h.get_by_role_and_label(Role::Button, "Remesh").click();
    h.run();
    wait(&mut h);
    assert!(h.state().status.starts_with("Quad Remesh: ") && h.state().status.contains("% quads"), "{}", h.state().status);
    assert_eq!(h.state().doc.scene.len(), n + 1);
    assert!(h.state().quad_remesh.is_none(), "remeshing closes the window");
}

#[test]
fn a_long_remesh_shows_named_progress_and_escape_stops_it() {
    let (mut h, _) = open_with_a_spline();
    let n = h.state().doc.scene.len();
    // Many faces: long enough to watch and stop. (60 000 went past the remesh's sampling
    // limit and failed before Escape was seen; 20 000 samples about a third as many triangles.)
    h.get_by_role_and_label(Role::SpinButton, "Target faces").set_value_accesskit(20_000.0);
    h.run();
    h.get_by_role_and_label(Role::Button, "Remesh").click();
    h.run();
    assert!(h.state().quad_remesh.as_ref().is_some_and(|w| w.busy()), "{}", h.state().status);
    h.run();
    let bar = h.get_by_role(Role::ProgressIndicator);
    assert!(bar.accesskit_node().label().is_some_and(|l| l.starts_with("Quad Remesh progress")), "{:?}", bar.accesskit_node().label());
    assert!(h.get_by_role_and_label(Role::Button, "Remesh").accesskit_node().is_disabled(), "no second run while one runs");
    assert!(!h.get_by_role_and_label(Role::Button, "Stop").accesskit_node().is_disabled());
    assert!(h.get_by_role_and_label(Role::SpinButton, "Target faces").accesskit_node().is_disabled(), "settings wait for the run");
    // Escape stops it; nothing is made and the window stays for another try.
    h.key_press(Key::Escape);
    wait(&mut h);
    assert_eq!(h.state().status, "Quad Remesh stopped; nothing was made");
    assert_eq!(h.state().doc.scene.len(), n);
    assert!(h.state().quad_remesh.as_ref().is_some_and(|w| !w.busy()));
    assert!(!h.get_by_role_and_label(Role::Button, "Remesh").accesskit_node().is_disabled());
    // Escape again closes it.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().quad_remesh.is_none());
}
