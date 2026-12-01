//! Grabbing cloth through commands: a grab is one undo step, every bake replays it, the cloth
//! follows it and then hangs or holds, and bad grabs are refused.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::cloth::{ClothGrab, ClothSettings, MAX_GRABS};

use crate::sim::SimCommand as S;
use crate::{Command, Document};

/// A 1 m sheet of 8 × 8 quads at height 2 held along its edge at the lowest X, with a cloth
/// that does not collide: (mesh, cloth, the middle vertex of the free edge).
fn sheet(d: &mut Document) -> (ObjectId, ObjectId, u32) {
    let mesh = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Sheet".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: mesh, primitive: Primitive::Plane { width: 1.0, depth: 1.0, segments: 8 } }).unwrap();
    d.execute(Command::SetTransform { id: mesh, transform: Transform { translation: Vec3::new(0.0, 2.0, 0.0), ..Default::default() } }).unwrap();
    let rest = d.eval.evaluate(&d.scene, mesh).mesh;
    let p = rest.positions();
    let low = p.iter().map(|q| q.x).fold(f32::MAX, f32::min);
    let high = p.iter().map(|q| q.x).fold(f32::MIN, f32::max);
    let pinned: Vec<u32> = p.iter().enumerate().filter(|(_, q)| q.x < low + 1e-3).map(|(i, _)| i as u32).collect();
    let tip = p.iter().enumerate().filter(|(_, q)| q.x > high - 1e-3).min_by(|a, b| a.1.z.abs().total_cmp(&b.1.z.abs())).map(|(i, _)| i as u32).unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh, kind: "cloth".into() })).unwrap().created[0];
    let cloth = ClothSettings { collide: false, pinned, ..ClothSettings::default() };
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
    (mesh, sim, tip)
}

fn grabs(d: &Document, sim: ObjectId) -> Vec<ClothGrab> {
    match &d.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Cloth(c) => c.grabs.clone(),
            _ => panic!("not cloth"),
        },
        _ => panic!("not a simulation"),
    }
}

fn point(d: &mut Document, mesh: ObjectId, v: u32, frame: f64) -> Vec3 {
    d.set_frame(frame);
    let m = d.scene.world_matrix(mesh);
    m.transform_point3(d.eval.evaluate(&d.scene, mesh).mesh.positions()[v as usize])
}

#[test]
fn a_typed_grab_lifts_the_free_edge_and_holds_it_until_undone() {
    let mut d = Document::new();
    let (mesh, sim, tip) = sheet(&mut d);
    // The free edge hangs for 11 frames, then is lifted 1 m over 12 frames and held there.
    let grab = ClothGrab::linear(vec![tip], 0.1, 12.0, [0.0, 1.0, 0.0], 12, true);
    let undo = d.undo.len();
    d.execute(Command::Sim(S::Grab { id: sim, grab })).unwrap();
    assert_eq!(d.undo.len(), undo + 1, "one undo step");
    assert_eq!(grabs(&d, sim).len(), 1);
    d.bake_sim(sim).unwrap();
    let before = point(&mut d, mesh, tip, 12.0);
    let after = point(&mut d, mesh, tip, 48.0);
    assert!((after.y - before.y - 1.0).abs() < 0.02, "lifted from {before} to {after}");
    // Undo the bake and the grab; the bake then lets the edge hang.
    d.execute(Command::Undo).unwrap();
    d.execute(Command::Undo).unwrap();
    assert!(grabs(&d, sim).is_empty());
    d.bake_sim(sim).unwrap();
    let hangs = point(&mut d, mesh, tip, 48.0);
    assert!(hangs.y < after.y - 0.5, "without the grab the edge hangs: {hangs} against {after}");
}

#[test]
fn grabs_go_through_json_are_cleared_and_bad_ones_are_refused() {
    let mut d = Document::new();
    let (_, sim, tip) = sheet(&mut d);
    let j = format!(r#"{{"cmd":"sim","op":"grab","id":{},"grab":{{"vertices":[{tip}],"start":3,"path":[[0,0,0],[0,0.5,0]]}}}}"#, sim.0);
    let cmd: Command = serde_json::from_str(&j).unwrap();
    d.execute(cmd).unwrap();
    let g = grabs(&d, sim);
    assert_eq!((g[0].radius, g[0].hold, g[0].path.len()), (0.0, false, 2));
    // Refused: no vertex, a start that is not a frame, and grabbing something that is not cloth.
    assert!(
        d.execute(Command::Sim(S::Grab { id: sim, grab: ClothGrab { vertices: Vec::new(), radius: 0.0, start: 1.0, path: vec![[0.0; 3]], hold: false } }))
            .is_err()
    );
    assert!(
        d.execute(Command::Sim(S::Grab { id: sim, grab: ClothGrab { vertices: vec![tip], radius: 0.0, start: f64::NAN, path: vec![[0.0; 3]], hold: false } }))
            .is_err()
    );
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let body = d.execute(Command::Sim(S::Add { mesh: cube, kind: "rigid_active".into() })).unwrap().created[0];
    assert!(d.execute(Command::Sim(S::Grab { id: body, grab: ClothGrab::linear(vec![0], 0.0, 1.0, [0.0, 1.0, 0.0], 2, false) })).is_err());
    // At most MAX_GRABS.
    for _ in 1..MAX_GRABS {
        d.execute(Command::Sim(S::Grab { id: sim, grab: ClothGrab::linear(vec![tip], 0.0, 1.0, [0.0, 0.1, 0.0], 2, false) })).unwrap();
    }
    assert!(d.execute(Command::Sim(S::Grab { id: sim, grab: ClothGrab::linear(vec![tip], 0.0, 1.0, [0.0, 0.1, 0.0], 2, false) })).is_err());
    // Clear all of them in one step; clearing none is refused.
    d.execute(Command::Sim(S::ClearGrabs { id: sim })).unwrap();
    assert!(grabs(&d, sim).is_empty());
    assert!(d.execute(Command::Sim(S::ClearGrabs { id: sim })).is_err());
}
