//! UI tests for topological symmetry: find the pairs by keyboard (Shift+X, the palette, the
//! Sculpt menu entry's action), toggle the mode with Alt+X, and a stroke on a mesh bent on one
//! side that lands on the partner vertices.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use modelcraft_engine::Command;

use crate::app::{ModelApp, SelectMode};
use crate::ui_tests::{harness, palette};

/// A sheet of `n × n` quads in the XY plane, its right half bent back about the seam x = 0.
fn bent_sheet(n: u32) -> (Vec<[f32; 3]>, Vec<Vec<u32>>) {
    let k = n + 1;
    let (s, c) = 1.0f32.sin_cos();
    let mut pos = Vec::new();
    for j in 0..k {
        for i in 0..k {
            let (x, y) = (-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * j as f32 / n as f32);
            pos.push(if x > 0.0 { [x * c, y, -x * s] } else { [x, y, 0.0] });
        }
    }
    let faces = (0..n).flat_map(|j| (0..n).map(move |i| i + j * k)).map(|v| vec![v, v + 1, v + 1 + k, v + k]).collect();
    (pos, faces)
}

fn add_sheet(h: &mut Harness<'static, ModelApp>, faces_edit: impl FnOnce(&mut Vec<Vec<u32>>)) {
    let (positions, mut faces) = bent_sheet(16);
    faces_edit(&mut faces);
    assert!(h.state_mut().run(Command::AddMesh { name: Some("Sheet".into()), parent: None, positions, faces }));
    h.run();
}

fn sculpt(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    assert!(h.state().doc.sculpt.is_some());
}

fn checkbox(h: &Harness<'static, ModelApp>) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, "Topological symmetry").accesskit_node().toggled()
}

fn dab_at(h: &mut Harness<'static, ModelApp>, center: Vec3) {
    // What the viewport does when a stroke starts and ends (with the app's brush).
    crate::sculpt_topo_ui::check_before_stroke(h.state_mut());
    let mut brush = h.state().brush.clone();
    brush.radius = 0.35;
    assert!(h.state_mut().doc.stroke_begin(brush));
    h.state_mut().doc.stroke_dab(modelcraft_engine::sculpt::Dab { center, view_dir: -Vec3::Z, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
    h.state_mut().doc.stroke_end();
    h.run();
}

#[test]
fn shift_x_finds_pairs_and_a_stroke_mirrors_onto_the_bent_side() {
    let mut h = harness();
    h.run();
    add_sheet(&mut h, |_| {});
    sculpt(&mut h);
    assert_eq!(checkbox(&h), Some(Toggled::False));
    // No edge selected: the X plane is searched.
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run();
    assert!(h.state().status.starts_with("Topological symmetry on"), "{}", h.state().status);
    assert!(h.state().status.contains("17 on the seam"), "{}", h.state().status);
    assert!(h.state().brush.symmetry.topo.is_some());
    assert_eq!(checkbox(&h), Some(Toggled::True));
    h.get_by_label_contains("Paired from the edge");
    let before = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    dab_at(&mut h, Vec3::new(-0.5, 0.0, 0.0));
    let after = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    let k = 17;
    let (left, right) = (4 + 8 * k, 12 + 8 * k);
    let (dl, dr) = (after[left] - before[left], after[right] - before[right]);
    assert!(dl.z > 1e-3, "the stroke raised the left side");
    assert!((dr.length() - dl.length()).abs() < 1e-4 && dr.normalize().dot(Vec3::new(1.0f32.sin(), 0.0, 1.0f32.cos())) > 0.999, "{dr}");
    // One undo step for the stroke and its mirror.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before);
    // Alt+X turns the mode off, the palette entry turns it on again.
    h.key_press_modifiers(Modifiers::ALT, Key::X);
    h.run();
    assert_eq!(h.state().status, "Topological symmetry off");
    assert_eq!(checkbox(&h), Some(Toggled::False));
    palette(&mut h, "Toggle Topological Symmetry");
    assert!(h.state().brush.symmetry.topo.is_some(), "{}", h.state().status);
}

#[test]
fn the_selected_edge_is_the_seed_and_an_asymmetric_mesh_says_how_many_failed() {
    let mut h = harness();
    h.run();
    add_sheet(&mut h, |_| {});
    // Select the seam edge between rows 3 and 4 in edge mode, then open Sculpt.
    let id = h.state().active_mesh().unwrap();
    let st = h.state_mut();
    let m = st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh;
    let (a, b) = (8 + 3 * 17, 8 + 4 * 17);
    let e = m.find_edge(a, b).unwrap();
    h.state_mut().mode = SelectMode::Edge;
    h.state_mut().components = [e].into_iter().collect();
    sculpt(&mut h);
    palette(&mut h, "Find Pairs from the Selected Edge");
    let seed = h.state().brush.symmetry.topo.unwrap();
    assert_eq!((seed.a.min(seed.b), seed.a.max(seed.b), seed.across), (a, b, false));
    // A mesh whose right side has one quad split into triangles has no mirror.
    let mut h = harness();
    h.run();
    add_sheet(&mut h, |faces| {
        let q = faces.remove(5 * 16 + 12);
        faces.push(vec![q[0], q[1], q[2]]);
        faces.push(vec![q[0], q[2], q[3]]);
    });
    sculpt(&mut h);
    h.key_press_modifiers(Modifiers::SHIFT, Key::X);
    h.run();
    let status = h.state().status.clone();
    assert!(status.contains("failed") && status.contains("vertices have no mirror partner"), "{status}");
    assert!(h.state().brush.symmetry.topo.is_none());
    // A stale seed is reported before the stroke, which then runs without the mirror.
    h.state_mut().brush.symmetry.topo = Some(seed);
    dab_at(&mut h, Vec3::new(-0.5, 0.0, 0.0));
    assert!(h.state().status.starts_with("Topological symmetry is off for this stroke"), "{}", h.state().status);
}
