//! kittest test of a NURBS object: made from the palette, its fields named in the tree, a control
//! point chosen and moved by typed values, and a knot inserted from the keyboard, each one undo
//! step.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::scene::generator::Generator;
use modelcraft_engine::scene::nurbs_object::Surface;

use crate::ui_tests::{harness, palette};

fn surface(h: &egui_kittest::Harness<'static, crate::app::ModelApp>, id: modelcraft_engine::scene::ObjectId) -> Surface {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } => surface.clone(),
        other => panic!("not a NURBS object: {other:?}"),
    }
}

#[test]
fn a_nurbs_patch_from_the_palette_edits_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Patch");
    let id = h.state().selection[0];
    h.run();
    for f in ["Tolerance", "Control point", "Point X", "Point Y", "Point Z", "Point weight", "Knot position"] {
        h.get_by_role_and_label(Role::SpinButton, f);
    }
    h.get_by_role_and_label(Role::ComboBox, "Knot direction");
    assert_eq!(surface(&h, id).counts(), (4, 4));
    assert!(!crate::nurbs_ui::net_lines(h.state()).is_empty(), "the selected object's control net is drawn");

    // Point 6 (row 1, column 1) up by one: one undo step, and the mesh follows.
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Control point").set_value_accesskit(6.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Point Y").set_value_accesskit(1.0);
    h.run();
    h.run();
    let s = surface(&h, id);
    assert_eq!(s.points()[5].y, 1.0, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let st = h.state_mut();
    assert!(st.doc.eval.evaluate(&st.doc.scene, id).mesh.bounds().1.y > 0.1);

    // Insert Knot by keyboard: a fifth row along u.
    h.get_by_role_and_label(Role::Button, "Insert Knot").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(surface(&h, id).counts(), (5, 4), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 2);
}

fn curve(
    h: &egui_kittest::Harness<'static, crate::app::ModelApp>,
    id: modelcraft_engine::scene::ObjectId,
) -> modelcraft_engine::scene::nurbs_object::NurbsCurve {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Spline { source: modelcraft_engine::scene::splines::SplineSource::Nurbs { curve, .. }, .. } => curve.clone(),
        other => panic!("not a NURBS spline: {other:?}"),
    }
}

#[test]
fn a_nurbs_curve_from_the_palette_edits_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Curve Spline");
    let id = h.state().selection[0];
    h.run();
    for f in ["Degree", "Tolerance", "Control point", "Point X", "Point Y", "Point Z", "Point weight", "Knot position"] {
        h.get_by_role_and_label(Role::SpinButton, f);
    }
    assert!(h.query_by_label("Knot direction").is_none(), "a curve has one direction");
    assert_eq!((curve(&h, id).degree(), curve(&h, id).points().len()), (3, 5));
    assert_eq!(crate::nurbs_ui::net_lines(h.state()).len(), 4, "the control polygon of five points");

    // Point 3 up by one, then degree 2, then a knot: one undo step each.
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Control point").set_value_accesskit(3.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Point Y").set_value_accesskit(1.0);
    h.run();
    h.run();
    assert_eq!(curve(&h, id).points()[2].y, 1.0, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.get_by_role_and_label(Role::SpinButton, "Degree").set_value_accesskit(2.0);
    h.run();
    h.run();
    assert_eq!(curve(&h, id).degree(), 2, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 2);
    h.get_by_role_and_label(Role::Button, "Insert Knot").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(curve(&h, id).points().len(), 6, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 3);
}

#[test]
fn a_nurbs_loft_from_the_palette_has_named_fields_and_edits_by_keyboard() {
    use modelcraft_engine::scene::SplineGen;
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Loft");
    let id = h.state().selection[0];
    h.run();
    for f in ["Degree across", "Tolerance"] {
        h.get_by_role_and_label(Role::SpinButton, f);
    }
    let degree = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::SplineGenerator { generator: SplineGen::NurbsLoft(o) } => o.degree,
        other => panic!("not a NURBS loft: {other:?}"),
    };
    assert_eq!(degree(&h), 3);
    let st = h.state_mut();
    assert!(st.doc.eval.evaluate(&st.doc.scene, id).mesh.face_count() > 0, "the demo rings make a surface");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Degree across").set_value_accesskit(1.0);
    h.run();
    h.run();
    assert_eq!(degree(&h), 1, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}

