//! The `quad_remesh` command with a density and guide splines: JSON, undo, replay, results
//! handed over from a worker, and refusals.

use modelcraft_ops::PolyMesh;
use modelcraft_ops::primitives::Primitive;
use modelcraft_ops::quad_remesh::{DensitySource, DensitySpec, quad_remesh_with};
use modelcraft_scene::ObjectId;

use crate::spline::SplineCommand as S;
use crate::{Command, Document, MaskOp};

/// A sphere and a circle spline lying on it.
fn scene() -> (Document, ObjectId, ObjectId) {
    let mut d = Document::new();
    let ball = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let ring = d.execute(Command::Spline(S::Add { kind: "circle".into(), parent: None, name: None })).unwrap().created[0];
    (d, ball, ring)
}

fn spec(source: DensitySource, weights: Vec<f32>) -> DensitySpec {
    DensitySpec { source, weights, strength: 1.0, invert: false, range: 2.0 }
}

fn remesh(id: ObjectId, density: Option<DensitySpec>, guide_splines: Vec<ObjectId>) -> Command {
    Command::QuadRemesh { id, target_faces: 300, edge_length: 0.0, crease_angle: 35.0, guides: vec![], symmetry: false, density, guide_splines }
}

/// Weights of 1 on the cap z > 0.5 of `id`'s evaluated surface (away from the circle).
fn top_weights(d: &mut Document, id: ObjectId) -> Vec<f32> {
    d.eval.evaluate(&d.scene, id).mesh.positions().iter().map(|p| if p.z > 0.5 { 1.0 } else { 0.0 }).collect()
}

#[test]
fn density_and_guide_splines_keep_their_json_form() {
    let (mut d, ball, ring) = scene();
    let cmd = remesh(ball, Some(spec(DensitySource::Weights, top_weights(&mut d, ball))), vec![ring]);
    let json = serde_json::to_string(&cmd).unwrap();
    assert!(json.contains("\"density\"") && json.contains("\"weights\"") && json.contains("\"guide_splines\""), "{json}");
    assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), cmd);
    // Written by hand: the defaults fill in.
    let hand = r#"{"cmd":"quad_remesh","id":1,"density":{"source":"vertex_color"},"guide_splines":[2]}"#;
    match serde_json::from_str::<Command>(hand).unwrap() {
        Command::QuadRemesh { density: Some(dn), guide_splines, target_faces, .. } => {
            assert_eq!(dn.source, DensitySource::VertexColor);
            assert_eq!((dn.strength, dn.range, dn.invert), (1.0, 2.0, false));
            assert!(dn.weights.is_empty());
            assert_eq!(guide_splines, vec![ObjectId(2)]);
            assert_eq!(target_faces, 2000);
        }
        other => panic!("{other:?}"),
    }
    // Without them the command is written as before.
    let plain = serde_json::to_string(&remesh(ball, None, vec![])).unwrap();
    assert!(!plain.contains("density") && !plain.contains("guide_splines"), "{plain}");
}

