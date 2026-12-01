//! NURBS splines through commands: the starting curves sample exactly and close where they
//! should, spline generators take them, every edit is one undo step, edits that would break the
//! curve are refused, and the source round-trips as JSON with its own tag.

use modelcraft_scene::nurbs_object::NurbsCurve;
use modelcraft_scene::splines::SplineSource;
use modelcraft_scene::{ObjectId, ObjectKind};

use crate::{Command, Document, SplineCommand};

fn add(d: &mut Document, kind: &str) -> ObjectId {
    d.execute(Command::Spline(SplineCommand::Add { kind: kind.into(), parent: None, name: None })).unwrap().created[0]
}

fn curve(d: &Document, id: ObjectId) -> NurbsCurve {
    match &d.scene.get(id).unwrap().kind {
        ObjectKind::Spline { source: SplineSource::Nurbs { curve, .. }, .. } => curve.clone(),
        other => panic!("not a NURBS spline: {other:?}"),
    }
}

#[test]
fn nurbs_splines_draw_exactly_and_feed_spline_generators() {
    let mut d = Document::new();
    let circle = add(&mut d, "nurbs_circle");
    assert_eq!(d.scene.get(circle).unwrap().name, "NURBS Circle");
    let e = d.eval.spline(&d.scene, circle).unwrap();
    assert!(e.error.is_none(), "{:?}", e.error);
    assert_eq!(e.lines.len(), 1);
    assert!(e.lines[0].closed, "a circle is a closed curve");
    assert!(e.lines[0].points.iter().all(|p| (p.length() - 1.0).abs() < 1e-5), "every point on the unit circle");
    let free = add(&mut d, "nurbs_curve");
    let e = d.eval.spline(&d.scene, free).unwrap();
    assert!(!e.lines[0].closed && e.lines[0].points.len() > 16);
    // The existing generators read it like any spline: an extruded circle is a tube.
    let tube = d.execute(Command::Spline(SplineCommand::AddGenerator { kind: "extrude".into(), inputs: vec![circle] })).unwrap().created[0];
    let mesh = d.eval.evaluate(&d.scene, tube).mesh;
    assert!(mesh.face_count() > 16, "{} faces", mesh.face_count());
}

#[test]
fn every_nurbs_spline_edit_is_one_undo_step() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_curve");
    let start = curve(&d, id);
    let undo = d.undo.len();
    let edits = [
        SplineCommand::SetNurbsPoint { id, index: 2, position: [0.0, 1.0, 1.0], weight: 2.0 },
        SplineCommand::InsertNurbsKnot { id, at: 0.5 },
        SplineCommand::SetNurbsDegree { id, degree: 2 },
        SplineCommand::SetNurbsTolerance { id, tolerance: 0.05 },
    ];
    for (i, cmd) in edits.into_iter().enumerate() {
        d.execute(Command::Spline(cmd)).unwrap();
        assert_eq!(d.undo.len(), undo + i + 1);
    }
    let c = curve(&d, id);
    assert_eq!((c.points().len(), c.degree()), (6, 2));
    match &d.scene.get(id).unwrap().kind {
        ObjectKind::Spline { source: SplineSource::Nurbs { tolerance, .. }, .. } => assert_eq!(*tolerance, 0.05),
        _ => panic!("not a NURBS spline"),
    }
    for _ in 0..4 {
        d.execute(Command::Undo).unwrap();
    }
    assert_eq!(curve(&d, id), start);
    // Make Editable turns it into ordinary points that follow the curve.
    d.execute(Command::Spline(SplineCommand::MakeEditable { id })).unwrap();
    assert!(matches!(&d.scene.get(id).unwrap().kind, ObjectKind::Spline { source: SplineSource::Curve { .. }, .. }));
}

#[test]
fn nurbs_spline_edits_that_would_break_it_are_refused() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_circle");
    let before = curve(&d, id);
    let bad = [
        SplineCommand::SetNurbsPoint { id, index: 9, position: [0.0; 3], weight: 1.0 },
        SplineCommand::SetNurbsPoint { id, index: 0, position: [f64::INFINITY, 0.0, 0.0], weight: 1.0 },
        SplineCommand::SetNurbsPoint { id, index: 0, position: [0.0; 3], weight: 0.0 },
        SplineCommand::InsertNurbsKnot { id, at: 0.0 },
        SplineCommand::SetNurbsDegree { id, degree: 9 },
        SplineCommand::SetNurbsDegree { id, degree: 0 },
    ];
    for cmd in bad {
        assert!(d.execute(Command::Spline(cmd.clone())).is_err(), "{cmd:?}");
        assert_eq!(curve(&d, id), before);
    }
    let plain = add(&mut d, "circle");
    assert!(d.execute(Command::Spline(SplineCommand::InsertNurbsKnot { id: plain, at: 0.5 })).is_err());
    assert!(d.execute(Command::Spline(SplineCommand::SetNurbsTolerance { id: plain, tolerance: 0.1 })).is_err());
}

