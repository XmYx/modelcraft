//! Smoke and fire on the GPU solver: how the scene's settings become the gas solver's, and a
//! bake through commands that ends in the same cache and grid the classic solver leaves.

use glam::Vec3;
use modelcraft_scene::{ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::smoke::{COLD_K, GasEngine, HOT_RISE_K, MAX_CELLS, Plume, PlumeFire, SmokeSettings};

use crate::sim::SimCommand as S;
use crate::sim_gas::setup;
use crate::{Command, Document};

const LO: Vec3 = Vec3::new(-0.3, 0.0, -0.3);
const HI: Vec3 = Vec3::new(0.3, 0.1, 0.3);

#[test]
fn untouched_settings_give_the_gas_solvers_own_defaults() {
    let smoke = setup(&SmokeSettings::default(), LO, HI).unwrap();
    assert!(smoke.fire.is_none(), "smoke burns nothing");
    let d = opensmoke::GasSettings::default();
    assert!((smoke.gas.buoyancy - d.buoyancy).abs() < 1e-6 && (smoke.gas.weight - d.weight).abs() < 1e-6 && (smoke.gas.vorticity - d.vorticity).abs() < 1e-6);
    assert_eq!(smoke.gas.cycles, d.cycles);
    assert!((smoke.gas.smoke_fade - d.smoke_fade).abs() < 1e-6 && (smoke.gas.cooling - d.cooling).abs() < 1e-6);
    assert!(smoke.emitter.temperature > smoke.gas.ambient + 100.0 && smoke.emitter.fuel == 0.0);

    let fire = setup(&SmokeSettings::fire(), LO, HI).unwrap();
    let burn = fire.fire.expect("a fire burns");
    let f = openfire::FireSettings::default();
    assert!((burn.burn_rate - f.burn_rate).abs() < 1e-5, "{}", burn.burn_rate);
    assert!(burn.ignition > 600.0 && burn.ignition < 800.0, "ignition at {} K", burn.ignition);
    assert!((fire.gas.buoyancy - f.gas().buoyancy).abs() < 1e-6);
    assert!(fire.emitter.fuel > 0.0 && fire.emitter.temperature > burn.ignition, "the pilot is hotter than the ignition temperature");
    assert!(fire.hot_k > 1500.0 && fire.hot_k < burn.hottest);
}

#[test]
fn a_setting_scales_its_effect_and_hostile_numbers_stay_in_range() {
    let twice = setup(&SmokeSettings { buoyancy: 6.0, vorticity: 4.0, smoke_fade: 0.2, iterations: 48, ..SmokeSettings::default() }, LO, HI).unwrap();
    let d = opensmoke::GasSettings::default();
    assert!((twice.gas.buoyancy - 2.0 * d.buoyancy).abs() < 1e-5);
    assert!((twice.gas.vorticity - 2.0 * d.vorticity).abs() < 1e-5);
    assert!((twice.gas.smoke_fade - 2.0 * d.smoke_fade).abs() < 1e-5);
    assert_eq!(twice.gas.cycles, 2 * d.cycles);
    let cold = setup(&SmokeSettings { heat_rate: 0.0, ..SmokeSettings::default() }, LO, HI).unwrap();
    assert_eq!(cold.emitter.temperature, cold.gas.ambient, "no heat rate, no lift");

    let hostile = SmokeSettings {
        resolution: u32::MAX,
        domain_scale: f32::NAN,
        buoyancy: f32::INFINITY,
        burn_rate: f32::NAN,
        fuel_rate: 1.0,
        iterations: 0,
        ..SmokeSettings::default()
    };
    match setup(&hostile, LO, HI) {
        Ok(s) => {
            let mut gas = s.gas.clone();
            gas.sanitize();
            assert_eq!(gas, s.gas, "what comes out is already in range");
            assert!(s.domain.interior().iter().map(|n| *n as usize).product::<usize>() <= MAX_CELLS);
        }
        Err(e) => assert!(e.to_string().contains("lower the resolution"), "{e}"),
    }
    assert!(setup(&SmokeSettings::default(), Vec3::splat(f32::NAN), HI).is_err());
    // The largest classic resolution on a wide source is more cells than a cache holds.
    let wide = setup(&SmokeSettings { resolution: 256, domain_scale: 4.0, ..SmokeSettings::default() }, LO, HI);
    assert!(wide.is_err_and(|e| e.to_string().contains("lower the resolution")));
}

#[test]
fn a_blowing_source_drives_a_jet_into_a_domain_set_ahead_of_it() {
    let still = setup(&SmokeSettings::fire(), LO, HI).unwrap();
    assert!(still.emitter.velocity.x == 0.0 && still.emitter.velocity.y > 0.0, "an ordinary fire drifts up");
    let jet = SmokeSettings { emit_velocity: [12.0, 1.0, 0.0], domain_offset: [0.3, 0.0, 0.0], ..SmokeSettings::fire() };
    let blown = setup(&jet, LO, HI).unwrap();
    assert_eq!(blown.emitter.velocity, Vec3::new(12.0, 1.0, 0.0));
    assert!(blown.emitter.push > still.emitter.push * 5.0, "the gas takes the jet's speed quickly");
    // The domain moved forward by 0.3 of its width; the source is still inside it.
    let moved = blown.domain.origin.x - still.domain.origin.x;
    assert!((moved - 0.3 * still.domain.size().x).abs() < 1e-4, "{moved}");
    assert!(blown.domain.origin.x < LO.x && blown.domain.origin.x + blown.domain.size().x > HI.x + 0.5 * still.domain.size().x);
    // A source that is a large share of its domain stops the domain short of leaving it behind.
    let far = setup(&SmokeSettings { domain_offset: [0.45, 0.0, -0.45], ..jet.clone() }, LO, HI).unwrap();
    let (o, e) = (far.domain.origin, far.domain.origin + far.domain.size());
    assert!(o.x <= LO.x + 1e-5 && e.z >= HI.z - 1e-5 && o.x > still.domain.origin.x, "{o:?} {e:?}");
    // Wild numbers are kept to what the solver can take.
    let wild = setup(&SmokeSettings { emit_velocity: [f32::NAN, 1e9, 0.0], domain_offset: [9.0, f32::NAN, -9.0], ..SmokeSettings::fire() }, LO, HI).unwrap();
    assert_eq!(wild.emitter.velocity, Vec3::new(0.0, modelcraft_sim::smoke::MAX_EMIT_SPEED, 0.0));
    let shift = wild.domain.origin - still.domain.origin;
    assert!(shift.x > 0.0 && shift.y == 0.0 && shift.z < 0.0 && shift.x < 0.5 * still.domain.size().x, "{shift:?}");
}

#[test]
fn a_fire_bakes_on_the_gpu_into_the_same_cache_and_grid() {
    if opensmoke::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine; the classic solver's bake is tested in sim_smoke_tests");
        return;
    }
    let mut d = Document::new();
    let log = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Log".into()), parent: None }).unwrap().created[0];
    d.execute(Command::SetTransform { id: log, transform: Transform { scale: Vec3::new(0.3, 0.1, 0.3), ..Default::default() } }).unwrap();
    let fire = d.execute(Command::Sim(S::Add { mesh: log, kind: "fire".into() })).unwrap().created[0];
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    let SimKind::Smoke(mut s) = sim.kind.clone() else { panic!("a fire is a smoke with fuel") };
    assert_eq!(s.engine, GasEngine::Classic, "a new fire starts on the classic solver");
    s.engine = GasEngine::Gpu;
    s.resolution = 40;
    d.execute(Command::Sim(S::SetKind { id: fire, kind: SimKind::Smoke(s) })).unwrap();
    d.execute(Command::Sim(S::Set {
        id: fire,
        start_frame: Some(1.0),
        end_frame: Some(20.0),
        fps: Some(24.0),
        substeps: Some(3),
        seed: None,
        max_cache_mib: None,
    }))
    .unwrap();
    d.bake_sim(fire).unwrap();
    assert!(!d.sim_stale(fire));
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    let grid = sim.grid.expect("the grid is kept with the cache");
    let cache = sim.cache.clone().expect("the bake left a cache");
    assert_eq!(cache.points(), grid.cells());
    assert!(grid.size.iter().all(|n| n.is_multiple_of(8)), "the GPU grid's sides are multiples of eight: {:?}", grid.size);

    // At the start nothing has happened; at the end there is smoke, heat and flame above the log.
    let mut cells = Vec::new();
    assert!(cache.sample(1.0, &mut cells));
    assert!(cells.iter().all(|c| c.x == 0.0 && c.z == 0.0), "the first frame is the rest state");
    assert!(cache.sample(20.0, &mut cells));
    assert!(cells.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(&c.y) && (0.0..=1.0).contains(&c.z)));
    let burning = cells.iter().filter(|c| c.z > 0.05).count();
    let hot = cells.iter().fold(0.0f32, |m, c| m.max(c.y));
    let smoke: f32 = cells.iter().map(|c| c.x).sum();
    eprintln!("GPU fire at frame 20: {burning} cells burn, hottest heat {hot}, smoke {smoke}");
    assert!(burning > 10 && hot > 0.5 && smoke > 0.1);
    let top = cells.iter().enumerate().filter(|(_, c)| c.z > 0.05).map(|(c, _)| (c / grid.size[0]) % grid.size[1]).max().unwrap();
    // The cube primitive is two units across: scaled by 0.1 in height its top is at 0.1.
    let log_top = ((0.1 - grid.origin.y) / grid.cell).ceil() as usize;
    assert!(top > log_top + 2, "the flame stands above the log: row {top}, the log's top is row {log_top}");

    // The viewport and the renderer read it like any smoke.
    d.set_frame(20.0);
    let inst = d.eval.evaluate(&d.scene, fire).instances.expect("cells are drawn");
    assert!(!inst.clones.instances.is_empty());
    // The same seed bakes the same cache.
    let first = cache.checksum();
    d.bake_sim(fire).unwrap();
    let ObjectKind::Sim { sim } = &d.scene.get(fire).unwrap().kind else { panic!() };
    assert_eq!(sim.cache.as_ref().unwrap().checksum(), first, "a bake repeats");
}

