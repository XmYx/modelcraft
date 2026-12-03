//! kittest tests of Retopology Mode (`retopo_ui`): faces drawn by typed points on a sphere, border
//! edges extended into quads, relax and snap on the surface, symmetry, clicks on the surface, and
//! the Mesh menu's Retopology group. Keyboard first: the palette, the by-numbers window, Tab and
//! Enter; the pointer paths are checked with clicks.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec3;
use modelcraft_engine::mesh::PolyMesh;
use modelcraft_engine::scene::{ObjectId, StepOp};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn sphere(h: &mut Harness<'static, ModelApp>) -> ObjectId {
    h.run();
    palette(h, "Add Sphere");
    h.state().selection[0]
}

fn mesh(h: &mut Harness<'static, ModelApp>, id: ObjectId) -> std::sync::Arc<PolyMesh> {
    let st = h.state_mut();
    st.doc.eval.steps_output(&st.doc.scene, id, usize::MAX).mesh
}

fn steps(h: &Harness<'static, ModelApp>, id: ObjectId) -> Vec<StepOp> {
    h.state().doc.scene.get(id).map(|o| o.steps().iter().map(|s| s.op.clone()).collect()).unwrap_or_default()
}

fn undo(h: &mut Harness<'static, ModelApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
}

/// The largest distance of a point of `m` from the unit sphere.
fn off_sphere(m: &PolyMesh) -> f32 {
    m.positions().iter().map(|p| (p.length() - 1.0).abs()).fold(0.0, f32::max)
}

/// Type corners into the by-numbers window and apply them with Tab, Tab, Enter.
fn face_by_numbers(h: &mut Harness<'static, ModelApp>, text: &str) {
    if h.state().modeling.retopo.numbers.is_none() {
        palette(h, "Retopology Face by Numbers");
    }
    assert!(h.get_by_label("Corners").is_focused(), "the corner text takes the focus");
    h.event(egui::Event::Text(text.into()));
    h.run();
    // Tab leaves the text for the symmetry box, then the Apply button; Enter presses it.
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Tab);
    h.run();
    assert!(h.get_by_label("Apply").is_focused());
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn draw_a_quad_by_numbers_extend_it_and_undo_by_keyboard() {
    let mut h = harness();
    let s = sphere(&mut h);
    palette(&mut h, "Retopology Mode");
    assert!(h.state().modeling.retopo.on);
    assert_eq!(h.state().modeling.retopo.reference, Some(s));
    let undo_before = h.state().doc.undo.len();
    face_by_numbers(&mut h, "-0.3 -0.3 2; 0.3 -0.3 2; 0.3 0.3 2; -0.3 0.3 2");
    let r = h.state().modeling.retopo.target.expect("the first face makes the retopology mesh");
    assert_ne!(r, s);
    assert_eq!(h.state().selection, vec![r]);
    let m = mesh(&mut h, r);
    assert_eq!((m.vertex_count(), m.face_count()), (4, 1));
    assert!(off_sphere(&m) < 0.03, "the corners went onto the sphere: {}", off_sphere(&m));
    assert!(m.face_normal(0).z > 0.9, "the face looks out of the sphere");
    assert_eq!(h.state().doc.undo.len(), undo_before + 1, "one undo step");
    // The window stays for the next face; Esc closes it.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().modeling.retopo.numbers.is_none());

    // Extend the right border edge into a quad, in edge mode.
    let right = (0..m.edge_count() as u32)
        .find(|e| {
            let (a, b) = m.edge_vertices(*e);
            m.position(a).x > 0.0 && m.position(b).x > 0.0
        })
        .unwrap();
    h.key_press(Key::Num3);
    h.run();
    h.state_mut().components = [right].into_iter().collect();
    palette(&mut h, "Quads from Border Edges");
    let m = mesh(&mut h, r);
    assert_eq!((m.vertex_count(), m.face_count()), (6, 2), "{}", h.state().status);
    m.validate().unwrap();
    assert!(off_sphere(&m) < 0.03);
    assert!(matches!(steps(&h, r).as_slice(), [StepOp::AddFaces { .. }]));
    // Nothing inside two quads to relax: refused, nothing added.
    palette(&mut h, "Relax on Surface");
    assert_eq!(steps(&h, r).len(), 1);
    assert!(h.state().status.contains("failed"), "{}", h.state().status);
    // Undo by keyboard: the extension, then the mesh itself.
    undo(&mut h);
    assert_eq!(mesh(&mut h, r).face_count(), 1);
    undo(&mut h);
    assert!(h.state().doc.scene.get(r).is_none());
    // Esc stops the mode.
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().modeling.retopo.on);
}

