//! Tests of the `retopo` commands: a face on a sphere makes a new mesh on its surface, faces,
//! strips and relax add one history step and one undo step each, and bad input is refused.

use super::*;
use glam::Vec3;
use modelcraft_ops::retopo::Corner;
use modelcraft_scene::{ObjectId, StepOp, Transform};

fn sphere(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0]
}

fn pt(x: f32, y: f32, z: f32) -> Corner {
    Corner::Point { p: Vec3::new(x, y, z) }
}

fn retopo(d: &mut Document, c: RetopoCommand) -> Result<Outcome, EngineError> {
    d.execute(Command::Retopo(c))
}

fn first_face(d: &mut Document, reference: ObjectId) -> ObjectId {
    let corners = vec![pt(-0.3, -0.3, 2.0), pt(0.3, -0.3, 2.0), pt(0.3, 0.3, 2.0), pt(-0.3, 0.3, 2.0)];
    retopo(d, RetopoCommand::Face { id: None, reference, corners, symmetry: false, offset: None }).unwrap().created[0]
}

fn mesh(d: &mut Document, id: ObjectId) -> std::sync::Arc<modelcraft_mesh::PolyMesh> {
    d.eval.evaluate(&d.scene, id).mesh
}

/// The largest distance of a world point of `id` from the sphere of radius 1 at `centre`.
fn off_sphere(d: &mut Document, id: ObjectId, centre: Vec3) -> f32 {
    let w = d.scene.world_matrix(id);
    let m = mesh(d, id);
    m.positions().iter().map(|p| ((w.transform_point3(*p) - centre).length() - 1.0).abs()).fold(0.0, f32::max)
}

#[test]
fn a_face_on_a_sphere_makes_a_mesh_on_its_surface_then_strips_and_relax() {
    let mut d = Document::new();
    let s = sphere(&mut d);
    let r = first_face(&mut d, s);
    assert_ne!(r, s);
    assert_eq!(mesh(&mut d, r).face_count(), 1);
    assert!(off_sphere(&mut d, r, Vec3::ZERO) < 0.03, "the points sit on the sphere");
    // Extend the right edge: one step, one undo.
    let m = mesh(&mut d, r);
    let right = (0..m.edge_count() as u32)
        .find(|e| {
            let (a, b) = m.edge_vertices(*e);
            m.position(a).x > 0.0 && m.position(b).x > 0.0
        })
        .unwrap();
    retopo(&mut d, RetopoCommand::Extend { id: r, reference: s, edges: vec![right], distance: None, to: None, symmetry: false, offset: None }).unwrap();
    assert_eq!(mesh(&mut d, r).face_count(), 2);
    let steps = |d: &Document| match &d.scene.get(r).unwrap().kind {
        modelcraft_scene::ObjectKind::Mesh { steps, .. } => steps.iter().map(|s| s.op.clone()).collect::<Vec<_>>(),
        _ => vec![],
    };
    assert!(matches!(steps(&d).as_slice(), [StepOp::AddFaces { .. }]));
    // Relax and project add a place_points step (nothing to relax inside two quads: refused).
    assert!(retopo(&mut d, RetopoCommand::Relax { id: r, reference: s, verts: vec![], iterations: 5, symmetry: false, offset: None }).is_err());
    assert_eq!(steps(&d).len(), 1, "a refused command adds nothing");
    // Move the sphere: projecting puts the points on it where it is now.
    d.execute(Command::SetTransform { id: s, transform: Transform { translation: Vec3::new(0.0, 0.0, 0.5), ..Transform::default() } }).unwrap();
    retopo(&mut d, RetopoCommand::Project { id: r, reference: s, verts: vec![], symmetry: false, offset: None }).unwrap();
    assert!(off_sphere(&mut d, r, Vec3::new(0.0, 0.0, 0.5)) < 0.03);
    assert!(matches!(steps(&d).last(), Some(StepOp::PlacePoints { .. })));
    // Undo steps back one command at a time.
    d.execute(Command::Undo).unwrap();
    assert_eq!(steps(&d).len(), 1);
    d.execute(Command::Undo).unwrap(); // the move of the sphere
    d.execute(Command::Undo).unwrap();
    assert_eq!(mesh(&mut d, r).face_count(), 1);
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(r).is_none());
}

