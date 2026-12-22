use std::sync::{Arc, Mutex, MutexGuard};

use glam::Vec3;
use opengrid::gpu::Gpu;
use opengrid::{AIR, SOLID, box_kinds};

use crate::shader::{compose, compose_stage, kernel_names};
use crate::{Domain, Emitter, Field, GasError, GasSettings, GasSolver, Shape, Stage, rasterize};

/// One GPU test at a time, and a clear line when there is no adapter.
fn gpu() -> Option<(Arc<Gpu>, MutexGuard<'static, ()>)> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    match Gpu::new() {
        Some(gpu) => {
            eprintln!("GPU test on {} ({}, software: {})", gpu.adapter, gpu.backend, gpu.software);
            Some((Arc::new(gpu), turn))
        }
        None => {
            eprintln!("skipped: no GPU adapter on this machine");
            None
        }
    }
}

/// A calm gas: no turbulence, no swirl, nothing fading, so a test sees one effect at a time.
fn calm() -> GasSettings {
    GasSettings {
        turbulence: 0.0,
        vorticity: 0.0,
        smoke_fade: 0.0,
        cooling: 0.0,
        radiative_cooling: 0.0,
        weight: 0.0,
        still_air: 0.0,
        ..GasSettings::default()
    }
}

fn small_domain() -> Domain {
    Domain::new(Vec3::ZERO, 0.05, [32, 48, 32]).unwrap()
}

fn puff(domain: &Domain, centre: Vec3, radius: f32) -> Vec<f32> {
    let d = domain.dims;
    let mut out = vec![0.0; d.cells()];
    for k in 1..d.nz - 1 {
        for j in 1..d.ny - 1 {
            for i in 1..d.nx - 1 {
                let p = domain.centre(i - 1, j - 1, k - 1);
                out[d.index(i, j, k)] = (1.0 - (p - centre).length() / radius).clamp(0.0, 1.0);
            }
        }
    }
    out
}

#[test]
fn every_kernel_is_put_together_with_the_shared_text_and_its_libraries() {
    let names = kernel_names();
    assert_eq!(names.len(), 11, "{names:?}");
    for name in &names {
        let text = compose(name).unwrap();
        assert!(text.contains("struct Params"), "{name} has the parameters");
        assert!(text.contains(&format!("fn {name}(")), "{name} has its entry point");
        assert!(!text.contains("//# use"), "{name} has no directive left");
        assert!(text.matches("fn velocity_at(").count() <= 1, "{name} has the velocity library at most once");
    }
    let forward = compose("gas_advect_forward").unwrap();
    assert!(forward.contains("fn sample_u(") && forward.contains("fn sample_carried(") && forward.contains("fn carried_state("));
    let correct = compose("gas_advect_correct").unwrap();
    assert!(correct.contains("fn range_carried(") && correct.contains("return vec3<f32>(blended, smallest, largest);"));
    assert!(compose("no_such_kernel").is_none());
    // A directive with something that is not a name is dropped, not pasted into the shader.
    let stage = compose_stage("//# sampler bad;name smoke\nfn mine() {}\n");
    assert!(stage.contains("fn mine()") && !stage.contains("bad;name"));
}

#[test]
fn domains_are_rounded_to_eights_and_refused_when_too_large() {
    let d = Domain::new(Vec3::ZERO, 0.1, [30, 50, 9]).unwrap();
    assert_eq!(d.interior(), [32, 56, 16]);
    assert!(matches!(Domain::new(Vec3::ZERO, 0.0, [8, 8, 8]), Err(GasError::Invalid(_))));
    assert!(matches!(Domain::new(Vec3::splat(f32::NAN), 0.1, [8, 8, 8]), Err(GasError::Invalid(_))));
    assert!(Domain::new(Vec3::ZERO, 0.1, [512, 512, 512]).is_err());
    let around = Domain::around(Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 0.2, 0.5), 4.0, 64).unwrap();
    let size = around.size();
    assert!(size.y > size.x, "the domain is taller than wide: {size}");
    assert!(around.origin.y < 0.0 && around.origin.x < -1.5);
    assert!(around.interior().iter().all(|n| n.is_multiple_of(8) && *n <= 72));
}