#[test]
fn symmetry_mirrors_a_face_and_snap_moves_points_back_onto_the_surface() {
    let mut h = harness();
    let s = sphere(&mut h);
    palette(&mut h, "Retopology Mode");
    palette(&mut h, "Retopology Symmetry X");
    assert!(h.state().modeling.retopo.symmetry);
    face_by_numbers(&mut h, "0 -0.3 2; 0.4 -0.3 2; 0.4 0.3 2; 0 0.3 2");
    let r = h.state().modeling.retopo.target.unwrap();
    let m = mesh(&mut h, r);
    assert_eq!((m.vertex_count(), m.face_count()), (6, 2), "the mirror image shares the middle edge");
    for p in m.positions() {
        assert!(m.positions().iter().any(|q| q.distance(Vec3::new(-p.x, p.y, p.z)) < 1e-4), "{p} has no mirror image");
    }
    // A third face from two existing vertices (typed as v N) and a point.
    let top: Vec<u32> = (0..6).filter(|v| m.position(*v).y > 0.0 && m.position(*v).x > 0.1).collect();
    let mid: Vec<u32> = (0..6).filter(|v| m.position(*v).y > 0.0 && m.position(*v).x == 0.0).collect();
    h.key_press(Key::Escape);
    h.run();
    palette(&mut h, "Retopology Symmetry X");
    assert!(!h.state().modeling.retopo.symmetry);
    face_by_numbers(&mut h, &format!("v {}; v {}; 0.2 0.7 2", mid[0], top[0]));
    assert_eq!(mesh(&mut h, r).face_count(), 3, "{}", h.state().status);
    // Move the sphere up, then snap every point back onto it: one step.
    h.state_mut().doc.scene.edit(s).unwrap().transform.translation = Vec3::new(0.0, 0.0, 0.3);
    palette(&mut h, "Snap Points to Surface");
    assert!(matches!(steps(&h, r).last(), Some(StepOp::PlacePoints { .. })), "{:?}", steps(&h, r));
    let m = mesh(&mut h, r);
    let off = m.positions().iter().map(|p| ((*p - Vec3::new(0.0, 0.0, 0.3)).length() - 1.0).abs()).fold(0.0, f32::max);
    assert!(off < 0.03, "{off}");
}

/// Click the primary button at `at` with `modifiers`.
fn click(h: &mut Harness<'static, ModelApp>, at: egui::Pos2, modifiers: Modifiers) {
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::PointerMoved(at));
    h.step();
    h.event(button(true));
    h.step();
    h.event(button(false));
    h.step();
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.step();
}

#[test]
fn clicks_on_the_surface_place_a_quad_shift_click_extends_and_ctrl_click_deletes() {
    let mut h = harness();
    sphere(&mut h);
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::R);
    h.run();
    assert!(h.state().modeling.retopo.on, "Alt+Shift+R starts the mode: {}", h.state().status);
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    for d in [egui::vec2(-20.0, 20.0), egui::vec2(20.0, 20.0), egui::vec2(20.0, -20.0)] {
        click(&mut h, c + d, Modifiers::NONE);
    }
    assert_eq!(h.state().modeling.retopo.points.len(), 3, "{}", h.state().status);
    // Backspace takes the last point back; the fourth click makes the quad.
    h.key_press(Key::Backspace);
    h.run();
    assert_eq!(h.state().modeling.retopo.points.len(), 2);
    click(&mut h, c + egui::vec2(20.0, -20.0), Modifiers::NONE);
    click(&mut h, c + egui::vec2(-20.0, -20.0), Modifiers::NONE);
    let r = h.state().modeling.retopo.target.expect("four clicks make a quad");
    assert!(h.state().modeling.retopo.points.is_empty());
    let m = mesh(&mut h, r);
    assert_eq!((m.vertex_count(), m.face_count()), (4, 1));
    assert!(off_sphere(&m) < 0.03);
    // A click on a corner snaps to it rather than making a new point.
    click(&mut h, c + egui::vec2(-21.0, 21.0), Modifiers::NONE);
    assert!(matches!(h.state().modeling.retopo.points.as_slice(), [(modelcraft_engine::ops::retopo::Corner::Vertex { .. }, _)]));
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().modeling.retopo.points.is_empty() && h.state().modeling.retopo.on, "Esc forgets the points first");
    // Shift+click beyond the right edge adds a quad there.
    click(&mut h, c + egui::vec2(60.0, 0.0), Modifiers::SHIFT);
    let m = mesh(&mut h, r);
    assert_eq!(m.face_count(), 2, "{}", h.state().status);
    // Ctrl+click on the new quad deletes it.
    click(&mut h, c + egui::vec2(45.0, 0.0), Modifiers::COMMAND);
    assert_eq!(mesh(&mut h, r).face_count(), 1, "{}", h.state().status);
    assert!(matches!(steps(&h, r).last(), Some(StepOp::DeleteFaces { .. })));
}

#[test]
fn the_mesh_menu_has_a_retopology_group_and_bad_starts_say_why() {
    let mut h = harness();
    h.run();
    // Nothing selected: the mode does not start and the status line says why.
    palette(&mut h, "Retopology Mode");
    assert!(!h.state().modeling.retopo.on);
    assert!(h.state().status.contains("Select the object"), "{}", h.state().status);
    palette(&mut h, "Quads from Border Edges");
    assert!(h.state().status.contains("Draw a retopology face first"), "{}", h.state().status);
    // The Mesh menu lists the group.
    h.get_by_label("Mesh").click();
    h.run();
    h.run();
    h.get_by_label("Retopology").click();
    h.run();
    h.run();
    let shown: Vec<String> = h.query_all_by_role(Role::Button).filter_map(|n| n.accesskit_node().label()).collect();
    for op in crate::retopo_ui::ALL {
        let label = op.label();
        assert!(shown.iter().any(|s| s.trim_end().starts_with(label.as_str())), "{label} is not in the menu: {shown:?}");
    }
}

#[test]
fn corner_text_is_parsed_strictly() {
    use crate::retopo_ui::parse_corners;
    assert_eq!(parse_corners("v 3; 0 1 2; 1 1 2").unwrap().len(), 3);
    assert!(parse_corners("0 0 0; 1 0 0; 1 1 0; 0 1 0; 2 2 2").is_err(), "five corners");
    assert!(parse_corners("1 2 nan").is_err());
    assert!(parse_corners("v").is_err());
    assert!(parse_corners("").unwrap().is_empty());
}