/// Not a test of behaviour: with `MODELCRAFT_FX_SHOWCASE=<dir>` set (and a GPU), bakes a fire and
/// a smoke on the GPU solver at a resolution worth looking at and saves them as projects, for
/// `modelcraft-cli render <dir>/fire.modelcraft --frames 60-60 …` (see docs/performance.md).
#[test]
fn fx_showcase_projects_are_written_when_asked_for() {
    let Some(dir) = std::env::var_os("MODELCRAFT_FX_SHOWCASE").map(std::path::PathBuf::from) else { return };
    if opensmoke::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine");
        return;
    }
    std::fs::create_dir_all(&dir).unwrap();
    for (name, kind, resolution, frames) in [("fire", "fire", 144u32, 72.0), ("smoke", "smoke", 144, 110.0)] {
        let mut d = Document::new();
        let ground = d.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Ground".into()), parent: None }).unwrap().created[0];
        d.execute(Command::SetTransform { id: ground, transform: Transform { scale: Vec3::splat(0.9), ..Default::default() } }).unwrap();
        let log = d.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Log".into()), parent: None }).unwrap().created[0];
        d.execute(Command::SetTransform {
            id: log,
            transform: Transform { translation: Vec3::new(0.0, 0.07, 0.0), scale: Vec3::new(0.22, 0.07, 0.22), ..Default::default() },
        })
        .unwrap();
        let sim = d.execute(Command::Sim(S::Add { mesh: log, kind: kind.into() })).unwrap().created[0];
        let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
        let SimKind::Smoke(mut settings) = s.kind.clone() else { panic!() };
        settings.engine = GasEngine::Gpu;
        settings.resolution = resolution;
        // A flame a hand thick has to outshine a daylight sky.
        settings.glow = 60.0;
        settings.render_density = if kind == "fire" { 6.0 } else { 14.0 };
        d.execute(Command::Sim(S::SetKind { id: sim, kind: SimKind::Smoke(settings) })).unwrap();
        d.execute(Command::Sim(S::Set {
            id: sim,
            start_frame: Some(1.0),
            end_frame: Some(frames),
            fps: Some(24.0),
            substeps: Some(3),
            seed: Some(7),
            max_cache_mib: Some(2000),
        }))
        .unwrap();
        let started = std::time::Instant::now();
        d.bake_sim(sim).unwrap();
        let ObjectKind::Sim { sim: s } = &d.scene.get(sim).unwrap().kind else { panic!() };
        let grid = s.grid.unwrap();
        eprintln!("{name}: {:?} cells of {:.1} mm, {frames} frames baked in {:.1} s", grid.size, grid.cell * 1000.0, started.elapsed().as_secs_f64());
        d.set_frame(frames);
        d.save_as(&dir.join(format!("{name}.modelcraft"))).unwrap();
    }
}

