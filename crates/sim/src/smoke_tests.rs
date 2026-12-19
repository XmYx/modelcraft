//! Smoke and fire: the grid's placement and cap, smoke that rises, fire that burns, the pressure
//! solve, determinism and hostile input.

use glam::Vec3;

use crate::smoke::*;
use crate::{BakeConfig, FrameCache, Silent, SimTiming, bake};

/// A small box source at the origin.
fn source() -> Vec<Vec3> {
    vec![Vec3::new(-0.25, 0.0, -0.25), Vec3::new(0.25, 0.0, -0.25), Vec3::new(0.25, 0.2, 0.25), Vec3::new(-0.25, 0.2, 0.25)]
}

fn run(settings: SmokeSettings, frames: u32) -> (FrameCache, SmokeSolver) {
    let mut s = SmokeSolver::new(SmokeDesc { settings, positions: source() }).unwrap();
    let cfg = BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: f64::from(frames), fps: 24.0, substeps: 1 }, seed: 1, ..BakeConfig::default() };
    (bake(&mut s, &cfg, &mut Silent).unwrap(), s)
}

/// The smoke-weighted mean height of frame `f`.
fn smoke_height(c: &FrameCache, g: &Grid, f: usize) -> f32 {
    let cells = c.frame(f).unwrap();
    let (mut total, mut sum) = (0.0f32, 0.0f32);
    for k in 0..g.size[2] {
        for j in 0..g.size[1] {
            for i in 0..g.size[0] {
                let s = cells[g.index(i, j, k)].x;
                total += s;
                sum += s * g.centre(i, j, k).y;
            }
        }
    }
    sum / total.max(1e-9)
}

#[test]
fn the_grid_sits_on_the_source_and_is_capped() {
    let g = Grid::around(Vec3::new(-0.25, 0.0, -0.25), Vec3::new(0.25, 0.2, 0.25), 4.0, 32).unwrap();
    assert!(g.size.iter().all(|n| *n >= 2) && g.cells() <= MAX_CELLS);
    // The source is inside it, near its bottom.
    assert!(g.origin.y < 0.0 && g.origin.y > -0.5, "{}", g.origin.y);
    // A cube at the highest resolution would be 256³ cells: refused before allocating.
    assert!(Grid::around(Vec3::ZERO, Vec3::ONE, 1.0, MAX_SIDE).is_err());
    assert!(Grid::around(Vec3::NAN, Vec3::ONE, 4.0, 32).is_err());
    let mut s = SmokeSettings { resolution: 100_000, domain_scale: f32::NAN, buoyancy: f32::INFINITY, iterations: 0, ..SmokeSettings::default() };
    s.sanitize();
    assert!(s.resolution == MAX_SIDE && s.domain_scale.is_finite() && s.buoyancy.is_finite() && s.iterations == 1);
    assert!(SmokeSolver::new(SmokeDesc { settings: SmokeSettings::default(), positions: Vec::new() }).is_err());
}

#[test]
fn hot_smoke_rises_and_the_bake_repeats() {
    let settings = SmokeSettings { resolution: 20, ..SmokeSettings::default() };
    let (c, s) = run(settings.clone(), 36);
    let g = s.grid();
    assert_eq!(c.points(), g.cells());
    let (early, late) = (smoke_height(&c, &g, 6), smoke_height(&c, &g, 35));
    assert!(late > early + 0.1, "the smoke rose from {early} to {late}");
    assert!(c.positions().iter().all(|p| p.is_finite() && p.x >= 0.0 && p.y >= 0.0));
    let (again, _) = run(settings, 36);
    assert_eq!(again.checksum(), c.checksum());
    // Without heat or buoyancy it stays lower.
    let (cold, s) = run(SmokeSettings { resolution: 20, heat_rate: 0.0, buoyancy: 0.0, weight: 0.0, ..SmokeSettings::default() }, 36);
    assert!(smoke_height(&cold, &s.grid(), 35) < late);
}

#[test]
fn fuel_burns_into_a_flame_only_with_fuel() {
    let (fire, _) = run(SmokeSettings { resolution: 16, ..SmokeSettings::fire() }, 24);
    let flames = fire.frame(23).unwrap().iter().filter(|v| v.z > 0.05).count();
    assert!(flames > 0, "something burns");
    let (smoke, _) = run(SmokeSettings { resolution: 16, ..SmokeSettings::default() }, 24);
    assert_eq!(smoke.frame(23).unwrap().iter().filter(|v| v.z > 0.0).count(), 0, "no fuel, no flame");
}

#[test]
fn the_pressure_solve_stays_finite_with_few_or_many_iterations() {
    for iterations in [1, 60] {
        let (c, s) = run(SmokeSettings { resolution: 16, iterations, ..SmokeSettings::default() }, 12);
        assert!(s.max_divergence().is_finite());
        assert!(c.positions().iter().all(|p| p.is_finite()));
    }
}

