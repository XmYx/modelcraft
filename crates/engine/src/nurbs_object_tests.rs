//! NURBS objects through commands: every starting shape meshes, a control point and a knot are
//! one undo step each, edits that would break the surface are refused, and JSON round-trips.

use modelcraft_scene::generator::{Generator, KINDS};
use modelcraft_scene::nurbs_object::{KnotDirection, NurbsShape};
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::{Command, Document, ProceduralCommand};

fn surface(d: &Document, id: ObjectId) -> modelcraft_scene::nurbs_object::Surface {
    match &d.scene.get(id).unwrap().kind {
        ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } => surface.clone(),
        other => panic!("not a NURBS object: {other:?}"),
    }
}

fn add(d: &mut Document, kind: &str) -> ObjectId {
    d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: kind.into(), inputs: vec![] })).unwrap().created[0]
}

#[test]
fn every_nurbs_shape_is_a_generator_kind_that_meshes() {
    let mut d = Document::new();
    for shape in NurbsShape::ALL {
        assert!(KINDS.contains(&shape.kind()));
        let id = add(&mut d, shape.kind());
        assert!(d.scene.children(id).is_empty(), "a NURBS object takes no inputs");
        let e = d.eval.evaluate(&d.scene, id);
        assert!(e.errors.is_empty(), "{:?}", e.errors);
        assert!(e.mesh.face_count() >= 16, "{}: {} faces", shape.kind(), e.mesh.face_count());
    }
    let cube = add(&mut d, "connect");
    let err = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "nurbs_patch".into(), inputs: vec![cube] }));
    assert!(err.is_err(), "inputs are refused");
}

#[test]
fn a_control_point_and_a_knot_are_one_undo_step_each() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_patch");
    let flat = surface(&d, id);
    let undo = d.undo.len();
    d.execute(Command::Procedural(ProceduralCommand::SetNurbsPoint { id, index: 5, position: [-1.0 / 3.0, 1.0, -1.0 / 3.0], weight: 2.0 })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let raised = surface(&d, id);
    assert!(raised.point(0.4, 0.4).y > 0.1);
    let (lo, hi) = d.eval.evaluate(&d.scene, id).mesh.bounds();
    assert!(hi.y > 0.1 && lo.y > -1e-4, "the mesh follows the point: {lo} {hi}");

    d.execute(Command::Procedural(ProceduralCommand::InsertNurbsKnot { id, direction: KnotDirection::V, at: 0.5 })).unwrap();
    assert_eq!(d.undo.len(), undo + 2);
    assert_eq!(surface(&d, id).counts(), (4, 5));
    assert!(surface(&d, id).point(0.3, 0.6).distance(raised.point(0.3, 0.6)) < 1e-9);

    d.execute(Command::Undo).unwrap();
    assert_eq!(surface(&d, id).counts(), (4, 4));
    d.execute(Command::Undo).unwrap();
    assert_eq!(surface(&d, id), flat);
}

#[test]
fn edits_that_would_break_the_surface_are_refused_and_change_nothing() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_sphere");
    let before = surface(&d, id);
    let n = before.points().len();
    let bad = [
        ProceduralCommand::SetNurbsPoint { id, index: n, position: [0.0; 3], weight: 1.0 },
        ProceduralCommand::SetNurbsPoint { id, index: 0, position: [f64::NAN, 0.0, 0.0], weight: 1.0 },
        ProceduralCommand::SetNurbsPoint { id, index: 0, position: [0.0; 3], weight: -1.0 },
        ProceduralCommand::InsertNurbsKnot { id, direction: KnotDirection::U, at: 1.0 },
        ProceduralCommand::InsertNurbsKnot { id, direction: KnotDirection::U, at: f64::INFINITY },
    ];
    for cmd in bad {
        assert!(d.execute(Command::Procedural(cmd.clone())).is_err(), "{cmd:?}");
        assert_eq!(surface(&d, id), before);
    }
    let mesh = add(&mut d, "connect");
    assert!(d.execute(Command::Procedural(ProceduralCommand::InsertNurbsKnot { id: mesh, direction: KnotDirection::U, at: 0.5 })).is_err());
}

