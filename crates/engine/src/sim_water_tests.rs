//! Liquids on the GPU solver: how a liquid's settings, its mesh and the scene's colliders become
//! the solver's input, and a bake through commands that ends in the same cache the classic
//! solver leaves.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_scene::{ObjectKind, Transform};
use modelcraft_sim::cloth::ColliderMesh;
use modelcraft_sim::liquid::{LiquidEngine, LiquidSettings, LiquidSource};
use modelcraft_sim::{SimKind, is_live};
use openwater::opengrid::{AIR, FLUID, SOLID};

use crate::sim::SimCommand as S;
use crate::sim_water::{CELL_BUDGET, setup};
use crate::{Command, Document};

/// A closed box from `lo` to `hi` as a triangle mesh.
fn block(lo: Vec3, hi: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let p =
        (0..8).map(|n| Vec3::new(if n & 1 == 0 { lo.x } else { hi.x }, if n & 2 == 0 { lo.y } else { hi.y }, if n & 4 == 0 { lo.z } else { hi.z })).collect();
    let t = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
    (p, t)
}

#[test]
fn the_tank_sits_on_the_ground_around_the_fill_with_open_sides() {
    let (p, t) = block(Vec3::new(-0.3, 0.5, -0.3), Vec3::new(0.3, 1.1, 0.3));
    let s = LiquidSettings { spacing: 0.05, capacity: 400_000, ..LiquidSettings::default() };
    let w = setup(&s, &p, &t, &[]).unwrap();
    assert!(w.particles.len() > 1000, "{} particles fill the block", w.particles.len());
    assert!((w.tank.cell - 0.1).abs() < 1e-6, "two particles to a cell along each axis");
    assert_eq!(w.tank.origin.y, 0.0, "the floor is the ground plane");
    let top = w.tank.origin + w.tank.size();
    assert!(w.tank.origin.x < -0.8 && top.x > 0.8 && top.y > 1.3, "room to spread and to splash: {:?} to {top:?}", w.tank.origin);
    assert!(w.particles.iter().all(|q| w.tank.contains(*q)));
    let d = w.tank.dims;
    assert_eq!(w.kinds.len(), d.cells());
    assert_eq!(w.kinds[d.index(4, 0, 4)], SOLID, "the floor is closed");
    assert_eq!(w.kinds[d.index(0, 4, 4)], AIR, "the sides are open");
    assert_eq!(w.kinds[d.index(4, d.ny - 1, 4)], AIR, "and so is the top");
    assert_eq!(w.kinds[d.index(4, 4, 4)], FLUID, "inside is free");
    assert_eq!(w.settings.gravity, s.gravity);
    assert!(d.interior().iter().map(|n| u64::from(*n)).product::<u64>() <= CELL_BUDGET);

    // Without a ground plane the liquid falls out of the bottom of its box.
    let free = setup(&LiquidSettings { ground: None, ..s.clone() }, &p, &t, &[]).unwrap();
    assert!(free.tank.origin.y < 0.4);
    assert_eq!(free.kinds[free.tank.dims.index(4, 0, 4)], AIR);
    // A small domain keeps the box tight around the fill.
    let tight = setup(&LiquidSettings { domain: 0.2, ..s.clone() }, &p, &t, &[]).unwrap();
    assert!(tight.tank.origin.x > -0.61 && tight.tank.origin.x < -0.4, "{}", tight.tank.origin.x);
}

#[test]
fn colliders_become_solid_cells_and_what_the_gpu_solver_cannot_do_is_refused() {
    let (p, t) = block(Vec3::new(-0.3, 0.5, -0.3), Vec3::new(0.3, 1.1, 0.3));
    let s = LiquidSettings { spacing: 0.05, capacity: 400_000, ..LiquidSettings::default() };
    let (cp, ct) = block(Vec3::new(0.5, 0.0, -0.2), Vec3::new(0.9, 0.4, 0.2));
    let pillar = ColliderMesh { positions: Arc::new(cp), triangles: Arc::new(ct) };
    // A collider that is not a closed mesh is skipped, not an error.
    let open = ColliderMesh { positions: Arc::new(vec![Vec3::ZERO, Vec3::X, Vec3::splat(f32::NAN)]), triangles: Arc::new(vec![[0, 1, 2], [9, 9, 9]]) };
    let w = setup(&s, &p, &t, &[pillar, open]).unwrap();
    let d = w.tank.dims;
    let cell_of = |q: Vec3| {
        let c = ((q - w.tank.origin) / w.tank.cell).floor();
        d.index(c.x as u32 + 1, c.y as u32 + 1, c.z as u32 + 1)
    };
    assert_eq!(w.kinds[cell_of(Vec3::new(0.7, 0.2, 0.0))], SOLID, "the middle of the pillar is solid");
    assert_eq!(w.kinds[cell_of(Vec3::new(0.7, 0.75, 0.0))], FLUID, "above it is free");
    assert_eq!(w.kinds[cell_of(Vec3::new(0.0, 0.2, 0.0))], FLUID, "beside it is free");
    let solid = w.kinds.iter().filter(|k| **k == SOLID).count();
    let without = setup(&s, &p, &t, &[]).unwrap().kinds.iter().filter(|k| **k == SOLID).count();
    assert!((40..=120).contains(&(solid - without)), "{} cells for a pillar of 4 x 4 x 4 cells", solid - without);

    let pour = setup(&LiquidSettings { source: LiquidSource::Pour, ..s.clone() }, &p, &t, &[]);
    assert!(pour.is_err_and(|e| e.to_string().contains("classic solver")));
    let coarse = setup(&LiquidSettings { spacing: 5.0, ..s.clone() }, &p, &t, &[]);
    assert!(coarse.is_err_and(|e| e.to_string().contains("spacing smaller")));
    // A huge fill at a fine spacing still gets a box within the budget, or a clear refusal.
    let (bp, bt) = block(Vec3::splat(-4.0), Vec3::splat(4.0));
    match setup(&LiquidSettings { spacing: 0.02, capacity: 400_000, domain: f32::INFINITY, ..s }, &bp, &bt, &[]) {
        Ok(w) => assert!(w.tank.dims.interior().iter().map(|n| u64::from(*n)).product::<u64>() <= CELL_BUDGET),
        Err(e) => assert!(e.to_string().contains("spacing"), "{e}"),
    }
}