#[test]
fn faces_join_existing_vertices_and_mirror_with_symmetry() {
    let mut d = Document::new();
    let s = sphere(&mut d);
    let corners = vec![pt(0.0, -0.3, 2.0), pt(0.4, -0.3, 2.0), pt(0.4, 0.3, 2.0), pt(0.0, 0.3, 2.0)];
    let r = retopo(&mut d, RetopoCommand::Face { id: None, reference: s, corners, symmetry: true, offset: None }).unwrap().created[0];
    let m = mesh(&mut d, r);
    assert_eq!((m.vertex_count(), m.face_count()), (6, 2), "the mirror image shares the middle edge");
    // A triangle from two existing vertices and a point joins up.
    let top: Vec<u32> = (0..m.vertex_count() as u32).filter(|v| m.position(*v).y > 0.0 && m.position(*v).x >= 0.0).collect();
    let corners = vec![Corner::Vertex { v: top[0] }, Corner::Vertex { v: top[1] }, pt(0.2, 0.7, 2.0)];
    retopo(&mut d, RetopoCommand::Face { id: Some(r), reference: s, corners, symmetry: false, offset: None }).unwrap();
    let m = mesh(&mut d, r);
    assert_eq!((m.vertex_count(), m.face_count()), (7, 3));
    m.validate().unwrap();
}

#[test]
fn hostile_retopology_commands_are_refused() {
    let mut d = Document::new();
    let s = sphere(&mut d);
    // No such reference; a reference with nothing to draw on (a group).
    let face = |reference| RetopoCommand::Face {
        id: None,
        reference,
        corners: vec![pt(0.0, 0.0, 2.0), pt(0.3, 0.0, 2.0), pt(0.3, 0.3, 2.0)],
        symmetry: false,
        offset: None,
    };
    assert!(retopo(&mut d, face(ObjectId(999))).is_err());
    let g = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(retopo(&mut d, face(g)).is_err());
    // Not a number; a bad offset; a vertex for a new mesh.
    let nan = RetopoCommand::Face {
        id: None,
        reference: s,
        corners: vec![pt(f32::NAN, 0.0, 2.0), pt(0.3, 0.0, 2.0), pt(0.3, 0.3, 2.0)],
        symmetry: false,
        offset: None,
    };
    assert!(retopo(&mut d, nan).is_err());
    let off = RetopoCommand::Face {
        id: None,
        reference: s,
        corners: vec![pt(0.0, 0.0, 2.0), pt(0.3, 0.0, 2.0), pt(0.3, 0.3, 2.0)],
        symmetry: false,
        offset: Some(f32::INFINITY),
    };
    assert!(retopo(&mut d, off).is_err());
    let vtx = RetopoCommand::Face {
        id: None,
        reference: s,
        corners: vec![Corner::Vertex { v: 0 }, pt(0.3, 0.0, 2.0), pt(0.3, 0.3, 2.0)],
        symmetry: false,
        offset: None,
    };
    assert!(retopo(&mut d, vtx).is_err());
    // Degenerate: on a line.
    let line =
        RetopoCommand::Face { id: None, reference: s, corners: vec![pt(0.0, 0.0, 2.0), pt(0.0, 0.0, 3.0), pt(0.3, 0.0, 2.0)], symmetry: false, offset: None };
    assert!(retopo(&mut d, line).is_err());
    // Its own reference, edges and vertices that do not exist.
    let r = first_face(&mut d, s);
    assert!(retopo(&mut d, RetopoCommand::Relax { id: r, reference: r, verts: vec![], iterations: 3, symmetry: false, offset: None }).is_err());
    assert!(retopo(&mut d, RetopoCommand::Extend { id: r, reference: s, edges: vec![77], distance: None, to: None, symmetry: false, offset: None }).is_err());
    assert!(retopo(&mut d, RetopoCommand::Project { id: r, reference: s, verts: vec![77], symmetry: false, offset: None }).is_err());
    assert!(
        retopo(&mut d, RetopoCommand::Extend { id: s, reference: r, edges: vec![0], distance: None, to: None, symmetry: false, offset: None }).is_err(),
        "a closed sphere has no border"
    );
    assert_eq!(mesh(&mut d, r).face_count(), 1);
    // The JSON form round-trips, and every op is listed once.
    let c = Command::Retopo(RetopoCommand::Extend { id: r, reference: s, edges: vec![1, 2], distance: Some(0.2), to: None, symmetry: true, offset: None });
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains("\"cmd\":\"retopo\"") && j.contains("\"op\":\"extend\""), "{j}");
    assert_eq!(serde_json::from_str::<Command>(&j).unwrap(), c);
    for (op, _) in retopo::COMMANDS {
        assert!(["face", "extend", "relax", "project"].contains(op));
    }
}