#[test]
fn nurbs_commands_and_objects_round_trip_as_json() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_torus");
    let j = format!(r#"{{"cmd":"procedural","op":"set_nurbs_point","id":{},"index":0,"position":[2.0,0.0,0.0],"weight":1.0}}"#, id.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(surface(&d, id).points()[0], glam::DVec3::new(2.0, 0.0, 0.0));
    let j = format!(r#"{{"cmd":"procedural","op":"insert_nurbs_knot","id":{},"direction":"v","at":0.4}}"#, id.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    let ObjectKind::Generator { generator: g } = d.scene.get(id).unwrap().kind.clone() else { panic!("not a generator") };
    let text = serde_json::to_string(&g).unwrap();
    // JSON keeps every number to the last bit or so.
    let (Generator::Nurbs { surface: a, .. }, Generator::Nurbs { surface: b, .. }) = (&g, &serde_json::from_str::<Generator>(&text).unwrap()) else {
        panic!("not NURBS")
    };
    assert_eq!((a.degrees(), a.counts(), a.knots()), (b.degrees(), b.counts(), b.knots()));
    assert!(a.points().iter().zip(b.points()).all(|(p, q)| p.distance(*q) < 1e-12));
    assert!(a.weights().iter().zip(b.weights()).all(|(p, q)| (p - q).abs() < 1e-12));
    // A stored surface with a broken knot vector is refused when read.
    let broken = text.replacen("\"degree_u\":2", "\"degree_u\":8", 1);
    assert_ne!(broken, text);
    assert!(serde_json::from_str::<Generator>(&broken).is_err());
}

fn mesh_area(m: &modelcraft_ops::PolyMesh) -> f32 {
    let mut a = 0.0;
    for f in 0..m.face_count() as u32 {
        let p: Vec<glam::Vec3> = m.face_vertices(f).map(|i| m.position(i)).collect();
        for k in 1..p.len().saturating_sub(1) {
            a += (p[k] - p[0]).cross(p[k + 1] - p[0]).length() * 0.5;
        }
    }
    a
}

#[test]
fn a_closed_nurbs_spline_trims_a_nurbs_object_and_the_trim_stays_live() {
    use crate::SplineCommand;
    use modelcraft_scene::Transform;
    let mut d = Document::new();
    let patch = add(&mut d, "nurbs_patch");
    let ring = d.execute(Command::Spline(SplineCommand::Add { kind: "nurbs_circle".into(), parent: None, name: None })).unwrap().created[0];
    d.scene.edit(ring).unwrap().transform = Transform { translation: glam::Vec3::Y, scale: glam::Vec3::splat(0.5), ..Transform::default() };
    let area = |d: &mut Document| mesh_area(&d.eval.evaluate(&d.scene, patch).mesh);
    assert!((area(&mut d) - 4.0).abs() < 1e-3);
    // A hole of radius 0.5 m, from the JSON command: one undo step.
    let undo = d.undo.len();
    let j = format!(r#"{{"cmd":"procedural","op":"trim_nurbs","id":{},"spline":{},"direction":[0,-1,0],"hole":true}}"#, patch.0, ring.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let holed = 4.0 - std::f32::consts::PI * 0.25;
    assert!((area(&mut d) - holed).abs() < 0.01, "{} vs {holed}", area(&mut d));
    // Live: raise a corner control point; the hole is still cut from the bent surface.
    d.execute(Command::Procedural(ProceduralCommand::SetNurbsPoint { id: patch, index: 0, position: [-1.0, 0.5, -1.0], weight: 1.0 })).unwrap();
    let e = d.eval.evaluate(&d.scene, patch);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(mesh_area(&e.mesh) < 4.0, "still holed");
    // Removed: the whole patch again (bent); then the same ring as the outline: a disc.
    d.execute(Command::Procedural(ProceduralCommand::RemoveTrim { id: patch, index: 0 })).unwrap();
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Procedural(ProceduralCommand::RemoveTrim { id: patch, index: 0 })).unwrap();
    assert!((area(&mut d) - 4.0).abs() < 1e-3);
    d.execute(Command::Procedural(ProceduralCommand::TrimNurbs { id: patch, spline: ring, direction: Some([0.0, -1.0, 0.0]), hole: false })).unwrap();
    let disc = std::f32::consts::PI * 0.25;
    assert!((area(&mut d) - disc).abs() < 0.01, "{} vs {disc}", area(&mut d));
    // Refused: an open spline, a target that is not a NURBS object, a trim that is not there.
    let open = d.execute(Command::Spline(SplineCommand::Add { kind: "nurbs_curve".into(), parent: None, name: None })).unwrap().created[0];
    d.scene.edit(open).unwrap().transform = Transform { translation: glam::Vec3::Y, scale: glam::Vec3::splat(0.2), ..Transform::default() };
    assert!(d.execute(Command::Procedural(ProceduralCommand::TrimNurbs { id: patch, spline: open, direction: Some([0.0, -1.0, 0.0]), hole: true })).is_err());
    assert!(d.execute(Command::Procedural(ProceduralCommand::TrimNurbs { id: ring, spline: ring, direction: None, hole: true })).is_err());
    assert!(d.execute(Command::Procedural(ProceduralCommand::RemoveTrim { id: patch, index: 5 })).is_err());
}

#[test]
fn a_rebuilt_surface_keeps_its_shape_and_its_trims() {
    use crate::SplineCommand;
    use modelcraft_scene::Transform;
    use modelcraft_scene::nurbs_object::{NurbsShape, Surface};
    let mut d = Document::new();
    let patch = add(&mut d, "nurbs_patch");
    // The same flat patch over parameters 0 to 2 (not 0 to 1), so the rebuild must move the trims.
    let flat = NurbsShape::Patch.surface().unwrap();
    let (ku, kv) = flat.knots();
    let double = |k: &[f64]| k.iter().map(|x| x * 2.0).collect::<Vec<_>>();
    let wide = Surface::new(flat.degrees(), (double(ku), double(kv)), flat.counts(), flat.points().to_vec(), flat.weights().to_vec()).unwrap();
    let generator = Generator::Nurbs { shape: NurbsShape::Patch, surface: wide, tolerance: 0.002, trims: Vec::new() };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id: patch, generator })).unwrap();
    let ring = d.execute(Command::Spline(SplineCommand::Add { kind: "nurbs_circle".into(), parent: None, name: None })).unwrap().created[0];
    d.scene.edit(ring).unwrap().transform = Transform { translation: glam::Vec3::Y, scale: glam::Vec3::splat(0.5), ..Transform::default() };
    d.execute(Command::Procedural(ProceduralCommand::TrimNurbs { id: patch, spline: ring, direction: Some([0.0, -1.0, 0.0]), hole: true })).unwrap();
    let holed = 4.0 - std::f32::consts::PI * 0.25;
    let area = |d: &mut Document| mesh_area(&d.eval.evaluate(&d.scene, patch).mesh);
    assert!((area(&mut d) - holed).abs() < 0.01);
    let undo = d.undo.len();
    let j = format!(r#"{{"cmd":"procedural","op":"rebuild_nurbs","id":{},"degree_u":3,"degree_v":3,"count_u":8,"count_v":8}}"#, patch.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let ObjectKind::Generator { generator: Generator::Nurbs { surface, trims, .. } } = &d.scene.get(patch).unwrap().kind else { panic!("not NURBS") };
    assert_eq!((surface.counts(), surface.domain(), trims.len()), ((8, 8), ((0.0, 1.0), (0.0, 1.0)), 1));
    assert!((area(&mut d) - holed).abs() < 0.01, "the hole is where it was: {}", area(&mut d));
    // Refused: counts out of range, and something that is not a NURBS object.
    assert!(d.execute(Command::Procedural(ProceduralCommand::RebuildNurbs { id: patch, degree_u: 3, degree_v: 3, count_u: 1, count_v: 8 })).is_err());
    assert!(d.execute(Command::Procedural(ProceduralCommand::RebuildNurbs { id: ring, degree_u: 3, degree_v: 3, count_u: 8, count_v: 8 })).is_err());
}