#[test]
fn a_remesh_with_density_and_a_guide_spline_undoes_and_replays_the_same() {
    let (mut d, ball, ring) = scene();
    let cmd = remesh(ball, Some(spec(DensitySource::Weights, top_weights(&mut d, ball))), vec![ring]);
    let job = d.quad_remesh_job(&cmd).unwrap();
    assert_eq!(job.options.guide_curves.len(), 1, "one curve from the circle");
    assert!(job.options.guide_curves[0].closed);
    assert_eq!(job.options.density.as_ref().map(|x| x.values.len()), Some(job.mesh.vertex_count()));
    let n = d.scene.len();
    let made = d.execute(cmd.clone()).unwrap().created[0];
    assert_eq!(d.scene.len(), n + 1);
    let m = d.eval.evaluate(&d.scene, made).mesh;
    assert!(m.validate().is_ok() && m.face_count() > 100, "{} faces", m.face_count());
    // The circle (radius 1 on z = 0, on the sphere) runs along edges of the result.
    let edges: Vec<(glam::Vec3, glam::Vec3)> = (0..m.edge_count() as u32)
        .map(|e| {
            let (a, b) = m.edge_vertices(e);
            (m.position(a), m.position(b))
        })
        .collect();
    let on_edge = |q: glam::Vec3| {
        edges.iter().any(|(a, b)| {
            let dir = *b - *a;
            let t = if dir.length_squared() > 0.0 { ((q - *a).dot(dir) / dir.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
            (*a + dir * t - q).length() < 0.08
        })
    };
    let near = (0..64)
        .filter(|k| {
            let t = std::f32::consts::TAU * *k as f32 / 64.0;
            on_edge(glam::Vec3::new(t.cos(), t.sin(), 0.0))
        })
        .count();
    assert!(near >= 56, "{near} of 64 circle points on an edge");
    // One undo step; redo brings the same mesh back.
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(made).is_none());
    d.execute(Command::Redo).unwrap();
    assert_eq!(*d.eval.evaluate(&d.scene, made).mesh, *m);
    // Replayed from its JSON on the same scene, it makes the same mesh.
    let (mut again, b2, r2) = scene();
    assert_eq!((b2, r2), (ball, ring));
    let replayed: Command = serde_json::from_str(&serde_json::to_string(&cmd).unwrap()).unwrap();
    let made2 = again.execute(replayed).unwrap().created[0];
    assert_eq!(*again.eval.evaluate(&again.scene, made2).mesh, *m);
}

#[test]
fn a_result_handed_over_is_used_only_for_its_own_job() {
    let (mut d, ball, ring) = scene();
    let cmd = remesh(ball, None, vec![ring]);
    let job = d.quad_remesh_job(&cmd).unwrap();
    let (computed, _) = quad_remesh_with(&job.mesh, &job.options, &mut |_| true).unwrap();
    // A result for another job is dropped and the command computes its own.
    let mut other = job.clone();
    other.options.target_faces = 100;
    d.ready_quad_remesh(other, PolyMesh::default());
    let a = d.execute(cmd.clone()).unwrap().created[0];
    assert_eq!(*d.eval.evaluate(&d.scene, a).mesh, computed);
    // The result for this job is taken as it is (a cube here, to tell it apart).
    let cube = Primitive::default_of("cube").unwrap().build().unwrap();
    d.ready_quad_remesh(job, cube.clone());
    let b = d.execute(cmd.clone()).unwrap().created[0];
    assert_eq!(*d.eval.evaluate(&d.scene, b).mesh, cube);
    // Taken once: the next run computes again.
    let c = d.execute(cmd).unwrap().created[0];
    assert_eq!(*d.eval.evaluate(&d.scene, c).mesh, computed);
}

#[test]
fn the_sculpt_mask_sets_the_density() {
    let (mut d, ball, _) = scene();
    let cmd = remesh(ball, Some(spec(DensitySource::Mask, vec![])), vec![]);
    let n = d.scene.len();
    let e = d.execute(cmd.clone()).unwrap_err().to_string();
    assert!(e.contains("sculpt mask"), "{e}");
    assert_eq!(d.scene.len(), n);
    d.execute(Command::BeginSculpt { id: ball }).unwrap();
    d.execute(Command::SculptMask { id: ball, op: MaskOp::Fill }).unwrap();
    let job = d.quad_remesh_job(&cmd).unwrap();
    let values = job.options.density.map(|x| x.values).unwrap_or_default();
    assert_eq!(values.len(), job.mesh.vertex_count());
    assert!(values.iter().all(|v| *v == 1.0));
    assert!(d.execute(cmd).is_ok());
}

#[test]
fn bad_densities_and_guides_are_refused_with_nothing_added() {
    let (mut d, ball, ring) = scene();
    let n = d.scene.len();
    let count = d.eval.evaluate(&d.scene, ball).mesh.vertex_count();
    let refused = [
        remesh(ball, Some(spec(DensitySource::VertexColor, vec![])), vec![]),
        remesh(ball, Some(spec(DensitySource::Weights, vec![0.5; count + 3])), vec![]),
        remesh(ball, Some(spec(DensitySource::Weights, vec![])), vec![]),
        remesh(ball, None, vec![ball]),
        remesh(ball, None, vec![ObjectId(9999)]),
        remesh(ball, None, vec![ring; crate::quad_remesh::MAX_GUIDE_SPLINES + 1]),
        remesh(ring, None, vec![]),
    ];
    for cmd in refused {
        assert!(d.execute(cmd.clone()).is_err(), "{cmd:?}");
        assert_eq!(d.scene.len(), n);
    }
    // Odd numbers in the weights and settings are clamped; the same spline twice counts once.
    let mut wild = spec(DensitySource::Weights, (0..count).map(|i| [f32::NAN, -1.0, 7.0, f32::INFINITY][i % 4]).collect());
    wild.strength = f32::NAN;
    wild.range = 1e9;
    let cmd = remesh(ball, Some(wild), vec![ring, ring]);
    assert_eq!(d.quad_remesh_job(&cmd).unwrap().options.guide_curves.len(), 1);
    assert!(d.execute(cmd).is_ok());
}
