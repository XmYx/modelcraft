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