#[test]
fn surfaces_are_stitched_into_one_mesh_without_a_seam() {
    use crate::SplineCommand;
    let mut d = Document::new();
    let a = add(&mut d, "nurbs_patch");
    let b = add(&mut d, "nurbs_patch");
    d.scene.edit(b).unwrap().transform.translation = glam::Vec3::new(2.0, 0.0, 0.0);
    let undo = d.undo.len();
    let j = format!(r#"{{"cmd":"procedural","op":"stitch_nurbs","ids":[{},{}]}}"#, a.0, b.0);
    let joined = d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap().created[0];
    assert_eq!(d.undo.len(), undo + 1);
    assert!(d.scene.get(joined).unwrap().name.starts_with("Stitched"));
    assert!(!d.scene.get(a).unwrap().visible && !d.scene.get(b).unwrap().visible, "the originals are hidden");
    let m = d.eval.evaluate(&d.scene, joined).mesh;
    let open_at_seam = (0..m.edge_count() as u32)
        .filter(|e| m.is_boundary_edge(*e))
        .filter(|e| {
            let (p, q) = m.edge_vertices(*e);
            ((m.position(p).x + m.position(q).x) * 0.5 - 1.0).abs() < 1e-3
        })
        .count();
    assert_eq!(open_at_seam, 0, "the shared edge is closed");
    let (lo, hi) = m.bounds();
    assert!((lo.x + 1.0).abs() < 1e-4 && (hi.x - 3.0).abs() < 1e-4);
    // Refused: one surface, and something that makes no surface.
    assert!(d.execute(Command::Procedural(ProceduralCommand::StitchNurbs { ids: vec![a], gap: 0.0 })).is_err());
    let ring = d.execute(Command::Spline(SplineCommand::Add { kind: "nurbs_circle".into(), parent: None, name: None })).unwrap().created[0];
    assert!(d.execute(Command::Procedural(ProceduralCommand::StitchNurbs { ids: vec![a, ring], gap: 0.0 })).is_err());
}

#[test]
fn two_nurbs_objects_are_blended_between_their_nearest_edges() {
    let mut d = Document::new();
    let a = add(&mut d, "nurbs_patch");
    let b = add(&mut d, "nurbs_patch");
    // B lifted and moved along x: the facing edges are A's at x = 1 and B's at x = 3.
    d.scene.edit(b).unwrap().transform.translation = glam::Vec3::new(4.0, 1.0, 0.0);
    let undo = d.undo.len();
    let j = format!(r#"{{"cmd":"procedural","op":"blend_nurbs","a":{},"b":{}}}"#, a.0, b.0);
    let blend = d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap().created[0];
    assert_eq!(d.undo.len(), undo + 1);
    let o = d.scene.get(blend).unwrap();
    assert!(o.name.starts_with("NURBS Blend"), "{}", o.name);
    assert_eq!(o.kind.type_name(), "NURBS Blend");
    let m = d.eval.evaluate(&d.scene, blend).mesh;
    let (lo, hi) = m.bounds();
    assert!((lo.x - 1.0).abs() < 1e-3 && (hi.x - 3.0).abs() < 1e-3, "from A's edge to B's: {lo} {hi}");
    assert!(lo.y.abs() < 1e-3 && (hi.y - 1.0).abs() < 1e-3, "{lo} {hi}");
    // Refused: a blend to itself, and something that is not a NURBS object.
    assert!(d.execute(Command::Procedural(ProceduralCommand::BlendNurbs { a, edge_a: None, b: a, edge_b: None, tension: 1.0 })).is_err());
    let cube = add(&mut d, "connect");
    assert!(d.execute(Command::Procedural(ProceduralCommand::BlendNurbs { a, edge_a: None, b: cube, edge_b: None, tension: 1.0 })).is_err());
}

#[test]
fn a_fillet_rounds_where_two_nurbs_objects_cross_and_trims_both_back() {
    fn area(m: &modelcraft_ops::PolyMesh) -> f32 {
        (0..m.face_count() as u32)
            .map(|f| {
                let p: Vec<glam::Vec3> = m.face_vertices(f).map(|i| m.position(i)).collect();
                (1..p.len().saturating_sub(1)).map(|k| (p[k] - p[0]).cross(p[k + 1] - p[0]).length() * 0.5).sum::<f32>()
            })
            .sum()
    }
    let mut quadrants = Vec::new();
    for (flip_a, flip_b) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut d = Document::new();
        // A 2 × 2 floor (y = 0) and the same patch stood up as a wall (x = 0): they cross along z.
        let floor = add(&mut d, "nurbs_patch");
        let wall = add(&mut d, "nurbs_patch");
        d.scene.edit(wall).unwrap().transform.rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let undo = d.undo.len();
        let j = format!(r#"{{"cmd":"procedural","op":"fillet_nurbs","a":{},"b":{},"radius":0.25,"flip_a":{flip_a},"flip_b":{flip_b}}}"#, floor.0, wall.0);
        let fillet = d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap().created[0];
        assert_eq!(d.undo.len(), undo + 1, "the fillet and both trims are one step");
        assert_eq!(d.scene.get(fillet).unwrap().kind.type_name(), "NURBS Fillet");
        // The fillet fills one quadrant of the corner, a quarter circle round (±r, ±r).
        let (lo, hi) = d.eval.evaluate(&d.scene, fillet).mesh.bounds();
        assert!((hi.x - lo.x - 0.25).abs() < 1e-3 && (hi.y - lo.y - 0.25).abs() < 1e-3, "{lo} {hi}");
        assert!(lo.x.abs().min(hi.x.abs()) < 1e-3 && lo.y.abs().min(hi.y.abs()) < 1e-3, "touching the crossing line: {lo} {hi}");
        quadrants.push((hi.x > 0.1, hi.y > 0.1));
        // Each patch keeps its half on the fillet's side, less the strip the fillet replaces.
        for id in [floor, wall] {
            let e = d.eval.evaluate(&d.scene, id);
            assert!(e.errors.is_empty(), "{:?}", e.errors);
            assert!((area(&e.mesh) - 2.0 * 0.75).abs() < 0.02, "{} m²", area(&e.mesh));
        }
    }
    quadrants.sort();
    quadrants.dedup();
    assert_eq!(quadrants.len(), 4, "each choice of sides rounds a different corner");
    // Refused: one surface twice and no radius. A locked surface is not trimmed, but can be
    // filleted without trimming.
    let mut d = Document::new();
    let floor = add(&mut d, "nurbs_patch");
    let wall = add(&mut d, "nurbs_patch");
    d.scene.edit(wall).unwrap().transform.rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let fillet = |a, b, radius, trim| Command::Procedural(ProceduralCommand::FilletNurbs { a, b, radius, flip_a: false, flip_b: false, trim });
    assert!(d.execute(fillet(floor, floor, 0.25, true)).is_err());
    assert!(d.execute(fillet(floor, wall, 0.0, true)).is_err());
    d.scene.edit(wall).unwrap().locked = true;
    assert!(d.execute(fillet(floor, wall, 0.25, true)).is_err());
    assert!(d.execute(fillet(floor, wall, 0.25, false)).is_ok());
}
