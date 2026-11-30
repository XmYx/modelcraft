//! kittest tests of Slide, Smooth Vertices and Relax Vertices: started from the palette by
//! keyboard, edited live in the options window, applied as one undo step or taken back with
//! Escape.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::slide::SlideOf;
use modelcraft_engine::scene::{ObjectId, StepOp};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn steps(h: &Harness<'static, ModelApp>) -> Vec<StepOp> {
    let id = h.state().selection[0];
    h.state().doc.scene.get(id).unwrap().steps().iter().map(|s| s.op.clone()).collect()
}

fn mesh(h: &mut Harness<'static, ModelApp>) -> std::sync::Arc<PolyMesh> {
    let id: ObjectId = h.state().selection[0];
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn type_text(h: &mut Harness<'static, ModelApp>, text: &str) {
    for _ in 0..10 {
        h.key_press(Key::Backspace);
    }
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
}

fn type_number(h: &mut Harness<'static, ModelApp>, text: &str) {
    type_text(h, text);
    h.key_press(Key::Enter);
    h.run();
}

fn apply(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
}

fn undo(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
}

/// An edge inside one flat side of the mesh.
fn flat_edge(m: &PolyMesh) -> u32 {
    (0..m.edge_count() as u32)
        .find(|e| {
            let hh = m.edge_half_edge(*e);
            let (f1, f2) = (m.face_of(hh), m.face_of(m.twin(hh)));
            f1 != u32::MAX && f2 != u32::MAX && m.face_normal(f1).dot(m.face_normal(f2)) > 0.99
        })
        .expect("a flat inner edge")
}

#[test]
fn slide_an_edge_by_keyboard_live_and_as_one_undo_step() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plane");
    let before = mesh(&mut h);
    let e = flat_edge(&before);
    h.key_press(Key::Num3);
    h.run();
    h.state_mut().components = [e].into_iter().collect();
    h.run();
    let undo_len = h.state().doc.undo.len();
    palette(&mut h, "Slide…");
    assert!(h.state().modeling.is_open());
    assert!(h.get_by_label("Slide amount (tool options)").is_focused(), "typing starts at once");
    type_number(&mut h, "0.5");
    assert!(matches!(&steps(&h)[0], StepOp::Slide { of: SlideOf::Edges, amount, .. } if (amount - 0.5).abs() < 1e-6), "{:?}", steps(&h));
    let (a, _) = before.edge_vertices(e);
    let moved = mesh(&mut h);
    assert!(moved.position(a).distance(before.position(a)) > 1e-3, "the view follows the number");
    assert_eq!(moved.face_count(), before.face_count());
    apply(&mut h);
    assert!(!h.state().modeling.is_open());
    assert_eq!(h.state().doc.undo.len(), undo_len + 1, "one undo step");
    undo(&mut h);
    assert!(steps(&h).is_empty());
    assert_eq!(*mesh(&mut h), *before);
    assert_eq!(h.state().modeling.slide_amount, 0.5, "the amount is kept for the next slide");
}

#[test]
fn slide_a_vertex_picks_its_edge_by_number() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plane");
    let before = mesh(&mut h);
    let v = (0..before.vertex_count() as u32).find(|v| !before.is_boundary_vertex(*v)).unwrap();
    h.key_press(Key::Num2);
    h.run();
    h.state_mut().components = [v].into_iter().collect();
    h.run();
    palette(&mut h, "Slide…");
    // Tab finishes the amount and moves on to the edge number.
    type_text(&mut h, "1");
    h.key_press(Key::Tab);
    h.run();
    assert!(h.get_by_label("Along edge (tool options)").is_focused());
    let to_first = mesh(&mut h).position(v);
    type_number(&mut h, "1");
    assert!(matches!(&steps(&h)[0], StepOp::Slide { of: SlideOf::Vertices, rail: 1, .. }), "{:?}", steps(&h));
    let to_second = mesh(&mut h).position(v);
    assert!(to_first.distance(to_second) > 1e-3, "another edge, another place");
    let around: Vec<u32> = before.vertex_neighbors(v).collect();
    assert!(to_second.distance(before.position(around[1])) < 1e-4);
    // Escape takes the whole slide back.
    h.key_press(Key::Escape);
    h.run();
    assert!(steps(&h).is_empty());
}

#[test]
fn smooth_and_relax_the_whole_mesh_from_object_mode() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let (lo, hi) = mesh(&mut h).bounds();
    palette(&mut h, "Smooth Vertices…");
    assert!(h.get_by_label("Iterations (tool options)").is_focused());
    type_number(&mut h, "4");
    apply(&mut h);
    let StepOp::SmoothVertices { verts, options } = &steps(&h)[0] else { panic!("{:?}", steps(&h)) };
    assert!(verts.is_empty());
    assert_eq!(options.iterations, 4);
    assert!(!options.relax);
    let (slo, shi) = mesh(&mut h).bounds();
    assert!((shi - slo).max_element() < (hi - lo).max_element(), "smoothing shrinks the cube");
    undo(&mut h);
    palette(&mut h, "Relax Vertices…");
    h.get_by_label("Keep the shape (relax) (tool options)");
    apply(&mut h);
    assert!(matches!(&steps(&h)[0], StepOp::SmoothVertices { options, .. } if options.relax), "{:?}", steps(&h));
}

#[test]
fn slide_without_a_selection_says_what_it_needs() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Slide…");
    assert!(!h.state().modeling.is_open());
    assert!(steps(&h).is_empty());
    assert!(h.state().status.contains("Slide needs"), "{}", h.state().status);
}
