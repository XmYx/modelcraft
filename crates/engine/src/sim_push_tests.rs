//! Cloth that pushes rigid bodies, through commands: baking either one bakes both, the body moves
//! under the cloth, the caches go stale together, and switching the push off goes back to a cloth
//! that only lands on the body.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::cloth::ClothSettings;
use modelcraft_sim::rigid::RigidSettings;

use crate::sim::SimCommand as S;
use crate::{Command, Document};

fn range(d: &mut Document, sim: ObjectId) {
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(36.0),
        fps: Some(24.0),
        substeps: Some(8),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
}

fn cloth_settings(d: &Document, sim: ObjectId) -> ClothSettings {
    match &d.scene.get(sim).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Cloth(c) => c.clone(),
            other => panic!("not cloth: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

/// A 1 m cube floating at the origin with no gravity on it, and a 0.8 m cloth 0.3 m above it
/// that falls under its own gravity and pushes: (cube, its body, sheet, its cloth).
fn scene(d: &mut Document) -> (ObjectId, ObjectId, ObjectId, ObjectId) {
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Crate".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform { id: cube, transform: Transform { scale: Vec3::splat(0.5), ..Default::default() } }).unwrap();
    let body = d.execute(Command::Sim(S::Add { mesh: cube, kind: "rigid_active".into() })).unwrap().created[0];
    let rigid = RigidSettings { gravity: [0.0; 3], ground: None, linear_damping: 0.0, angular_damping: 0.0, can_sleep: false, ..RigidSettings::default() };
    d.execute(Command::Sim(S::SetKind { id: body, kind: SimKind::Rigid(rigid) })).unwrap();
    range(d, body);
    let sheet = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Sheet".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetPrimitive { id: sheet, primitive: Primitive::Plane { width: 0.8, depth: 0.8, segments: 8 } }).unwrap();
    d.execute(Command::SetTransform { id: sheet, transform: Transform { translation: Vec3::new(0.0, 0.8, 0.0), ..Default::default() } }).unwrap();
    let cloth = d.execute(Command::Sim(S::Add { mesh: sheet, kind: "cloth".into() })).unwrap().created[0];
    let c = ClothSettings { damping: 0.0, push: true, ..ClothSettings::default() };
    d.execute(Command::Sim(S::SetKind { id: cloth, kind: SimKind::Cloth(c) })).unwrap();
    range(d, cloth);
    (cube, body, sheet, cloth)
}

/// The centre of an object's evaluated mesh in world space at `frame`.
fn centre(d: &mut Document, id: ObjectId, frame: f64) -> Vec3 {
    d.set_frame(frame);
    let m = d.scene.world_matrix(id);
    let mesh = d.eval.evaluate(&d.scene, id).mesh;
    let p = mesh.positions();
    p.iter().map(|q| m.transform_point3(*q)).sum::<Vec3>() / p.len().max(1) as f32
}

#[test]
fn baking_a_pushing_cloth_bakes_the_body_it_lands_on_and_moves_it() {
    let mut d = Document::new();
    let (cube, body, sheet, cloth) = scene(&mut d);
    let out = d.bake_sim(cloth).unwrap();
    assert_eq!(out.warnings, vec!["2 objects baked".to_string()]);
    assert!(!d.sim_stale(cloth) && !d.sim_stale(body));
    let start = centre(&mut d, cube, 1.0);
    assert!(start.abs().max_element() < 1e-5, "the cube starts at the origin: {start}");
    let end = centre(&mut d, cube, 36.0);
    assert!(end.y < -0.5, "the cloth pushed the cube down: {end}");
    let on_top = centre(&mut d, sheet, 36.0);
    assert!(on_top.y > end.y, "the cloth stays on top of the cube: {on_top} over {end}");
    // Baking the body bakes the same world again, cloth and all, to the same bits.
    let sum = |d: &Document, id: ObjectId| match &d.scene.get(id).unwrap().kind {
        ObjectKind::Sim { sim } => sim.cache.as_ref().unwrap().checksum(),
        _ => 0,
    };
    let (a, b) = (sum(&d, body), sum(&d, cloth));
    assert_eq!(d.bake_sim(body).unwrap().warnings, vec!["2 objects baked".to_string()]);
    assert_eq!((sum(&d, body), sum(&d, cloth)), (a, b));
}

#[test]
fn switching_the_push_off_makes_both_stale_and_the_cube_then_stays_put() {
    let mut d = Document::new();
    let (cube, body, _, cloth) = scene(&mut d);
    d.bake_sim(cloth).unwrap();
    let mut c = cloth_settings(&d, cloth);
    c.push = false;
    d.execute(Command::Sim(S::SetKind { id: cloth, kind: SimKind::Cloth(c) })).unwrap();
    assert!(d.sim_stale(cloth) && d.sim_stale(body), "the world was baked with the cloth pushing");
    // The cloth alone now bakes by itself; the cube's bake leaves it where it is.
    assert_eq!(d.bake_sim(cloth).unwrap().warnings, vec!["1 object baked".to_string()]);
    assert_eq!(d.bake_sim(body).unwrap().warnings, vec!["1 object baked".to_string()]);
    assert!(!d.sim_stale(cloth) && !d.sim_stale(body));
    assert!(centre(&mut d, cube, 36.0).abs().max_element() < 1e-5);
}