#[test]
fn nurbs_surface_generators_have_named_fields_that_edit_by_keyboard() {
    use modelcraft_engine::scene::SplineGen;
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Birail");
    let id = h.state().selection[0];
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Tolerance");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::SpinButton, "Sections").set_value_accesskit(4.0);
    h.run();
    h.run();
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::SplineGenerator { generator: SplineGen::NurbsBirail(o) } => assert_eq!(o.sections, 4),
        other => panic!("not a NURBS birail: {other:?}"),
    }
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Revolve: an Angle field and an Axis box; Extrude: Distance; Planar: Tolerance only.
    palette(&mut h, "Add NURBS Revolve");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Angle");
    h.get_by_role_and_label(Role::ComboBox, "Axis");
    palette(&mut h, "Add NURBS Extrude");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Distance");
    palette(&mut h, "Add NURBS Planar");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Tolerance");
    assert!(h.query_by_label("Distance").is_none());
}

#[test]
fn a_curve_is_projected_onto_a_surface_from_the_palette() {
    use modelcraft_engine::scene::splines::SplineSource;
    let mut h = harness();
    h.run();
    // Nothing suitable selected: the status bar says what to select.
    palette(&mut h, "Project Curve onto Surface");
    assert!(h.state().status.contains("NURBS"), "{}", h.state().status);
    palette(&mut h, "Add NURBS Patch");
    let patch = h.state().selection[0];
    palette(&mut h, "Add NURBS Circle Spline");
    let ring = h.state().selection[0];
    // The surface, then the curve (the active object).
    h.state_mut().selection = vec![patch, ring];
    h.run();
    for (name, n) in [("Project Curve onto Surface", 1), ("Project Curve Along the View", 2)] {
        let undo = h.state().doc.undo.len();
        palette(&mut h, name);
        let made: Vec<_> = h
            .state()
            .doc
            .scene
            .objects()
            .iter()
            .filter(|o| o.name.contains("Projected") && matches!(&o.kind, ObjectKind::Spline { source: SplineSource::Nurbs { .. }, .. }))
            .map(|o| o.id)
            .collect();
        assert_eq!(made.len(), n, "{name}: {}", h.state().status);
        assert_eq!(h.state().doc.undo.len(), undo + 1, "{name}");
        h.state_mut().selection = vec![patch, ring];
        h.run();
    }
}

#[test]
fn a_hole_is_cut_with_a_curve_and_removed_from_properties() {
    let trims = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>, id| match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } => trims.len(),
        other => panic!("not a NURBS object: {other:?}"),
    };
    let mut h = harness();
    h.run();
    palette(&mut h, "Cut Hole with Curve");
    assert!(h.state().status.contains("NURBS"), "{}", h.state().status);
    palette(&mut h, "Add NURBS Patch");
    let patch = h.state().selection[0];
    palette(&mut h, "Add NURBS Circle Spline");
    let ring = h.state().selection[0];
    // A small ring, so the view's slant still lands it on the patch.
    h.state_mut().doc.scene.edit(ring).unwrap().transform.scale = glam::Vec3::splat(0.3);
    h.state_mut().selection = vec![patch, ring];
    h.run();
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Cut Hole with Curve");
    assert_eq!(trims(&h, patch), 1, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // The trim is listed on the patch, with a button that removes it.
    h.state_mut().selection = vec![patch];
    h.run();
    h.get_by_role_and_label(Role::Button, "Remove Trim 1").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(trims(&h, patch), 0, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 2);
}

#[test]
fn a_nurbs_object_is_rebuilt_from_properties_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Patch");
    let id = h.state().selection[0];
    h.run();
    for f in ["Rebuild degree U", "Rebuild degree V", "Rebuild points U", "Rebuild points V"] {
        h.get_by_role_and_label(Role::SpinButton, f);
    }
    h.get_by_role_and_label(Role::SpinButton, "Rebuild points U").set_value_accesskit(6.0);
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::Button, "Rebuild Surface").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(surface(&h, id).counts(), (6, 4), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}