#[test]
fn a_nurbs_spline_round_trips_as_json_with_its_own_tag() {
    let mut d = Document::new();
    let id = add(&mut d, "nurbs_curve");
    let j = format!(r#"{{"cmd":"spline","op":"set_nurbs_point","id":{},"index":0,"position":[-3.0,0.0,0.0],"weight":1.0}}"#, id.0);
    d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap();
    assert_eq!(curve(&d, id).points()[0], glam::DVec3::new(-3.0, 0.0, 0.0));
    let ObjectKind::Spline { source, .. } = d.scene.get(id).unwrap().kind.clone() else { panic!("not a spline") };
    let text = serde_json::to_string(&source).unwrap();
    assert!(text.starts_with(r#"{"type":"nurbs""#), "{text}");
    let back: SplineSource = serde_json::from_str(&text).unwrap();
    let (SplineSource::Nurbs { curve: a, .. }, SplineSource::Nurbs { curve: b, .. }) = (&source, &back) else { panic!("not NURBS") };
    assert_eq!((a.degree(), a.knots()), (b.degree(), b.knots()));
    assert!(a.points().iter().zip(b.points()).all(|(p, q)| p.distance(*q) < 1e-12));
    // A stored curve with too high a degree for its points is refused when read.
    let broken = text.replacen(r#""degree":3"#, r#""degree":7"#, 1);
    assert_ne!(broken, text);
    assert!(serde_json::from_str::<SplineSource>(&broken).is_err());
}

#[test]
fn a_nurbs_loft_goes_exactly_through_its_nurbs_splines_and_follows_them() {
    use modelcraft_scene::SplineGen;
    let mut d = Document::new();
    let loft = d.execute(Command::Spline(SplineCommand::AddGenerator { kind: "nurbs_loft".into(), inputs: vec![] })).unwrap().created[0];
    assert_eq!(d.scene.get(loft).unwrap().name, "NURBS Loft");
    let rings = d.scene.spline_children(loft);
    assert_eq!(rings.len(), 3);
    let e = d.eval.evaluate(&d.scene, loft);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    // The end rings sit at y = 0 and 2; the surface swells through the middle ring (radius 1.6 at
    // y = 1; the kernel's tests check that it passes through it exactly).
    let (lo, hi) = e.mesh.bounds();
    assert!(lo.y.abs() < 1e-4 && (hi.y - 2.0).abs() < 1e-4, "{lo} {hi}");
    let widest = e.mesh.positions().iter().map(|p| glam::Vec2::new(p.x, p.z).length()).fold(0.0f32, f32::max);
    assert!((1.59..1.75).contains(&widest), "widest {widest}");
    // Moving a control point of a section changes the surface.
    let before = e.mesh.bounds();
    d.execute(Command::Spline(SplineCommand::SetNurbsPoint { id: rings[1], index: 0, position: [2.0, 0.0, 0.0], weight: 1.0 })).unwrap();
    let after = d.eval.evaluate(&d.scene, loft).mesh.bounds();
    assert!(after.1.x > before.1.x + 0.5, "{before:?} {after:?}");
    // The options are one undo step each.
    let undo = d.undo.len();
    let generator = SplineGen::NurbsLoft(modelcraft_scene::spline_gen::NurbsLoftOptions { degree: 1, tolerance: 0.01 });
    d.execute(Command::Spline(SplineCommand::SetGenerator { id: loft, generator })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    assert!(d.eval.evaluate(&d.scene, loft).errors.is_empty());
    // An ordinary spline inside it is named in the error.
    let plain = add(&mut d, "circle");
    d.scene.reparent(plain, Some(loft)).unwrap();
    let e = d.eval.evaluate(&d.scene, loft);
    assert!(e.errors.iter().any(|m| m.message.contains("Circle") && m.message.contains("not a NURBS spline")), "{:?}", e.errors);
    assert_eq!(e.mesh.face_count(), 0);
}

fn area(m: &modelcraft_ops::PolyMesh) -> f32 {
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
fn nurbs_extrude_revolve_planar_and_birail_make_exact_surfaces() {
    use modelcraft_scene::SplineGen;
    let mut d = Document::new();
    let mut make = |kind: &str| -> (ObjectId, modelcraft_scene::Evaluated) {
        let id = d.execute(Command::Spline(SplineCommand::AddGenerator { kind: kind.into(), inputs: vec![] })).unwrap().created[0];
        let e = d.eval.evaluate(&d.scene, id);
        assert!(e.errors.is_empty(), "{kind}: {:?}", e.errors);
        assert!(e.mesh.face_count() > 0, "{kind}");
        (id, e)
    };
    // A unit ring pushed 2 along its plane's normal: a tube of radius 1 and height 2.
    let (extrude, e) = make("nurbs_extrude");
    let (lo, hi) = e.mesh.bounds();
    assert!(((hi.y - lo.y) - 2.0).abs() < 1e-4 && (hi.x - 1.0).abs() < 1e-3, "{lo} {hi}");
    // The same ring filled: a flat disc of area π.
    let (_, e) = make("nurbs_planar");
    assert!((area(&e.mesh) - std::f32::consts::PI).abs() < 0.01, "area {}", area(&e.mesh));
    assert!(e.mesh.bounds().1.y.abs() < 1e-5);
    // The profile turned a full circle about Y.
    let (_, e) = make("nurbs_revolve");
    let (lo, hi) = e.mesh.bounds();
    assert!((lo.x + hi.x).abs() < 0.05 && (lo.z + hi.z).abs() < 0.05 && hi.x > 1.2, "{lo} {hi}");
    // The arc carried along both rails, from z = 0 to 4.
    let (birail, e) = make("nurbs_birail");
    let (lo, hi) = e.mesh.bounds();
    assert!(lo.z.abs() < 1e-4 && (hi.z - 4.0).abs() < 1e-4, "{lo} {hi}");
    // A birail without its second rail says what it needs.
    let rails = d.scene.spline_children(birail);
    d.scene.reparent(rails[2], None).unwrap();
    let e = d.eval.evaluate(&d.scene, birail);
    assert!(e.errors.iter().any(|m| m.message.contains("three NURBS splines")), "{:?}", e.errors);
    // An open curve cannot be filled.
    let planar = d.execute(Command::Spline(SplineCommand::AddGenerator { kind: "nurbs_planar".into(), inputs: vec![] })).unwrap().created[0];
    let ring = d.scene.spline_children(planar)[0];
    d.execute(Command::Spline(SplineCommand::SetNurbsDegree { id: ring, degree: 1 })).unwrap();
    let open = add(&mut d, "nurbs_curve");
    d.scene.reparent(open, Some(planar)).unwrap();
    let e = d.eval.evaluate(&d.scene, planar);
    assert!(e.errors.iter().any(|m| m.message.contains("closed")), "{:?}", e.errors);
    // An option is one undo step.
    let undo = d.undo.len();
    let o = modelcraft_scene::spline_gen::NurbsSurfaceOptions { distance: -3.0, ..Default::default() };
    d.execute(Command::Spline(SplineCommand::SetGenerator { id: extrude, generator: SplineGen::NurbsExtrude(o) })).unwrap();
    assert_eq!(d.undo.len(), undo + 1);
    let (lo, hi) = d.eval.evaluate(&d.scene, extrude).mesh.bounds();
    assert!(((hi.y - lo.y) - 3.0).abs() < 1e-4, "{lo} {hi}");
}

#[test]
fn a_nurbs_spline_projects_onto_a_nurbs_object_as_placed() {
    use crate::ProceduralCommand;
    use modelcraft_scene::Transform;
    let mut d = Document::new();
    let patch = d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: "nurbs_patch".into(), inputs: vec![] })).unwrap().created[0];
    let ring = add(&mut d, "nurbs_circle");
    // Lifted one unit and shrunk to radius 0.5 by its transform: the projection sees it as placed.
    d.scene.edit(ring).unwrap().transform = Transform { translation: glam::Vec3::Y, scale: glam::Vec3::splat(0.5), ..Transform::default() };
    let undo = d.undo.len();
    let j = format!(r#"{{"cmd":"spline","op":"project_onto","spline":{},"surface":{},"direction":[0,-1,0]}}"#, ring.0, patch.0);
    let shadow = d.execute(serde_json::from_str::<Command>(&j).unwrap()).unwrap().created[0];
    assert_eq!(d.undo.len(), undo + 1);
    assert!(d.scene.get(shadow).unwrap().name.contains("Projected"));
    let e = d.eval.spline(&d.scene, shadow).unwrap();
    assert!(e.error.is_none(), "{:?}", e.error);
    for p in &e.lines[0].points {
        assert!(p.y.abs() < 1e-4 && (glam::Vec2::new(p.x, p.z).length() - 0.5).abs() < 3e-3, "{p}");
    }
    // The nearest points give the same ring.
    assert!(d.execute(Command::Spline(SplineCommand::ProjectOnto { spline: ring, surface: patch, direction: None })).is_ok());
    // Refused: an ordinary spline, a target that is not a NURBS object, no direction, a miss.
    let plain = add(&mut d, "circle");
    assert!(d.execute(Command::Spline(SplineCommand::ProjectOnto { spline: plain, surface: patch, direction: None })).is_err());
    assert!(d.execute(Command::Spline(SplineCommand::ProjectOnto { spline: ring, surface: plain, direction: None })).is_err());
    assert!(d.execute(Command::Spline(SplineCommand::ProjectOnto { spline: ring, surface: patch, direction: Some([0.0; 3]) })).is_err());
    d.scene.edit(ring).unwrap().transform.translation = glam::Vec3::new(10.0, 1.0, 0.0);
    assert!(d.execute(Command::Spline(SplineCommand::ProjectOnto { spline: ring, surface: patch, direction: Some([0.0, -1.0, 0.0]) })).is_err());
}