#[test]
fn settings_that_are_not_numbers_become_defaults_and_a_sealed_box_keeps_its_top_open() {
    let mut s = GasSettings {
        ambient: f32::NAN,
        buoyancy: f32::INFINITY,
        hottest: -5.0,
        cycles: 900,
        open: [false; 6],
        wind: [f32::NAN, 1e9, 0.0],
        ..GasSettings::default()
    };
    s.sanitize();
    let d = GasSettings::default();
    assert_eq!(s.ambient, d.ambient);
    assert_eq!(s.buoyancy, d.buoyancy);
    assert!(s.hottest > s.ambient);
    assert_eq!(s.cycles, 16);
    assert!(s.open[3]);
    assert_eq!(s.wind, [0.0, 200.0, 0.0]);
}

#[test]
fn emitters_become_rates_inside_the_border_only() {
    let domain = small_domain();
    let centre = domain.origin + domain.size() * 0.5;
    let hot = Emitter {
        shape: Shape::Sphere { centre, radius: 0.2 },
        smoke: 3.0,
        fuel: 1.0,
        temperature: 900.0,
        velocity: Vec3::Y * 2.0,
        push: 5.0,
        expansion: 0.0,
        flicker: 0.5,
    };
    let cold =
        Emitter { shape: Shape::Box { lo: centre - Vec3::splat(0.1), hi: centre + Vec3::splat(0.1) }, smoke: 1.0, temperature: 400.0, ..Emitter::default() };
    let s = rasterize(&domain, &[hot.clone(), cold]);
    let d = domain.dims;
    let mid = d.index(d.nx / 2, d.ny / 2, d.nz / 2);
    assert!((s.rates[mid][0] - 4.0).abs() < 1e-4, "the rates add: {:?}", s.rates[mid]);
    assert_eq!(s.rates[mid][2], 900.0, "the hottest temperature wins");
    assert!(s.pushes && (s.velocity[mid][1] - 2.0).abs() < 1e-5);
    assert_eq!(s.rates[0], [0.0; 4]);
    assert_eq!(s.rates[d.index(1, 1, 1)], [0.0; 4], "far from the emitters nothing is added");
    // Hostile numbers and shapes emit nothing rather than poisoning the grid.
    let bad = Emitter { shape: Shape::Sphere { centre: Vec3::splat(f32::NAN), radius: f32::INFINITY }, smoke: f32::NAN, ..hot.clone() };
    let mask = Emitter { shape: Shape::Mask { coverage: vec![1.0; 7] }, ..hot.clone() };
    let s = rasterize(&domain, &[bad, mask]);
    assert!(s.rates.iter().all(|r| r.iter().all(|v| v.is_finite())));
    assert!(s.rates.iter().all(|r| r[0] == 0.0));
    let points = Emitter { shape: Shape::Points { points: vec![centre, Vec3::splat(f32::NAN)], radius: 0.06 }, ..hot };
    let s = rasterize(&domain, &[points]);
    let lit = s.rates.iter().filter(|r| r[0] > 0.0).count();
    assert!((1..200).contains(&lit), "{lit} cells near the point emit");
}

#[test]
fn hot_smoke_rises_and_the_velocity_ends_each_step_without_divergence() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = small_domain();
    let mut solver = GasSolver::new(gpu, domain, calm(), None).unwrap();
    let base = domain.origin + Vec3::new(domain.size().x * 0.5, 0.3, domain.size().z * 0.5);
    let emitter = Emitter { shape: Shape::Sphere { centre: base, radius: 0.15 }, smoke: 5.0, temperature: 600.0, flicker: 0.0, ..Emitter::default() };
    solver.set_sources(&rasterize(&domain, &[emitter])).unwrap();
    let mut heights = Vec::new();
    for _ in 0..4 {
        solver.advance(0.25, 6).unwrap();
        let frame = solver.read_frame().unwrap();
        heights.push(frame.smoke_centre().unwrap().y);
        assert!(frame.smoke.iter().chain(&frame.temperature).all(|v| v.is_finite()));
    }
    eprintln!("smoke centre heights (cells): {heights:?}");
    assert!(heights.windows(2).all(|w| w[1] > w[0] + 0.2), "the smoke keeps rising: {heights:?}");
    let frame = solver.read_frame().unwrap();
    let centre = frame.smoke_centre().unwrap();
    assert!((centre.x - 16.0).abs() < 0.75 && (centre.z - 16.0).abs() < 0.75, "a calm plume rises straight: {centre}");
    assert!(frame.total_smoke() > 1.0);
    let speed = solver.read_field(Field::VelocityY).unwrap().iter().fold(0.0f32, |m, v| m.max(*v));
    let divergence = solver.max_divergence().unwrap();
    eprintln!("fastest rise {speed} m/s, largest divergence {divergence} 1/s");
    assert!(speed > 0.3, "the plume moves: {speed} m/s");
    assert!(divergence < 0.05 * speed / domain.cell, "divergence {divergence} 1/s against a speed of {speed} m/s over cells of {} m", domain.cell);
}