#[test]
fn selected_surfaces_are_stitched_from_properties_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add NURBS Patch");
    let a = h.state().selection[0];
    // The second through the same command the palette runs.
    h.state_mut()
        .run(modelcraft_engine::Command::Procedural(modelcraft_engine::ProceduralCommand::AddGenerator { kind: "nurbs_patch".into(), inputs: vec![] }));
    let b = *h.state().selection.last().unwrap();
    assert_ne!(a, b);
    h.state_mut().doc.scene.edit(b).unwrap().transform.translation = glam::Vec3::new(2.0, 0.0, 0.0);
    // One surface selected: no stitch button.
    h.run();
    assert!(h.query_by_label("Stitch Selected Surfaces").is_none());
    h.state_mut().selection = vec![a, b];
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::Button, "Stitch Selected Surfaces").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1, "{}", h.state().status);
    assert!(h.state().doc.scene.objects().iter().any(|o| o.name.starts_with("Stitched")));
    assert!(!h.state().doc.scene.get(a).unwrap().visible);
}

#[test]
fn two_surfaces_are_blended_from_the_palette_and_properties() {
    let count =
        |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| h.state().doc.scene.objects().iter().filter(|o| o.name.starts_with("NURBS Blend")).count();
    let mut h = harness();
    h.run();
    palette(&mut h, "Blend NURBS Surfaces");
    assert!(h.state().status.contains("two NURBS"), "{}", h.state().status);
    palette(&mut h, "Add NURBS Patch");
    let a = h.state().selection[0];
    h.state_mut()
        .run(modelcraft_engine::Command::Procedural(modelcraft_engine::ProceduralCommand::AddGenerator { kind: "nurbs_patch".into(), inputs: vec![] }));
    let b = *h.state().selection.last().unwrap();
    h.state_mut().doc.scene.edit(b).unwrap().transform.translation = glam::Vec3::new(4.0, 1.0, 0.0);
    h.state_mut().selection = vec![a, b];
    h.run();
    palette(&mut h, "Blend NURBS Surfaces");
    assert_eq!(count(&h), 1, "{}", h.state().status);
    // From Properties: the edge pickers, the tension and the button, by keyboard.
    h.state_mut().selection = vec![b, a];
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "This edge");
    h.get_by_role_and_label(Role::ComboBox, "Other edge");
    h.get_by_role_and_label(Role::SpinButton, "Tension");
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::Button, "Blend Surfaces").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(count(&h), 2, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}

#[test]
fn two_crossing_surfaces_are_filleted_from_the_palette_and_properties() {
    let fillets = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>| -> Vec<modelcraft_engine::scene::ObjectId> {
        h.state().doc.scene.objects().iter().filter(|o| o.name.starts_with("NURBS Fillet")).map(|o| o.id).collect()
    };
    let trims = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>, id| match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } => trims.len(),
        _ => 0,
    };
    let mut h = harness();
    h.run();
    palette(&mut h, "Fillet NURBS Surfaces");
    assert!(h.state().status.contains("two NURBS"), "{}", h.state().status);
    // A floor and the same patch stood up as a wall, crossing it.
    palette(&mut h, "Add NURBS Patch");
    let floor = h.state().selection[0];
    h.state_mut()
        .run(modelcraft_engine::Command::Procedural(modelcraft_engine::ProceduralCommand::AddGenerator { kind: "nurbs_patch".into(), inputs: vec![] }));
    let wall = *h.state().selection.last().unwrap();
    h.state_mut().doc.scene.edit(wall).unwrap().transform.rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    h.state_mut().selection = vec![floor, wall];
    h.run();
    palette(&mut h, "Fillet NURBS Surfaces");
    assert_eq!(fillets(&h).len(), 1, "{}", h.state().status);
    assert_eq!((trims(&h, floor), trims(&h, wall)), (1, 1), "both trimmed back to it");
    // From Properties, by keyboard: the radius, the sides and trimming, and the button.
    h.state_mut().selection = vec![wall, floor];
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Fillet radius");
    h.get_by_role_and_label(Role::CheckBox, "Round on the other surface's back");
    let trim = h.get_by_role_and_label(Role::CheckBox, "Trim both back to the fillet");
    assert_eq!(trim.accesskit_node().toggled(), Some(egui::accesskit::Toggled::True));
    h.get_by_role_and_label(Role::CheckBox, "Round on this surface's back").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::Button, "Fillet Surfaces").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let all = fillets(&h);
    assert_eq!(all.len(), 2, "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // The wall's other side: the second fillet rounds a different corner from the first.
    let bounds = |h: &mut egui_kittest::Harness<'static, crate::app::ModelApp>, id| {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, id).mesh.bounds()
    };
    let (first, second) = (bounds(&mut h, all[0]), bounds(&mut h, all[1]));
    assert!((first.0 - second.0).length() > 0.1, "{first:?} {second:?}");
}
