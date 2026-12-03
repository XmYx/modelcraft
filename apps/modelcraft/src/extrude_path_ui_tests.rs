//! UI tests of Extrude Along Spline (Mesh ▸ Add Geometry and the palette) and of extruding
//! vertices with Extrude: the options window by keyboard, picking the spline, one undo step.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::{ObjectId, StepOp};
use modelcraft_engine::spline::SplineCommand;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn steps(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<StepOp> {
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn faces(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> usize {
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh.face_count()
}

fn add_spline(h: &mut Harness<'static, ModelApp>, kind: &str) -> ObjectId {
    let st = h.state_mut();
    st.doc.execute(Command::Spline(SplineCommand::Add { kind: kind.into(), parent: None, name: None })).unwrap().created[0]
}

/// A cube in face mode with its top face selected.
fn cube_top(h: &mut Harness<'static, ModelApp>) -> (ObjectId, u32) {
    h.run();
    palette(h, "Add Cube");
    h.key_press(Key::Num4);
    h.run();
    let id = h.state().selection[0];
    let st = h.state_mut();
    let m = st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh;
    let top = (0..m.face_count() as u32).find(|f| m.face_normal(*f).y > 0.9).unwrap();
    st.components = [top].into_iter().collect();
    h.run();
    (id, top)
}

/// Replace a focused number field's text and finish it with Tab.
fn type_and_tab(h: &mut Harness<'static, ModelApp>, text: &str) {
    for _ in 0..10 {
        h.key_press(Key::Backspace);
    }
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Tab);
    h.run();
}

#[test]
fn extrude_along_spline_by_keyboard_picks_a_spline_and_makes_one_undo_step() {
    let mut h = harness();
    let helix = add_spline(&mut h, "helix");
    let arc = add_spline(&mut h, "arc");
    let (id, _) = cube_top(&mut h);
    let before = h.state().doc.undo.len();
    palette(&mut h, "Extrude Along Spline");
    assert!(h.state().modeling.is_open(), "{}", h.state().status);
    assert!(matches!(steps(&h, id).last(), Some(StepOp::ExtrudeAlongPath { segments: 12, .. })), "{:?}", steps(&h, id));
    assert_eq!(faces(&mut h, id), 6 + 4 * 12, "previewed live");
    // The first number has the keyboard; Tab walks Segments, Twist, Scale at the end.
    assert!(h.get_by_label("Segments (tool options)").is_focused());
    type_and_tab(&mut h, "6");
    assert!(h.get_by_label("Twist (degrees) (tool options)").is_focused());
    type_and_tab(&mut h, "90");
    assert!(h.get_by_label("Scale at the end (tool options)").is_focused());
    type_and_tab(&mut h, "0.5");
    let Some(StepOp::ExtrudeAlongPath { segments, twist, taper, .. }) = steps(&h, id).last().cloned() else { panic!() };
    assert_eq!(segments, 6);
    assert!((twist - 90.0).abs() < 1e-4 && (taper - 0.5).abs() < 1e-4);
    assert_eq!(faces(&mut h, id), 6 + 4 * 6);
    // No spline was selected: the first one was taken. Each spline is a radio button in the window.
    let helix_name = h.state().doc.scene.get(helix).unwrap().name.clone();
    let arc_name = h.state().doc.scene.get(arc).unwrap().name.clone();
    assert!(h.get_by_label(&format!("Spline: {helix_name} (tool options)")).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
    let path_of = |h: &Harness<'static, ModelApp>| match steps(h, id).last() {
        Some(StepOp::ExtrudeAlongPath { path, .. }) => path.clone(),
        other => panic!("{other:?}"),
    };
    let helix_path = path_of(&h);
    // Picking the other spline by keyboard takes the step again from it, with the same numbers.
    h.get_by_label(&format!("Spline: {arc_name} (tool options)")).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().modeling.is_open());
    assert_ne!(path_of(&h), helix_path);
    assert!(matches!(steps(&h, id).last(), Some(StepOp::ExtrudeAlongPath { segments: 6, .. })));
    assert_eq!(steps(&h, id).len(), 1, "the first take was replaced, not stacked");
    assert!(h.get_by_label(&format!("Spline: {arc_name} (tool options)")).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
    // Shift+Enter applies: one undo step, which one undo takes back.
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(!h.state().modeling.is_open());
    assert_eq!(h.state().doc.undo.len(), before + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(steps(&h, id).is_empty());
}

#[test]
fn extrude_along_spline_explains_what_it_needs() {
    let mut h = harness();
    let (id, _) = cube_top(&mut h);
    // No spline in the scene.
    palette(&mut h, "Extrude Along Spline");
    assert!(!h.state().modeling.is_open());
    assert!(steps(&h, id).is_empty());
    assert!(h.state().status.contains("spline"), "{}", h.state().status);
    // No faces selected.
    add_spline(&mut h, "arc");
    h.state_mut().selection = vec![id];
    h.state_mut().components.clear();
    h.run();
    palette(&mut h, "Extrude Along Spline");
    assert!(steps(&h, id).is_empty());
    assert!(h.state().status.contains("faces"), "{}", h.state().status);
}

#[test]
fn extrude_in_vertex_mode_pulls_a_spike() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.key_press(Key::Num2);
    h.run();
    let id = h.state().selection[0];
    h.state_mut().components = [0u32].into_iter().collect();
    h.run();
    let before = h.state().doc.undo.len();
    h.key_press_modifiers(Modifiers::SHIFT, Key::E);
    h.run();
    assert!(h.state().modeling.is_open());
    assert!(matches!(steps(&h, id).last(), Some(StepOp::ExtrudeVertices { .. })), "{:?}", steps(&h, id));
    assert!(h.get_by_label("Width (tool options)").is_focused());
    type_and_tab(&mut h, "0.3");
    assert!(h.get_by_label("Distance (tool options)").is_focused());
    type_and_tab(&mut h, "0.8");
    assert!(
        matches!(steps(&h, id).last(), Some(StepOp::ExtrudeVertices { width, distance, .. }) if (width - 0.3).abs() < 1e-5 && (distance - 0.8).abs() < 1e-5)
    );
    assert_eq!(faces(&mut h, id), 9, "three faces met at the corner: three spike triangles");
    h.get_by_label("Apply").click();
    h.run();
    assert_eq!(h.state().doc.undo.len(), before + 1);
}
