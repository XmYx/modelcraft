//! Soft bodies through commands: a ball dropped on a box keeps its volume, plays back, pins and
//! saves like cloth.

use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;

use crate::sim::SimCommand as S;
use crate::{Command, Document};

fn volume(points: &[Vec3], mesh: &modelcraft_mesh::PolyMesh) -> f32 {
    modelcraft_sim::softbody::signed_volume(points, &mesh.triangulate().0).abs()
}

fn soft_ball(d: &mut Document) -> (ObjectId, ObjectId) {
    let ball = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Ball".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: ball,
        transform: Transform { translation: Vec3::new(0.0, 2.0, 0.0), scale: Vec3::splat(0.5), ..Default::default() },
    })
    .unwrap();
    let floor = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Floor".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: floor,
        transform: Transform { translation: Vec3::new(0.0, -0.5, 0.0), scale: Vec3::new(3.0, 0.5, 3.0), ..Default::default() },
    })
    .unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh: ball, kind: "soft".into() })).unwrap().created[0];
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
    (ball, sim)
}

#[test]
fn a_soft_ball_lands_keeps_its_volume_and_plays_back() {
    let mut d = Document::new();
    let (ball, sim) = soft_ball(&mut d);
    assert_eq!(d.scene.get(sim).unwrap().name, "Soft body");
    assert!(matches!(&d.scene.get(sim).unwrap().kind, ObjectKind::Sim { sim } if matches!(sim.kind, SimKind::Soft(_))));
    d.set_frame(1.0);
    let rest = d.eval.evaluate(&d.scene, ball).mesh;
    let v0 = volume(rest.positions(), &rest);
    d.bake_sim(sim).unwrap();
    assert!(!d.sim_stale(sim));
    d.set_frame(36.0);
    let landed = d.eval.evaluate(&d.scene, ball).mesh;
    let world = d.scene.world_matrix(ball);
    let lowest = landed.positions().iter().map(|p| world.transform_point3(*p).y).fold(f32::MAX, f32::min);
    assert!(lowest < 1.0 && lowest > -0.1, "it fell onto the floor: lowest point {lowest}");
    assert!(volume(landed.positions(), &landed) > 0.75 * v0, "it kept its volume");
    // Its pins work like a cloth's.
    d.execute(Command::Sim(S::PinVertices { id: sim, vertices: vec![0, 1], pin: true })).unwrap();
    assert!(d.sim_stale(sim));
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Soft(c) = &s.kind else { panic!("still a soft body") };
    assert_eq!(c.pinned, vec![0, 1]);
}

#[test]
fn soft_body_commands_are_json() {
    let mut d = Document::new();
    let ball = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let cmd: Command = serde_json::from_str(&format!(r#"{{"cmd":"sim","op":"add","mesh":{},"kind":"soft"}}"#, ball.0)).unwrap();
    let sim = d.execute(cmd).unwrap().created[0];
    let set: Command = serde_json::from_str(&format!(
        r#"{{"cmd":"sim","op":"set_kind","id":{},"kind":{{"type":"soft","mass":1,"stretch":0.9,"shear":0.8,"bend":0.5,"damping":0.5,"thickness":0.02,"friction":0.4,"iterations":4,"gravity":[0,-9.81,0],"wind":{{"direction":[1,0,0],"strength":0,"turbulence":0,"scale":2,"speed":0.5}},"collide":true,"self_collision":false,"pinned":[],"pin_mask":false,"pin_follow":null,"collide_with":[],"volume":0.5,"shape":2.0,"inflate":1.2}}}}"#,
        sim.0
    ))
    .unwrap();
    d.execute(set).unwrap();
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Soft(c) = &s.kind else { panic!() };
    assert_eq!((c.volume, c.shape, c.inflate), (0.5, 1.0, 1.2), "the shape strength was clamped to 1");
}
