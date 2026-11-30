//! kittest tests of Bridge Edge Loops and Grid Fill: by keyboard from the palette, the options
//! edited live, one undo step each.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::mesh::PolyMesh;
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

fn borders(m: &PolyMesh) -> Vec<u32> {
    (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).collect()
}

/// A cube with its top and bottom faces deleted: two square holes.
fn open_box(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Cube");
    let m = mesh(h);
    let caps: Vec<u32> = (0..m.face_count() as u32).filter(|f| m.face_normal(*f).y.abs() > 0.9).collect();
    assert_eq!(caps.len(), 2);
    let id = h.state().selection[0];
    h.state_mut().run(modelcraft_engine::Command::AddStep { id, op: StepOp::DeleteFaces { faces: caps } });
    h.key_press(Key::Num3);
    h.run();
}

#[test]
fn grid_fill_one_hole_by_keyboard() {
    let mut h = harness();
    open_box(&mut h);
    let m = mesh(&mut h);
    let top = borders(&m).into_iter().find(|e| m.position(m.edge_vertices(*e).0).y > 0.5).unwrap();
    h.state_mut().components = [top].into_iter().collect();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Grid Fill…");
    assert!(h.get_by_label("Corner offset (tool options)").is_focused());
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(matches!(steps(&h).last(), Some(StepOp::GridFill { .. })), "{:?}", steps(&h));
    assert_eq!(borders(&mesh(&mut h)).len(), 4, "the top is closed, the bottom still open");
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(borders(&mesh(&mut h)).len(), 8);
}

/// A hollow tube without its rings at the ends: four border loops (outer and inner, top and bottom).
fn open_tube(h: &mut Harness<'static, ModelApp>) {
    use modelcraft_engine::scene::Primitive;
    h.run();
    palette(h, "Add Tube");
    let id = h.state().selection[0];
    let primitive = Primitive::Tube { radius: 1.0, inner_radius: 0.5, height: 2.0, sides: 8, rings: 1, caps: false };
    h.state_mut().run(modelcraft_engine::Command::SetPrimitive { id, primitive });
    h.key_press(Key::Num3);
    h.run();
}

#[test]
fn bridge_the_two_top_rims_of_a_tube_by_keyboard_with_rows() {
    let mut h = harness();
    open_tube(&mut h);
    let m = mesh(&mut h);
    assert_eq!(borders(&m).len(), 32);
    let top = |inner: bool| {
        borders(&m)
            .into_iter()
            .find(|e| {
                let p = m.position(m.edge_vertices(*e).0);
                p.y > 0.5 && (p.length() < 1.3) == inner
            })
            .unwrap()
    };
    h.state_mut().components = [top(false), top(true)].into_iter().collect();
    let faces = m.face_count();
    palette(&mut h, "Bridge Edge Loops…");
    assert!(h.get_by_label("Rows (tool options)").is_focused());
    for _ in 0..4 {
        h.key_press(Key::Backspace);
    }
    h.event(egui::Event::Text("2".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(matches!(steps(&h).last(), Some(StepOp::BridgeLoops { segments: 2, .. })), "{:?}", steps(&h));
    let out = mesh(&mut h);
    assert_eq!(out.face_count(), faces + 16, "two rows of eight close the top ring");
    assert_eq!(borders(&out).len(), 16, "the bottom rims are still open");
    // Outside edge mode the command says what it needs.
    h.key_press(Key::Num1);
    h.run();
    palette(&mut h, "Bridge Edge Loops…");
    assert!(h.state().status.contains("edge mode"), "{}", h.state().status);
}
