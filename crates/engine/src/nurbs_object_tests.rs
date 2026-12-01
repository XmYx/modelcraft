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