/// The smoke-weighted mean of frame `f`'s cell centres.
fn smoke_centre(c: &FrameCache, g: &Grid, f: usize) -> Vec3 {
    let cells = c.frame(f).unwrap();
    let (mut total, mut sum) = (0.0f32, Vec3::ZERO);
    for k in 0..g.size[2] {
        for j in 0..g.size[1] {
            for i in 0..g.size[0] {
                let s = cells[g.index(i, j, k)].x;
                total += s;
                sum += s * g.centre(i, j, k);
            }
        }
    }
    sum / total.max(1e-9)
}

#[test]
fn a_blowing_source_makes_a_jet_into_a_domain_ahead_of_it() {
    let still = SmokeSettings { resolution: 24, domain_scale: 6.0, ..SmokeSettings::default() };
    let (calm, s0) = run(still.clone(), 18);
    let jet = SmokeSettings { emit_velocity: [6.0, 0.0, 0.0], domain_offset: [0.35, 0.0, 0.0], open_sides: true, ..still.clone() };
    let (blown, s1) = run(jet.clone(), 18);
    let (g0, g1) = (s0.grid(), s1.grid());
    // The domain moved forward by its share; the source still emits inside it.
    let width = g0.size[0] as f32 * g0.cell;
    assert!((g1.origin.x - g0.origin.x - 0.35 * width).abs() < g0.cell, "{:?} {:?}", g0.origin, g1.origin);
    assert!(g1.origin.x < -0.25 && g1.size == g0.size);
    // However far it is pushed, the domain keeps the source inside it.
    let narrow = SmokeSettings { domain_scale: 1.5, domain_offset: [0.45, -0.45, 0.45], ..jet.clone() };
    let g2 = SmokeSolver::new(SmokeDesc { settings: narrow, positions: source() }).unwrap().grid();
    let end = g2.origin + Vec3::new(g2.size[0] as f32, g2.size[1] as f32, g2.size[2] as f32) * g2.cell;
    assert!(g2.origin.cmple(Vec3::new(-0.25, 0.0, -0.25) + 1e-5).all() && end.cmpge(Vec3::new(0.25, 0.2, 0.25) - 1e-5).all(), "{g2:?}");
    // Calm smoke stays over the source; the jet carries it well ahead.
    let (c0, c1) = (smoke_centre(&calm, &g0, 17), smoke_centre(&blown, &g1, 17));
    assert!(c0.x.abs() < 0.1, "calm smoke drifts sideways: {c0:?}");
    assert!(c1.x > 0.6, "the jet's smoke is not carried forward: {c1:?}");
    // Closed walls keep the gas in; open sides let the jet leave, so less smoke stays.
    let (closed, _) = run(SmokeSettings { open_sides: false, ..jet.clone() }, 30);
    let (open, _) = run(jet.clone(), 30);
    let total = |c: &FrameCache| c.frame(29).unwrap().iter().map(|p| p.x).sum::<f32>();
    assert!(total(&open) < total(&closed), "open {} closed {}", total(&open), total(&closed));
    // Bakes repeat bit for bit with the new settings too.
    let (again, _) = run(jet, 18);
    assert_eq!(again.frame(17).unwrap(), blown.frame(17).unwrap());
}

#[test]
fn the_new_gas_settings_load_from_old_projects_and_stay_in_range() {
    // A project from before these settings: they take their old behaviour.
    let mut json = serde_json::to_value(SmokeSettings::default()).unwrap();
    for k in ["emit_velocity", "domain_offset", "open_sides", "smoke_color", "anisotropy"] {
        json.as_object_mut().unwrap().remove(k);
    }
    let old: SmokeSettings = serde_json::from_value(json).unwrap();
    assert_eq!(old, SmokeSettings::default());
    assert_eq!((old.smoke_color, old.anisotropy, old.jet()), ([1.0; 3], DEFAULT_SMOKE_ANISOTROPY, None));
    let mut s = SmokeSettings {
        emit_velocity: [f32::INFINITY, -1e6, f32::NAN],
        domain_offset: [3.0, -3.0, f32::NAN],
        smoke_color: [-1.0, 2.0, f32::NAN],
        anisotropy: 5.0,
        ..SmokeSettings::default()
    };
    s.sanitize();
    assert_eq!(s.emit_velocity, [0.0, -MAX_EMIT_SPEED, 0.0]);
    assert_eq!(s.domain_offset, [MAX_DOMAIN_OFFSET, -MAX_DOMAIN_OFFSET, 0.0]);
    assert_eq!(s.smoke_color, [0.0, 1.0, 1.0]);
    assert_eq!(s.anisotropy, 0.95);
}