#[test]
fn a_block_of_water_bakes_on_the_gpu_into_the_same_kind_of_cache() {
    if openwater::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine; the classic solver's bake is tested in sim_liquid_tests");
        return;
    }
    let mut d = Document::new();
    let block = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Water".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: block,
        transform: Transform { translation: Vec3::new(0.0, 1.0, 0.0), scale: Vec3::splat(0.3), ..Default::default() },
    })
    .unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh: block, kind: "liquid".into() })).unwrap().created[0];
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Liquid(mut l) = s.kind.clone() else { panic!("not a liquid") };
    assert_eq!(l.engine, LiquidEngine::Classic, "a new liquid starts on the classic solver");
    l.engine = LiquidEngine::Gpu;
    l.spacing = 0.025;
    l.capacity = 400_000;
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Liquid(l) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(30.0),
        fps: Some(24.0),
        substeps: Some(6),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    d.bake_sim(sim).unwrap();
    assert!(!d.sim_stale(sim));
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let cache = s.cache.clone().expect("the bake left a cache");
    let (mut start, mut end) = (Vec::new(), Vec::new());
    assert!(cache.sample(1.0, &mut start) && cache.sample(30.0, &mut end));
    let count = start.iter().filter(|p| is_live(**p)).count();
    assert!(count > 500 && count == start.len(), "{count} of {} particles at the start", start.len());
    let mean_y =
        |points: &[Vec3]| points.iter().filter(|p| is_live(**p)).map(|p| p.y).sum::<f32>() / points.iter().filter(|p| is_live(**p)).count().max(1) as f32;
    let lowest = end.iter().filter(|p| is_live(**p)).fold(f32::MAX, |m, p| m.min(p.y));
    let widest = end.iter().filter(|p| is_live(**p)).fold(0.0f32, |m, p| m.max(p.x.abs()));
    eprintln!(
        "GPU liquid: {count} particles, mean height {} at the start and {} after 29 frames, lowest {lowest}, widest {widest}",
        mean_y(&start),
        mean_y(&end)
    );
    assert!(mean_y(&start) > 0.9 && mean_y(&end) < 0.3, "the block fell to the ground");
    assert!(lowest >= -1e-3, "nothing went through the ground plane: {lowest}");
    // The cube primitive is two units across: scaled by 0.3 it reaches 0.3 from its centre.
    assert!(widest > 0.45, "and it spread out past the block's own width: {widest}");
    // The viewport reads it like any liquid: a surface mesh around the particles.
    d.set_frame(30.0);
    let shown = d.eval.evaluate(&d.scene, sim);
    assert!(shown.mesh.face_count() > 0 || shown.instances.is_some(), "the liquid is drawn");
    // The same scene bakes the same cache.
    let first = cache.checksum();
    d.bake_sim(sim).unwrap();
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    assert_eq!(s.cache.as_ref().unwrap().checksum(), first, "a bake repeats");
}

/// Not a test of behaviour: with `MODELCRAFT_FX_SHOWCASE=<dir>` set (and a GPU), bakes a block of
/// water falling onto a ground with a pillar on the GPU solver and saves it as a project, for
/// `modelcraft-cli render <dir>/water.modelcraft --frames 40-40 …` (see docs/performance.md).
#[test]
fn fx_showcase_project_is_written_when_asked_for() {
    let Some(dir) = std::env::var_os("MODELCRAFT_FX_SHOWCASE").map(std::path::PathBuf::from) else { return };
    if openwater::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine");
        return;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let mut d = Document::new();
    let pillar = d.execute(Command::AddPrimitive { kind: "cylinder".into(), name: Some("Pillar".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: pillar,
        transform: Transform { translation: Vec3::new(0.9, 0.4, 0.0), scale: Vec3::new(0.18, 0.4, 0.18), ..Default::default() },
    })
    .unwrap();
    let block = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Water".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform {
        id: block,
        transform: Transform { translation: Vec3::new(0.0, 0.9, 0.0), scale: Vec3::splat(0.45), ..Default::default() },
    })
    .unwrap();
    let sim = d.execute(Command::Sim(S::Add { mesh: block, kind: "liquid".into() })).unwrap().created[0];
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    let SimKind::Liquid(mut l) = s.kind.clone() else { panic!() };
    l.engine = LiquidEngine::Gpu;
    // Few enough particles for the scene to mesh their surface when a frame is shown.
    l.spacing = 0.02;
    l.capacity = 400_000;
    l.domain = 1.2;
    d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Liquid(l) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(48.0),
        fps: Some(24.0),
        substeps: Some(10),
        seed: None,
        max_cache_mib: Some(2000),
    }))
    .unwrap();
    let started = std::time::Instant::now();
    d.bake_sim(sim).unwrap();
    let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
    eprintln!("water: {} particles, 48 frames baked in {:.1} s", s.cache.as_ref().unwrap().points(), started.elapsed().as_secs_f64());
    d.set_frame(40.0);
    d.save_as(&dir.join("water.modelcraft")).unwrap();
}