fn plume() -> Plume {
    Plume { low: [-4.0, 0.0, -4.0], high: [4.0, 12.0, 4.0], turbulence_size: 2.0, emit_seconds: 0.25, expansion: 0.5, ..Plume::default() }
}

#[test]
fn a_plume_is_set_up_in_the_units_it_is_given_in() {
    let s = SmokeSettings { engine: GasEngine::Gpu, resolution: 48, plume: Some(Box::new(plume())), ..SmokeSettings::default() };
    let p = setup(&s, LO, HI).unwrap();
    assert_eq!(p.domain.origin, Vec3::new(-4.0, 0.0, -4.0));
    assert_eq!(p.domain.cell, 0.25, "12 m over 48 cells");
    assert_eq!(p.domain.interior(), [32, 48, 32]);
    assert_eq!((p.gas.turbulence_size, p.emitter.expansion, p.emitter.temperature), (2.0, 0.5, 700.0));
    // More cells along a side than the classic solver takes, but not without end.
    let fine = SmokeSettings { resolution: 400, ..s.clone() };
    assert!(setup(&fine, LO, HI).unwrap().domain.interior().iter().any(|n| *n > 256));
    let cube = SmokeSettings { resolution: 512, plume: Some(Box::new(Plume { low: [0.0; 3], high: [10.0; 3], ..plume() })), ..s.clone() };
    assert!(setup(&cube, LO, HI).is_err_and(|e| e.to_string().contains("lower the resolution")));
    // Numbers that are not numbers, and a box inside out, are put right.
    let hostile = Plume { low: [f32::NAN; 3], high: [-50.0, f32::INFINITY, 0.0], wind: [f32::NAN; 3], turbulence_size: 0.0, ..plume() };
    let h = setup(&SmokeSettings { resolution: 16, plume: Some(Box::new(hostile)), ..s }, LO, HI).unwrap();
    assert!(h.domain.size().min_element() > 0.0 && h.gas.turbulence_size > 0.0);
}