#[test]
fn smoke_is_carried_by_the_wind_at_the_winds_speed_and_stays_sharp() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = Domain::new(Vec3::ZERO, 0.05, [64, 24, 24]).unwrap();
    let start = Vec3::new(0.8, 0.6, 0.6);
    let mut results = Vec::new();
    for sharp in [false, true] {
        let settings = GasSettings { sharp_advection: sharp, buoyancy: 0.0, reflection: false, open: [true; 6], ..calm() };
        let mut solver = GasSolver::new(gpu.clone(), domain, settings, None).unwrap();
        // A uniform wind along x, on every face.
        solver.write_field(Field::VelocityX, &vec![0.7; domain.dims.cells()]).unwrap();
        solver.write_field(Field::Smoke, &puff(&domain, start, 0.3)).unwrap();
        let before = solver.read_frame().unwrap();
        solver.advance(1.0, 20).unwrap();
        let after = solver.read_frame().unwrap();
        let moved = (after.smoke_centre().unwrap().x - before.smoke_centre().unwrap().x) * domain.cell;
        let peak = after.smoke.iter().fold(0.0f32, |m, v| m.max(*v));
        let kept = after.total_smoke() / before.total_smoke();
        eprintln!("sharp {sharp}: moved {moved} m, peak {peak}, smoke kept {kept}");
        assert!((moved - 0.7).abs() < 0.08, "one second in a wind of 0.7 m/s moved the smoke {moved} m");
        assert!((kept - 1.0).abs() < 0.08, "the wind carried {kept} of the smoke");
        assert!(after.smoke.iter().all(|v| *v >= 0.0 && *v <= 1.0 + 1e-4), "carrying makes no new extremes");
        results.push(peak);
    }
    assert!(results[1] > results[0] + 0.01, "the corrected advection keeps the peak higher: {results:?}");
}

#[test]
fn air_drawn_in_from_outside_comes_in_at_rest_so_a_draught_dies_down() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = small_domain();
    let settings = GasSettings { open: [true; 6], ..calm() };
    let mut gas = GasSolver::new(gpu, domain, settings, None).unwrap();
    // The whole box streams down at 8 m/s, with nothing in it that would drive the flow.
    gas.write_field(Field::VelocityY, &vec![-8.0; domain.dims.cells()]).unwrap();
    let middle = domain.dims.index(16, 24, 16);
    gas.advance(0.1, 8).unwrap();
    let early = -gas.read_field(Field::VelocityY).unwrap()[middle];
    gas.advance(1.5, 60).unwrap();
    let late = -gas.read_field(Field::VelocityY).unwrap()[middle];
    eprintln!("draught through the middle: {early} m/s, then {late} m/s");
    assert!(late.abs() < 2.0, "it dies down instead of feeding itself: {early} then {late}");
}

