//! Smoke and fire on the GPU solver: how the scene's settings become the gas solver's, and a
//! bake through commands that ends in the same cache and grid the classic solver leaves.

use glam::Vec3;
use modelcraft_scene::{ObjectKind, Transform};
use modelcraft_sim::SimKind;
use modelcraft_sim::smoke::{GasEngine, MAX_CELLS, SmokeSettings};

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
