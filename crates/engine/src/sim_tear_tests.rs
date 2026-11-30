//! Tearing cloth through commands: the bake records which faces tore, the evaluated mesh loses
//! them frame by frame and keeps every vertex, and the project saves it.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::cloth::ClothSettings;

use crate::sim::SimCommand as S;
use crate::{Command, Document};

/// A 1 m sheet of 8 × 8 quads standing at `y`, held along its edge at the lowest X, with a cloth
/// that is soft, heavy and tears at `tear` (0: off).
fn torn_sheet(d: &mut Document, tear: f32) -> (ObjectId, ObjectId) {
    let mesh = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Sheet".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Plane { width: 1.0, depth: 1.0, segments: 8 } }).unwrap();
    d.execute(Command::SetTransform { id: mesh, transform: Transform { translation: Vec3::new(0.0, 2.0, 0.0), ..Default::default() } }).unwrap();
    let rest = d.eval.evaluate(&d.scene, mesh).mesh;
    let low = rest.positions().iter().map(|p| p.x).fold(f32::MAX, f32::min);
    let pinned: Vec<u32> = rest.positions().iter().enumerate().filter(|(_, p)| p.x < low + 1e-3).map(|(i, _)| i as u32).collect();
    assert_eq!(pinned.len(), 9);
    let sim = d.execute(Command::Sim(S::Add { mesh, kind: "cloth".into() })).unwrap().created[0];
    let cloth = ClothSettings { stretch: 0.3, gravity: [0.0, -60.0, 0.0], collide: false, pinned, tear, ..ClothSettings::default() };
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Cloth(cloth) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(48.0),
        fps: Some(24.0),
        substeps: Some(4),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    (mesh, sim)
}

fn faces_at(d: &mut Document, mesh: ObjectId, frame: f64) -> (usize, usize) {
    d.set_frame(frame);
    let m = d.eval.evaluate(&d.scene, mesh).mesh;
    (m.face_count(), m.vertex_count())
}

fn attributes_of(d: &Document, sim: ObjectId) -> Option<std::sync::Arc<modelcraft_sim::FrameCache>> {
    match &d.scene.get(sim)?.kind {
        ObjectKind::Sim { sim } => sim.attributes.clone(),
        _ => None,
    }
}

#[test]
fn a_tearing_sheet_loses_faces_as_it_plays_and_keeps_every_vertex() {
    let mut d = Document::new();
    let (mesh, sim) = torn_sheet(&mut d, 1.15);
    d.bake_sim(sim).unwrap();
    assert!(attributes_of(&d, sim).is_some(), "the torn faces are baked beside the points");
    assert_eq!(faces_at(&mut d, mesh, 1.0), (64, 81), "whole at the start");
    let (faces, verts) = faces_at(&mut d, mesh, 48.0);
    assert!(faces < 64, "torn by the end: {faces} faces");
    assert_eq!(verts, 81, "the vertices stay, so the cache still fits the mesh");
    // Faces only ever go: the count never rises as the timeline plays.
    let mut last = 64;
    for f in 1..=48 {
        let (n, _) = faces_at(&mut d, mesh, f64::from(f));
        assert!(n <= last, "frame {f}: {n} faces after {last}");
        last = n;
    }
    // Switching tearing off and baking again gives the whole sheet back and drops the mask.
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Cloth(mut c) = s.kind.clone() else { panic!() };
    c.tear = 0.0;
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Cloth(c) })).unwrap();
    d.bake_sim(sim).unwrap();
    assert!(attributes_of(&d, sim).is_none());
    assert_eq!(faces_at(&mut d, mesh, 48.0).0, 64);
}

#[test]
fn torn_faces_are_saved_with_the_project() {
    let dir = std::env::temp_dir().join(format!("mc-sim-tear-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("tear.modelcraft");
    let mut d = Document::new();
    let (mesh, sim) = torn_sheet(&mut d, 1.15);
    d.bake_sim(sim).unwrap();
    let sum = attributes_of(&d, sim).unwrap().checksum();
    let torn = faces_at(&mut d, mesh, 48.0).0;
    d.save_as(&p).unwrap();
    let mut again = Document::open(&p).unwrap();
    assert_eq!(attributes_of(&again, sim).unwrap().checksum(), sum);
    assert!(!again.sim_stale(sim));
    assert_eq!(faces_at(&mut again, mesh, 48.0).0, torn);
    let _ = std::fs::remove_dir_all(dir);
}
