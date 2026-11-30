//! Liquids through commands: a cube of water falls, shows as a surface or as drops, and its
//! commands are JSON.

use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::liquid::LiquidSettings;

use crate::sim::SimCommand as S;
use crate::{Command, Document};

fn water(d: &mut Document, f: impl FnOnce(&mut LiquidSettings)) -> (ObjectId, ObjectId) {
    let block = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Water".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: block,
        transform: Transform { translation: Vec3::new(0.0, 1.0, 0.0), scale: Vec3::splat(0.3), ..Default::default() },
    })
    .unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh: block, kind: "liquid".into() })).unwrap().created[0];
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Liquid(mut l) = s.kind.clone() else { panic!("not a liquid") };
    l.spacing = 0.05;
    f(&mut l);
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Liquid(l) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(24.0),
        fps: Some(24.0),
        substeps: Some(4),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    (block, sim)
}

#[test]
fn a_block_of_water_is_baked_and_shows_as_a_surface_or_as_drops() {
    let mut d = Document::new();
    let (block, sim) = water(&mut d, |_| {});
    assert_eq!(d.scene.get(sim).unwrap().name, "Liquid");
    d.bake_sim(sim).unwrap();
    assert!(!d.sim_stale(sim));
    // How many particles the block held at the start.
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let start = s.cache.as_ref().unwrap().frame(0).unwrap().iter().filter(|p| modelcraft_sim::is_live(**p)).count();
    assert!(start > 20, "the block filled with {start} particles");
    d.set_frame(24.0);
    let e = d.eval.evaluate(&d.scene, sim);
    assert!(e.mesh.face_count() > 20, "a surface around the water: {} faces, errors {:?}", e.mesh.face_count(), e.errors);
    assert!(e.instances.is_none());
    let world = d.scene.world_matrix(sim);
    let lowest = e.mesh.positions().iter().map(|p| world.transform_point3(*p).y).fold(f32::MAX, f32::min);
    let block_bottom = d.scene.world_matrix(block).transform_point3(Vec3::ZERO).y - 0.3;
    assert!(lowest < block_bottom - 0.2, "the water fell: lowest {lowest}");
    // As drops instead: instances of a small sphere, one per particle.
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Liquid(mut l) = s.kind.clone() else { panic!() };
    l.surface = false;
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Liquid(l) })).unwrap();
    let e = d.eval.evaluate(&d.scene, sim);
    let drops = e.instances.expect("drops");
    assert_eq!(drops.clones.instances.len(), start, "no particle was lost");
    assert!(d.scene.is_particles(sim));
}

#[test]
fn liquid_commands_are_json_and_need_a_mesh() {
    let mut d = Document::new();
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(d.execute(Command::Sim(S::Add { mesh: group, kind: "liquid".into() })).is_err());
    let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let cmd: Command = serde_json::from_str(&format!(r#"{{"cmd":"sim","op":"add","mesh":{},"kind":"liquid"}}"#, cube.0)).unwrap();
    let sim = d.execute(cmd).unwrap().created[0];
    assert!(matches!(&d.scene.get(sim).unwrap().kind, ObjectKind::Sim { sim } if matches!(sim.kind, SimKind::Liquid(_))));
    // A spacing so fine the fill would test too many points is an error, not an allocation.
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Liquid(mut l) = s.kind.clone() else { panic!() };
    l.spacing = 0.002;
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Liquid(l) })).unwrap();
    assert!(d.bake_sim(sim).is_err());
}
