//! Smoke and fire through commands: baked from a mesh, shown as tinted cells above it, the grid
//! kept with the cache.

use glam::Vec3;
use modelcraft_scene::{ObjectKind, Transform};
use modelcraft_sim::SimKind;

use crate::sim::SimCommand as S;
use crate::{Command, Document};

#[test]
fn a_fire_on_a_box_rises_as_tinted_cells_and_keeps_its_grid() {
    let mut d = Document::new();
    let log = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Log".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform { id: log, transform: Transform { scale: Vec3::new(0.3, 0.1, 0.3), ..Default::default() } }).unwrap();
    let fire = d.execute(Command::Sim(S::Add { mesh: log, kind: "fire".into() })).unwrap().created[0];
    assert_eq!(d.scene.get(fire).unwrap().name, "Fire");
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    let SimKind::Smoke(mut s) = sim.kind.clone() else { panic!("a fire is a smoke with fuel") };
    assert!(s.fuel_rate > 0.0);
    s.resolution = 16;
    d.execute(Command::Sim(S::SetKind { id: fire, kind: SimKind::Smoke(s) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: fire,
        start_frame: Some(1.0),
        end_frame: Some(24.0),
        fps: Some(24.0),
        substeps: Some(1),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    d.bake_sim(fire).unwrap();
    assert!(!d.sim_stale(fire));
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    let grid = sim.grid.expect("the grid is kept with the cache");
    assert_eq!(sim.cache.as_ref().unwrap().points(), grid.cells());
    d.set_frame(24.0);
    let inst = d.eval.evaluate(&d.scene, fire).instances.expect("cells are drawn");
    assert!(!inst.clones.instances.is_empty());
    assert!(inst.clones.instances.iter().any(|c| c.color[0] > c.color[2] + 0.3), "some cells glow orange");
    let world = d.scene.world_matrix(fire);
    let top = inst.clones.instances.iter().map(|c| (world * c.matrix).transform_point3(Vec3::ZERO).y).fold(f32::MIN, f32::max);
    assert!(top > 0.2, "it rose above the log: {top}");
    // Clearing the cache drops the grid; a smoke needs a mesh.
    d.execute(Command::Sim(S::ClearCache { id: fire })).unwrap();
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    assert!(sim.grid.is_none());
    let group = d.execute(Command::AddGroup { name: None }).unwrap().created[0];
    assert!(d.execute(Command::Sim(S::Add { mesh: group, kind: "smoke".into() })).is_err());
}
