//! kittest tests of cloning a spline generator and of the Along a Spline clone layout, driven by
//! the command palette, the keyboard and the accessibility tree.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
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

fn clone_count(h: &mut Harness<'static, ModelApp>) -> usize {
    let id = h.state().selection[0];
    let state = h.state_mut();
    state.doc.eval.evaluate(&state.doc.scene, id).instances.map_or(0, |i| i.clones.len())
}

#[test]
fn a_selected_spline_generator_becomes_the_clone_source() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Rectangle Spline");
    palette(&mut h, "Add Revolve");
    let revolve = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(revolve).unwrap().kind, ObjectKind::SplineGenerator { .. }));
    palette(&mut h, "Add Grid Clones");
    let g = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(g).unwrap().kind, ObjectKind::Cloner { .. }));
    assert_eq!(h.state().doc.scene.get(revolve).unwrap().parent, Some(g), "the revolve is the source");
    assert_eq!(clone_count(&mut h), 16);
    h.run();
    h.get_by_label("16 clones of one mesh");
}

#[test]
fn clones_go_along_a_selected_spline_and_their_range_is_set_by_number() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Circle Spline");
    let circle = h.state().selection[0];
    palette(&mut h, "Add Along a Spline Clones");
    let g = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(g).unwrap().kind, ObjectKind::Cloner { target: Some(t), .. } if t == circle));
    assert_eq!(clone_count(&mut h), 10);
    h.run();
    h.get_by_label("10 clones of one mesh");
    h.get_by_role_and_label(Role::CheckBox, "Turn along the curve");
    // The target combo lists splines for this layout.
    h.get_by_role_and_label(Role::ComboBox, "Target object");
    // Half the curve, by number: one undo step.
    let before = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "End along the spline").set_value_accesskit(0.5);
    h.run();
    h.run();
    assert_eq!(h.state().doc.undo.len(), before + 1);
    let state = h.state_mut();
    let inst = state.doc.eval.evaluate(&state.doc.scene, g).instances.unwrap();
    let first = inst.clones.instances[0].matrix.w_axis.truncate();
    let last = inst.clones.instances[9].matrix.w_axis.truncate();
    assert!((first + last).length() < 2e-2, "half way round a circle ends opposite the start: {first} {last}");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    let state = h.state_mut();
    let inst = state.doc.eval.evaluate(&state.doc.scene, g).instances.unwrap();
    assert!((inst.clones.instances[0].matrix.w_axis.truncate() + inst.clones.instances[9].matrix.w_axis.truncate()).length() > 1e-2);
}
