//! Tests of the Metaballs and Volume generators through the engine's commands.

use glam::Vec3;
use modelcraft_scene::generator::Generator;
use modelcraft_scene::{ObjectKind, Transform};

use super::*;

fn add(d: &mut Document, kind: &str) -> modelcraft_scene::ObjectId {
    d.execute(Command::Procedural(ProceduralCommand::AddGenerator { kind: kind.into(), inputs: vec![] })).unwrap().created[0]
}

fn closed(m: &modelcraft_mesh::PolyMesh) -> bool {
    m.face_count() > 0 && (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

#[test]
fn metaballs_flow_together_and_follow_their_balls() {
    let mut d = Document::new();
    let id = add(&mut d, "metaballs");
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.errors.is_empty(), "{:?}", e.errors);
    assert!(closed(&e.mesh));
    let before = e.mesh.bounds();
    // Moving a ball far away splits it off; the bounds grow.
    let ball = d.scene.children(id)[0];
    d.execute(Command::SetTransform { id: ball, transform: Transform { translation: Vec3::new(-5.0, 0.0, 0.0), ..Transform::default() } }).unwrap();
    let after = d.eval.evaluate(&d.scene, id).mesh.bounds();
    assert!(after.0.x < before.0.x - 3.0);
    // A lower threshold makes fatter blobs.
    let fat = Generator::Metaballs { threshold: 0.1, cell: 0.0 };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: fat })).unwrap();
    let wider = d.eval.evaluate(&d.scene, id).mesh.bounds();
    assert!(wider.1.x - wider.0.x > after.1.x - after.0.x);
    d.execute(Command::Undo).unwrap();
    assert!(
        matches!(d.scene.get(id).unwrap().kind, ObjectKind::Generator { generator: Generator::Metaballs { threshold, .. } } if (threshold - 0.3).abs() < 1e-6)
    );
}

#[test]
fn a_volume_adds_subtracts_and_intersects_its_meshes_as_solids() {
    let mut d = Document::new();
    let id = add(&mut d, "volume");
    let volume = |d: &mut Document| {
        let m = d.eval.evaluate(&d.scene, id).mesh;
        assert!(closed(&m), "closed");
        let (tris, _) = m.triangulate();
        tris.iter().map(|[a, b, c]| m.position(*a).dot(m.position(*b).cross(m.position(*c))) / 6.0).sum::<f32>()
    };
    let added = volume(&mut d);
    let mut cell = 0.0;
    for (blend, expect_less) in [(modelcraft_ops::implicit::Blend::Subtract, true), (modelcraft_ops::implicit::Blend::Intersect, true)] {
        let g = Generator::Volume { blend, smooth: 0.0, cell };
        d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g })).unwrap();
        let v = volume(&mut d);
        assert!((v < added) == expect_less, "{blend:?}: {v} vs {added}");
        cell = 0.05;
    }
    // Hostile numbers are clamped; a cell too fine for the sample limit is coarsened and noted.
    let g = Generator::Volume { blend: modelcraft_ops::implicit::Blend::Union, smooth: f32::NAN, cell: 1e-6 };
    d.execute(Command::Procedural(ProceduralCommand::SetGenerator { id, generator: g })).unwrap();
    let e = d.eval.evaluate(&d.scene, id);
    assert!(e.warnings.iter().any(|w| w.message.contains("coarsened")), "{:?}", e.warnings);
}