#[test]
fn a_plume_keeps_its_last_frame_and_stops_giving_off_smoke() {
    let bake = |emit_seconds: f32, keep_from: Option<f64>| {
        let mut d = Document::new();
        let pit = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Pit".into()), parent: None }).unwrap().created[0];
        d.execute(Command::SetTransform { id: pit, transform: Transform { translation: Vec3::Y, ..Default::default() } }).unwrap();
        let id = d.execute(Command::Sim(S::Add { mesh: pit, kind: "smoke".into() })).unwrap().created[0];
        let s = SmokeSettings {
            engine: GasEngine::Gpu,
            resolution: 48,
            keep_from,
            plume: Some(Box::new(Plume { emit_seconds, ..plume() })),
            ..SmokeSettings::default()
        };
        d.execute(Command::Sim(S::SetKind { id, kind: SimKind::Smoke(s) })).unwrap();
        d.execute(Command::Sim(S::Set {
            id,
            start_frame: Some(1.0),
            end_frame: Some(25.0),
            fps: Some(24.0),
            substeps: Some(1),
            seed: None,
            max_cache_mib: None,
        }))
        .unwrap();
        d.bake_sim(id).unwrap();
        let ObjectKind::Sim { sim } = &d.scene.get(id).unwrap().kind else { panic!() };
        sim.cache.clone().unwrap()
    };
    if opensmoke::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine");
        return;
    }
    let all = bake(0.25, None);
    let last = bake(0.25, Some(25.0));
    assert_eq!((all.frames(), last.frames(), last.start), (25, 1, 25.0));
    assert_eq!(all.frame(24), last.frame(0), "the frames not kept were simulated all the same");
    let total = |f: &[Vec3]| f.iter().map(|c| c.x).sum::<f32>();
    let (burst, steady) = (total(last.frame(0).unwrap()), total(bake(0.0, Some(25.0)).frame(0).unwrap()));
    assert!(burst > 0.0 && steady > burst * 2.0, "a source that ran a quarter of the time gave off less: {burst} of {steady}");
}

