//! kittest tests of edge creases and hard edges: set by keyboard from the palette, the crease
//! number edited live in the options window, one undo step each.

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

/// A cube in edge mode with the four edges around its top selected.
fn cube_top(h: &mut Harness<'static, ModelApp>) -> Vec<u32> {
    h.run();
    palette(h, "Add Cube");
    h.key_press(Key::Num3);
    h.run();
    let m = mesh(h);
    let top: Vec<u32> = (0..m.edge_count() as u32)
        .filter(|e| {
            let (a, b) = m.edge_vertices(*e);
            m.position(a).y > 0.5 && m.position(b).y > 0.5
        })
        .collect();
    assert_eq!(top.len(), 4);
    h.state_mut().components = top.iter().copied().collect();
    h.run();
    top
}

#[test]
fn set_crease_by_keyboard_live_and_one_undo_step() {
    let mut h = harness();
    let top = cube_top(&mut h);
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Set Crease…");
    assert!(h.state().modeling.is_open());
    assert!(h.get_by_label("Crease (tool options)").is_focused());
    for _ in 0..10 {
        h.key_press(Key::Backspace);
    }
    h.event(egui::Event::Text("2.5".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!((mesh(&mut h).edge_crease(top[0]) - 2.5).abs() < 1e-6, "the mesh follows the number");
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run();
    assert!(matches!(&steps(&h)[0], StepOp::SetCrease { crease, edges } if (crease - 2.5).abs() < 1e-6 && edges.len() == 4));
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(steps(&h).is_empty());
    assert!(!mesh(&mut h).has_edge_tags());
}

#[test]
fn hard_and_soft_edges_by_keyboard() {
    let mut h = harness();
    let top = cube_top(&mut h);
    palette(&mut h, "Mark Hard Edges");
    assert!(matches!(&steps(&h)[0], StepOp::SetHard { hard: true, .. }));
    assert!(mesh(&mut h).edge_hard(top[0]));
    h.state_mut().components = top.iter().copied().collect();
    palette(&mut h, "Mark Soft Edges");
    assert!(!mesh(&mut h).has_edge_tags());
    // Outside edge mode the commands say what they need.
    h.key_press(Key::Num1);
    h.run();
    palette(&mut h, "Clear Crease");
    assert_eq!(steps(&h).len(), 2);
    assert!(h.state().status.contains("edge mode"), "{}", h.state().status);
}
