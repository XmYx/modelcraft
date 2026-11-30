//! kittest tests of the polygon edits in `poly_ui` (collapse to a point, poke, spin edges,
//! triangles to quads): each by keyboard through the command palette, as one undo step, and the
//! Mesh menu entries by the accessibility tree.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::ops::polyedit::Elements;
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

fn cube(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Cube");
}

fn undo(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
}

/// An edge inside one flat side (the faces beside it face the same way).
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
fn collapse_an_edge_by_keyboard_and_undo() {
    let mut h = harness();
    cube(&mut h);
    h.key_press(Key::Num3); // edge mode
    h.run();
    h.state_mut().components = [0u32].into_iter().collect();
    palette(&mut h, "Collapse to Point");
    assert!(matches!(&steps(&h)[0], StepOp::CollapseToPoint { elements: Elements::Edges, ids } if ids == &[0]), "{:?}", steps(&h));
    assert_eq!(mesh(&mut h).vertex_count(), 7);
    assert!(h.state().components.is_empty(), "the old indices no longer fit the mesh");
    undo(&mut h);
    assert!(steps(&h).is_empty());
    assert_eq!(mesh(&mut h).vertex_count(), 8);
    // Nothing selected: no step, and the status line says what to do.
    palette(&mut h, "Collapse to Point");
    assert!(steps(&h).is_empty());
    assert!(h.state().status.contains("Select the vertices"), "{}", h.state().status);
}

#[test]
fn poke_every_face_from_object_mode_then_nothing_joins_back() {
    let mut h = harness();
    cube(&mut h);
    palette(&mut h, "Poke Faces");
    assert!(matches!(&steps(&h)[0], StepOp::Poke { faces, .. } if faces.is_empty()));
    assert_eq!(mesh(&mut h).face_count(), 24);
    // Each pair of fan triangles would make a quad with a straight corner: none joins, no step.
    palette(&mut h, "Triangles to Quads");
    assert_eq!(steps(&h).len(), 1);
    assert!(h.state().status.contains("No pair of triangles"), "{}", h.state().status);
    undo(&mut h);
    assert_eq!(mesh(&mut h).face_count(), 6);
}

#[test]
fn triangulate_then_quads_again_by_keyboard() {
    let mut h = harness();
    cube(&mut h);
    palette(&mut h, "Triangulate");
    assert_eq!(mesh(&mut h).face_count(), 12);
    palette(&mut h, "Triangles to Quads");
    assert!(matches!(steps(&h)[1], StepOp::Quadrangulate { .. }), "{:?}", steps(&h));
    let m = mesh(&mut h);
    assert_eq!(m.face_count(), 6);
    assert!((0..6).all(|f| m.face_len(f) == 4));
    undo(&mut h);
    assert_eq!(mesh(&mut h).face_count(), 12);
}

#[test]
fn spin_a_diagonal_by_keyboard() {
    let mut h = harness();
    cube(&mut h);
    palette(&mut h, "Triangulate");
    let m = mesh(&mut h);
    let e = flat_edge(&m);
    let (a, b) = m.edge_vertices(e);
    h.key_press(Key::Num3);
    h.run();
    h.state_mut().components = [e].into_iter().collect();
    palette(&mut h, "Spin Edges");
    assert!(matches!(steps(&h)[1], StepOp::SpinEdges { .. }), "{:?}", steps(&h));
    let out = mesh(&mut h);
    assert!(out.find_edge(a, b).is_none(), "the diagonal turned");
    assert_eq!(out.face_count(), 12);
    // In face mode the command says what it needs and adds nothing.
    h.key_press(Key::Num4);
    h.run();
    palette(&mut h, "Spin Edges");
    assert_eq!(steps(&h).len(), 2);
    assert!(h.state().status.contains("edge mode"), "{}", h.state().status);
}

#[test]
fn the_mesh_menu_lists_the_polygon_edits() {
    // Without an object there is only one node called "Mesh": the menu.
    let mut h = harness();
    h.run();
    h.get_by_label("Mesh").click();
    // The menu opens on the next frame; the edits are in its More Edits submenu.
    h.run();
    h.run();
    h.get_by_label("More Edits").click();
    h.run();
    h.run();
    let shown: Vec<String> = h.query_all_by_role(egui::accesskit::Role::Button).filter_map(|n| n.accesskit_node().label()).collect();
    // A menu item's name is its label, then its shortcut (empty when it has none).
    for label in ["Collapse to Point", "Poke Faces", "Spin Edges", "Triangles to Quads"] {
        assert!(shown.iter().any(|s| s.trim_end() == label), "{label} is not in the menu: {shown:?}");
    }
}
