//! Baking rigid bodies to keys: the keyed object lands where the simulation put it on every
//! frame (rotation included, under a parent too), in one undo step; what cannot be keyed says why.

use glam::{Quat, Vec3};
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;

use crate::rig::RigCommand as R;
use crate::sim::SimCommand as S;
use crate::{Command, Document};

/// A tilted cube at three metres with an active rigid body over frames 1..=60, ground at zero.
fn tilted(d: &mut Document, parent: Option<ObjectId>) -> (ObjectId, ObjectId) {
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Crate".into()), parent }).unwrap().created[0];
    let t = Transform { translation: Vec3::new(0.0, 3.0, 0.0), rotation: Quat::from_euler(glam::EulerRot::XYZ, 0.5, 0.2, 0.7), scale: Vec3::splat(0.5) };
    d.execute(Command::SetTransform { id: cube, transform: t }).unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh: cube, kind: "rigid_active".into() })).unwrap().created[0];
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!("not a simulation") };
    let SimKind::Rigid(mut r) = s.kind.clone() else { panic!("not rigid") };
    r.ground = Some(0.0);
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Rigid(r) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(60.0),
        fps: Some(24.0),
        substeps: Some(4),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    d.bake_sim(sim).unwrap();
    (cube, sim)
}

/// The world positions of an object's evaluated points at `frame`.
fn world_points(d: &mut Document, id: ObjectId, frame: f64) -> Vec<Vec3> {
    d.set_frame(frame);
    let m = d.scene.world_matrix(id);
    d.eval.evaluate(&d.scene, id).mesh.positions().iter().map(|p| m.transform_point3(*p)).collect()
}

fn farthest(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(p, q)| p.distance(*q)).fold(0.0, f32::max)
}

const FRAMES: [f64; 6] = [1.0, 8.0, 15.0, 30.0, 45.0, 60.0];

fn check_keys_match_the_simulation(parent: bool) {
    let mut d = Document::new();
    let parent = parent.then(|| {
        let g = d.execute(Command::AddGroup { name: Some("Rig".into()) }).unwrap().created[0];
        let t = Transform { translation: Vec3::new(1.0, 0.5, -2.0), rotation: Quat::from_rotation_y(0.4), scale: Vec3::splat(2.0) };
        d.execute(Command::SetTransform { id: g, transform: t }).unwrap();
        g
    });
    let (cube, sim) = tilted(&mut d, parent);
    let simulated: Vec<Vec<Vec3>> = FRAMES.iter().map(|f| world_points(&mut d, cube, *f)).collect();
    assert!(farthest(&simulated[0], &simulated[5]) > 1.0, "the body moved");
    let n = d.undo.len();
    let out = d.execute(Command::Rig(R::BakeSimulation { meshes: vec![cube], step: 1.0, keep: false })).unwrap();
    assert_eq!(d.undo.len(), n + 1, "one undo step");
    assert!(out.warnings.iter().any(|w| w.contains("1 simulations switched off; 60 frames keyed")), "{:?}", out.warnings);
    assert!(!d.scene.get(sim).unwrap().visible, "the simulation is switched off");
    for (i, f) in FRAMES.iter().enumerate() {
        let keyed = world_points(&mut d, cube, *f);
        let err = farthest(&keyed, &simulated[i]);
        assert!(err < 2e-3, "frame {f}: the keyed object is {err} from the simulated one");
    }
    d.execute(Command::Undo).unwrap();
    assert!(d.scene.get(sim).unwrap().visible);
    assert!(!d.scene.anim.is_animated(cube));
}

#[test]
fn keys_put_a_tumbling_body_where_the_simulation_did() {
    check_keys_match_the_simulation(false);
}

#[test]
fn keys_are_in_the_parent_space_of_a_parented_body() {
    check_keys_match_the_simulation(true);
}

#[test]
fn keep_leaves_the_simulation_on_and_a_coarser_step_keys_fewer_frames() {
    let mut d = Document::new();
    let (cube, sim) = tilted(&mut d, None);
    d.execute(Command::Rig(R::BakeSimulation { meshes: vec![cube, cube], step: 5.0, keep: true })).unwrap();
    assert!(d.scene.get(sim).unwrap().visible);
    let c = d.scene.anim.curve(cube, "translate.y").unwrap();
    assert_eq!(c.keys.len(), 12, "frames 1, 6, …, 56");
}

#[test]
fn what_cannot_be_keyed_says_why() {
    let mut d = Document::new();
    let plain = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Plain".into()), parent: None }).unwrap().created[0];
    let e = d.execute(Command::Rig(R::BakeSimulation { meshes: vec![plain], step: 1.0, keep: false })).unwrap_err().to_string();
    assert!(e.contains("no rigid-body simulation"), "{e}");
    let unbaked = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Waiting".into()), parent: None }).unwrap().created[0];
    d.execute(Command::Sim(S::Add { mesh: unbaked, kind: "rigid_active".into() })).unwrap();
    let e = d.execute(Command::Rig(R::BakeSimulation { meshes: vec![unbaked], step: 1.0, keep: false })).unwrap_err().to_string();
    assert!(e.contains("not been baked"), "{e}");
    let (cube, _) = tilted(&mut d, None);
    for step in [0.0, -1.0, f64::NAN] {
        assert!(d.execute(Command::Rig(R::BakeSimulation { meshes: vec![cube], step, keep: false })).is_err());
    }
    assert!(d.execute(Command::Rig(R::BakeSimulation { meshes: vec![], step: 1.0, keep: false })).is_err());
    assert!(d.execute(Command::Rig(R::BakeSimulation { meshes: vec![ObjectId(999)], step: 1.0, keep: false })).is_err());
    // A step so fine the keys would pass the bound is refused before anything is sampled.
    assert!(d.execute(Command::Rig(R::BakeSimulation { meshes: vec![cube], step: 1e-4, keep: false })).is_err());
    let c: Command = serde_json::from_str(r#"{"cmd":"rig","op":"bake_simulation","meshes":[3]}"#).unwrap();
    assert_eq!(c, Command::Rig(R::BakeSimulation { meshes: vec![ObjectId(3)], step: 1.0, keep: false }));
}