#[test]
fn a_plume_needs_the_gpu_solver() {
    let mut d = Document::new();
    let pit = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let id = d.execute(Command::Sim(S::Add { mesh: pit, kind: "smoke".into() })).unwrap().created[0];
    let s = SmokeSettings { plume: Some(Box::new(plume())), ..SmokeSettings::default() };
    d.execute(Command::Sim(S::SetKind { id, kind: SimKind::Smoke(s) })).unwrap();
    assert!(d.bake_sim(id).is_err_and(|e| e.to_string().contains("GPU solver")));
}

#[test]
fn a_plumes_fire_is_set_up_in_kelvin() {
    let fire = PlumeFire { fuel: 30.0, ignition: 650.0, hottest: 1900.0, soot_glow: 0.7, burn_glow: 0.1, ..PlumeFire::default() };
    let s = SmokeSettings {
        engine: GasEngine::Gpu,
        resolution: 48,
        plume: Some(Box::new(Plume { fire: Some(fire), thrown_from: Some([1.0, 2.0, 3.0]), ..plume() })),
        ..SmokeSettings::default()
    };
    let p = setup(&s, LO, HI).unwrap();
    let f = p.fire.unwrap();
    assert_eq!((f.ignition, f.hottest, f.ember, f.burn_glow), (650.0, 1900.0, 0.7, 0.1));
    assert_eq!((p.emitter.fuel, p.gas.hottest, p.thrown_from), (30.0, 1900.0, Some(Vec3::new(1.0, 2.0, 3.0))));
    assert_eq!(p.hot_k, COLD_K + HOT_RISE_K, "heat is cached so that the renderer reads back the real kelvin");
    let hostile = PlumeFire { ignition: f32::NAN, hottest: f32::INFINITY, fuel: -1.0, soot: f32::NAN, ..PlumeFire::default() };
    let h = setup(&SmokeSettings { plume: Some(Box::new(Plume { fire: Some(hostile), ..plume() })), ..s }, LO, HI).unwrap();
    assert!(h.emitter.fuel == 0.0 && h.gas.hottest.is_finite() && h.fire.is_some_and(|f| f.soot.is_finite() && f.ignition.is_finite()));
}