#[test]
fn smoke_goes_around_an_obstacle_and_never_into_it() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = small_domain();
    let mut solver = GasSolver::new(gpu, domain, calm(), None).unwrap();
    let d = domain.dims;
    let mut kinds = box_kinds(d, GasSettings::default().open);
    // A slab above the source.
    for k in 12..22 {
        for j in 20..23 {
            for i in 12..22 {
                kinds[d.index(i, j, k)] = SOLID;
            }
        }
    }
    solver.set_kinds(&kinds).unwrap();
    let base = domain.origin + Vec3::new(domain.size().x * 0.5, 0.3, domain.size().z * 0.5);
    let emitter = Emitter { shape: Shape::Sphere { centre: base, radius: 0.15 }, smoke: 5.0, temperature: 700.0, flicker: 0.0, ..Emitter::default() };
    solver.set_sources(&rasterize(&domain, &[emitter])).unwrap();
    solver.advance(2.0, 48).unwrap();
    let smoke = solver.read_field(Field::Smoke).unwrap();
    let rise = solver.read_field(Field::VelocityY).unwrap();
    let mut above = 0.0;
    for k in 0..d.nz {
        for j in 0..d.ny {
            for i in 0..d.nx {
                let at = d.index(i, j, k);
                if kinds[at] == SOLID {
                    assert_eq!(smoke[at], 0.0, "no smoke inside a solid at {i} {j} {k}");
                    assert_eq!(rise[at], 0.0, "no flow through the bottom of a solid at {i} {j} {k}");
                } else if kinds[at] == AIR {
                    assert_eq!(smoke[at], 0.0, "no smoke in the border");
                } else if j > 26 {
                    above += smoke[at];
                }
            }
        }
    }
    assert!(above > 0.5, "smoke got around the slab: {above} above it");
}

#[test]
fn a_run_repeats_exactly_and_the_seed_changes_the_turbulence() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = small_domain();
    let base = domain.origin + Vec3::new(domain.size().x * 0.5, 0.3, domain.size().z * 0.5);
    let emitter = Emitter { shape: Shape::Sphere { centre: base, radius: 0.15 }, smoke: 5.0, temperature: 600.0, ..Emitter::default() };
    let sources = rasterize(&domain, &[emitter]);
    let mut frames = Vec::new();
    for seed in [3u64, 3, 4] {
        let mut solver = GasSolver::new(gpu.clone(), domain, GasSettings::default(), None).unwrap();
        solver.reset(seed);
        solver.set_sources(&sources).unwrap();
        solver.advance(0.5, 12).unwrap();
        frames.push(solver.read_frame().unwrap());
    }
    assert!(frames[0] == frames[1], "the same seed gives the same gas, bit for bit");
    assert!(frames[0] != frames[2], "another seed gives another gas");
}

#[test]
fn a_reaction_stage_runs_each_step_and_a_broken_one_is_an_error() {
    let Some((gpu, _turn)) = gpu() else { return };
    let domain = small_domain();
    let body = "
struct Mine { amount: vec4<f32>, spare: vec4<f32>, spare2: vec4<f32>, spare3: vec4<f32> }
@group(0) @binding(1) var<uniform> mine: Mine;
@group(0) @binding(2) var<storage, read> cell_kind: array<u32>;
@group(0) @binding(3) var<storage, read_write> heat: array<f32>;
@group(0) @binding(4) var<storage, read_write> fuel: array<f32>;
@group(0) @binding(5) var<storage, read_write> smoke: array<f32>;
@group(0) @binding(6) var<storage, read_write> flame: array<f32>;
@group(0) @binding(7) var<storage, read_write> made: array<f32>;
@compute @workgroup_size(4, 4, 4)
fn mark(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (!in_grid(gid)) { return; }
    let i = cell_index(vec3<i32>(gid));
    if (cell_kind[i] == KIND_FLUID && fuel[i] > 0.0) { flame[i] = mine.amount.x; }
}
";
    let mut params = [0.0; 16];
    params[0] = 0.75;
    let stage = Stage { label: "mark".into(), source: compose_stage(body), entry: "mark".into(), params };
    let mut solver = GasSolver::new(gpu.clone(), domain, calm(), Some(stage.clone())).unwrap();
    let centre = domain.origin + domain.size() * 0.5;
    let emitter = Emitter { shape: Shape::Sphere { centre, radius: 0.2 }, smoke: 0.0, fuel: 2.0, temperature: 0.0, flicker: 0.0, ..Emitter::default() };
    solver.set_sources(&rasterize(&domain, &[emitter])).unwrap();
    solver.advance(0.1, 2).unwrap();
    let frame = solver.read_frame().unwrap();
    let marked = frame.flame.iter().filter(|f| **f == 0.75).count();
    assert!(marked > 50, "{marked} cells with fuel were marked by the stage");
    assert!(frame.flame.iter().all(|f| *f == 0.0 || *f == 0.75));

    let broken = Stage { source: compose_stage("fn mark() { let x: u32 = 1.5; }"), ..stage };
    assert!(matches!(GasSolver::new(gpu, domain, calm(), Some(broken)), Err(GasError::Gpu(_))));
}