#[test]
fn a_burning_jet_fans_out_and_keeps_its_motion() {
    if opensmoke::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine");
        return;
    }
    let bake = |thrown_from: Option<[f32; 3]>| {
        let mut d = Document::new();
        // Two drops of burning fuel, one over the other: each throws its own jet. (One solid source
        // would not fan: the gas is incompressible, so it cannot spread inside the source.)
        let (mut positions, mut faces) = (Vec::new(), Vec::new());
        for y in [0.8, 1.2] {
            let n = positions.len() as u32;
            positions.extend([Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].map(|v| (Vec3::new(0.5, y, 1.0) + v * 0.12).to_array()));
            faces.extend([[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]].map(|f| f.map(|i| i + n).to_vec()));
        }
        let nozzle = d.execute(Command::AddMesh { name: Some("Drops".into()), parent: None, positions, faces }).unwrap().created[0];
        let id = d.execute(Command::Sim(S::Add { mesh: nozzle, kind: "fire".into() })).unwrap().created[0];
        let jet = Plume {
            low: [0.0; 3],
            high: [4.0, 2.0, 2.0],
            smoke: 0.0,
            temperature: 1300.0,
            velocity: [12.0, 0.0, 0.0],
            push: 60.0,
            flicker: 0.0,
            turbulence: 0.0,
            thrown_from,
            fire: Some(PlumeFire::default()),
            keep_motion: true,
            ..Plume::default()
        };
        let s = SmokeSettings { engine: GasEngine::Gpu, resolution: 64, keep_from: Some(6.0), plume: Some(Box::new(jet)), ..SmokeSettings::fire() };
        d.execute(Command::Sim(S::SetKind { id, kind: SimKind::Smoke(s) })).unwrap();
        d.execute(Command::Sim(S::Set {
            id,
            start_frame: Some(1.0),
            end_frame: Some(6.0),
            fps: Some(24.0),
            substeps: Some(8),
            seed: None,
            max_cache_mib: None,
        }))
        .unwrap();
        d.bake_sim(id).unwrap();
        let ObjectKind::Sim { sim } = &d.scene.get(id).unwrap().kind else { panic!() };
        (sim.grid.unwrap(), sim.cache.clone().unwrap(), sim.attributes.clone().unwrap())
    };
    // How far from the jet's line its flame lies, on average, and the fastest gas.
    let shape = |thrown_from: Option<[f32; 3]>| {
        let (grid, cache, motion) = bake(thrown_from);
        let (cells, speed) = (cache.frame(0).unwrap(), motion.frame(0).unwrap());
        assert_eq!((cells.len(), speed.len()), (grid.cells(), grid.cells()));
        let (mut wide, mut total) = (0.0f32, 0.0f32);
        for k in 0..grid.size[2] {
            for j in 0..grid.size[1] {
                for i in 0..grid.size[0] {
                    let flame = cells[grid.index(i, j, k)].z;
                    let p = grid.centre(i, j, k);
                    wide += flame * Vec3::new(0.0, p.y - 1.0, p.z - 1.0).length();
                    total += flame;
                }
            }
        }
        (total, wide / total.max(1e-6), speed.iter().map(|v| v.x).fold(0.0f32, f32::max))
    };
    let (straight, fanned) = (shape(None), shape(Some([0.1, 1.0, 1.0])));
    eprintln!("flame, mean width and fastest gas: straight {straight:?}, fanned {fanned:?}");
    assert!(straight.0 > 10.0 && straight.2 > 5.0, "it burns and it is fast");
    assert!(fanned.1 > straight.1 * 1.1, "jets thrown from a point spread apart");
}

/// A box of cells and what a small ball of fuel at its middle gives them.
fn small_source(radius: f32) -> (opensmoke::Domain, Vec<f32>, f32) {
    let domain = opensmoke::Domain::new(Vec3::ZERO, 0.1, [16, 16, 16]).unwrap();
    let c = Vec3::splat(0.8);
    let corners = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z].iter().map(|d| c + *d * radius).collect();
    let faces = [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]].map(|f| f.to_vec());
    let mesh = modelcraft_mesh::PolyMesh::from_faces(corners, &faces).unwrap();
    let mask = crate::sim_gas::mesh_mask(&domain, &mesh).unwrap();
    let filled = mask.iter().sum::<f32>();
    (domain, mask, filled)
}

#[test]
fn a_source_smaller_than_a_cell_still_feeds_the_gas() {
    // An eight-sided ball narrower than a cell on each side of the middle, then one twice as wide.
    let (domain, mask, filled) = small_source(0.09);
    assert_eq!(mask.len(), domain.interior().iter().product::<u32>() as usize);
    assert!(mask.iter().all(|c| (0.0..=1.0).contains(c)));
    assert!(filled > 0.1, "the cells it touches are partly filled, not empty: {filled}");
    assert!(small_source(0.18).2 > filled * 2.0, "a larger one fills more");
}

#[test]
fn gas_thrown_from_a_point_leads_away_from_it_as_fast_as_before() {
    let (domain, ..) = small_source(0.18);
    let mut sources = opensmoke::Sources {
        rates: vec![[0.0; 4]; domain.dims.cells()],
        velocity: vec![[12.0, 0.0, 0.0, 60.0]; domain.dims.cells()],
        made: vec![0.0; domain.dims.cells()],
        pushes: true,
    };
    let still = domain.dims.index(3, 3, 3);
    sources.velocity[still] = [12.0, 0.0, 0.0, 0.0];
    let from = Vec3::new(-0.4, 0.8, 0.8);
    crate::sim_gas::throw_from(&domain, &mut sources, from);
    for (i, j, k) in [(0, 0, 0), (15, 15, 8), (8, 2, 13)] {
        let v = sources.velocity[domain.dims.index(i + 1, j + 1, k + 1)];
        let away = (domain.centre(i, j, k) - from).normalize();
        assert!((Vec3::new(v[0], v[1], v[2]) - away * 12.0).length() < 1e-3, "{v:?} leads along {away}");
        assert_eq!(v[3], 60.0, "and is taken as fast as before");
    }
    assert_eq!(sources.velocity[still], [12.0, 0.0, 0.0, 0.0], "cells no source pushes are left alone");
}

#[test]
fn a_run_baked_in_stretches_goes_on_from_the_last_one_and_ends_the_same() {
    if opensmoke::opengrid::gpu::Gpu::new().is_none() {
        eprintln!("skipped: no GPU adapter on this machine");
        return;
    }
    let mut d = Document::new();
    let pit = d.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let mut mesh = (*modelcraft_scene::Evaluator::new().evaluate(&d.scene, pit).mesh).clone();
    let positions: Vec<Vec3> = mesh.positions().iter().map(|p| *p + Vec3::Y).collect();
    mesh.set_positions(&positions).unwrap();
    let dir = std::env::temp_dir().join(format!("modelcraft-gas-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A smoke whose source stops part of the way, and a fire with its reaction's own fields.
    let smoke =
        SmokeSettings { engine: GasEngine::Gpu, resolution: 40, plume: Some(Box::new(Plume { emit_seconds: 0.2, ..plume() })), ..SmokeSettings::default() };
    let fire = SmokeSettings { plume: Some(Box::new(Plume { fire: Some(PlumeFire::default()), keep_motion: true, ..plume() })), ..smoke.clone() };
    for (name, s) in [("smoke", smoke), ("fire", fire)] {
        // Frames `from..=to` of a run, how many steps it took, and what was put by where.
        let run = |from: f64, to: f64, seed: u64, resume: bool| {
            struct Count(u64);
            impl modelcraft_sim::Observer for Count {
                fn progress(&mut self, p: modelcraft_sim::Progress) {
                    self.0 = p.steps;
                }
            }
            let s = SmokeSettings { keep_from: Some(from), ..s.clone() };
            let timing = modelcraft_sim::SimTiming { start_frame: 1.0, end_frame: to, fps: 24.0, substeps: 2 };
            let mut gas = crate::sim_gas::GasBake::new(&s, &positions, &mesh).unwrap();
            if resume {
                gas.resume_in(&dir, &s, &timing, seed);
            }
            let cfg = modelcraft_sim::BakeConfig { timing, seed, max_cache_bytes: 1 << 30 };
            let mut count = Count(0);
            let (points, motion) = modelcraft_sim::bake_with_attributes(&mut gas, &cfg, &mut count).unwrap();
            (points, motion, count.0)
        };
        let (whole, whole_motion, _) = run(5.0, 12.0, 3, false);
        let (a, _, steps_a) = run(5.0, 8.0, 3, true);
        let (b, b_motion, steps_b) = run(9.0, 12.0, 3, true);
        assert_eq!((steps_a, steps_b), (14, 8), "{name}: the second stretch simulates only its own frames");
        for i in 0..4 {
            assert!(a.frame(i) == whole.frame(i), "{name}: frame {i} of the first stretch");
            assert!(b.frame(i) == whole.frame(4 + i), "{name}: frame {i} of the second stretch");
            if let (Some(x), Some(y)) = (&b_motion, &whole_motion) {
                assert!(x.frame(i) == y.frame(4 + i), "{name}: the motion of frame {i}");
            }
        }
        // What was put by stands past these frames, or belongs to another run: start over.
        assert_eq!(run(5.0, 8.0, 3, true).2, 14, "{name}");
        assert_eq!(run(9.0, 12.0, 4, true).2, 22, "{name}");
        // A damaged file is passed over.
        for f in std::fs::read_dir(&dir).unwrap() {
            std::fs::write(f.unwrap().path(), b"MCGAS001 and no more").unwrap();
        }
        assert_eq!(run(9.0, 12.0, 3, true).2, 22, "{name}");
        for f in std::fs::read_dir(&dir).unwrap() {
            std::fs::remove_file(f.unwrap().path()).unwrap();
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
