//! Liquids: filling a mesh, settling without compressing, pouring, containers, the domain,
//! determinism and hostile input.

use std::sync::Arc;

use glam::Vec3;

use crate::cloth::{ColliderMesh, ColliderProvider};
use crate::liquid::*;
use crate::{BakeConfig, FrameCache, Silent, SimTiming, bake, is_live};

/// The 12 triangles of an axis-aligned box, wound outward.
fn cube(lo: Vec3, hi: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let p = |x: bool, y: bool, z: bool| Vec3::new(if x { hi.x } else { lo.x }, if y { hi.y } else { lo.y }, if z { hi.z } else { lo.z });
    let pts = vec![
        p(false, false, false),
        p(true, false, false),
        p(true, true, false),
        p(false, true, false),
        p(false, false, true),
        p(true, false, true),
        p(true, true, true),
        p(false, true, true),
    ];
    let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [3, 7, 6, 2], [0, 4, 7, 3], [1, 2, 6, 5]];
    (pts, quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect())
}

fn solver(source: (Vec<Vec3>, Vec<[u32; 3]>), settings: LiquidSettings, colliders: Option<ColliderProvider>) -> LiquidSolver {
    LiquidSolver::new(LiquidDesc { settings, positions: source.0, triangles: source.1, start_frame: 1.0 }, colliders).unwrap()
}

fn cfg(frames: u32, substeps: u32) -> BakeConfig {
    BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: f64::from(frames), fps: 24.0, substeps }, seed: 2, ..BakeConfig::default() }
}

fn live(c: &FrameCache, f: usize) -> Vec<Vec3> {
    c.frame(f).unwrap().iter().copied().filter(|p| is_live(*p)).collect()
}

#[test]
fn a_fill_puts_a_lattice_inside_the_mesh_only() {
    let (pts, tris) = cube(Vec3::ZERO, Vec3::splat(1.0));
    let fill = fill_points(&pts, &tris, 0.1, usize::MAX).unwrap();
    assert_eq!(fill.len(), 1000, "ten by ten by ten");
    assert!(fill.iter().all(|p| p.cmpgt(Vec3::ZERO).all() && p.cmplt(Vec3::ONE).all()));
    // The cap holds, and a fill that would test too many points is refused before allocating.
    assert_eq!(fill_points(&pts, &tris, 0.1, 10).unwrap().len(), 10);
    assert!(fill_points(&pts, &tris, 1e-4, usize::MAX).is_err());
    assert!(fill_points(&pts, &tris, f32::NAN, usize::MAX).unwrap().is_empty());
    assert!(fill_points(&[Vec3::NAN; 3], &[[0, 1, 2]], 0.1, 10).is_err());
}

#[test]
fn a_block_of_liquid_falls_settles_on_the_ground_and_does_not_compress() {
    let settings = LiquidSettings { spacing: 0.1, capacity: 2000, ground: Some(0.0), domain: 50.0, ..LiquidSettings::default() };
    let mut s = solver(cube(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.6, 1.6, 0.6)), settings.clone(), None);
    assert_eq!(s.fill_count(), 216);
    let c = bake(&mut s, &cfg(72, 4), &mut Silent).unwrap();
    let end = live(&c, 71);
    assert_eq!(end.len(), 216, "no particle is lost");
    assert!(end.iter().all(|p| p.y >= -1e-4), "nothing goes through the ground");
    let top = end.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    assert!(top < 1.0, "it fell: top at {top}");
    // It spread out rather than piling into a dense clump: densities stay near the rest density.
    let worst = (0..s.live()).map(|i| s.density_ratio(i)).fold(0.0f32, f32::max);
    assert!(worst < 1.5, "a particle sits at {worst} times the rest density");
    // The same seed repeats the bake bit for bit.
    let mut again = solver(cube(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.6, 1.6, 0.6)), settings, None);
    assert_eq!(bake(&mut again, &cfg(72, 4), &mut Silent).unwrap().checksum(), c.checksum());
}

#[test]
fn a_container_holds_the_liquid() {
    // An open-topped box of five sides around the origin, as a collider.
    let (pts, tris) = cube(Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 1.0, 0.5));
    let open: Vec<[u32; 3]> = tris.into_iter().filter(|t| !t.iter().all(|i| pts[*i as usize].y > 0.5)).collect();
    let glass = ColliderMesh { positions: Arc::new(pts), triangles: Arc::new(open) };
    let provider: ColliderProvider = Box::new(move |_| vec![glass.clone()]);
    let settings = LiquidSettings { spacing: 0.08, ground: None, domain: 20.0, ..LiquidSettings::default() };
    let mut s = solver(cube(Vec3::new(-0.3, 0.3, -0.3), Vec3::new(0.3, 0.9, 0.3)), settings, Some(provider));
    let c = bake(&mut s, &cfg(48, 4), &mut Silent).unwrap();
    let end = live(&c, 47);
    assert!(!end.is_empty());
    let outside = end.iter().filter(|p| p.x.abs() > 0.55 || p.z.abs() > 0.55 || p.y < -0.05).count();
    assert_eq!(outside, 0, "{outside} of {} particles left the glass", end.len());
}

#[test]
fn pouring_adds_particles_at_its_rate_up_to_the_capacity() {
    let settings = LiquidSettings { source: LiquidSource::Pour, rate: 240.0, speed: 0.5, capacity: 100, spacing: 0.05, ..LiquidSettings::default() };
    let mut s = solver(cube(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.2, 2.2, 0.2)), settings, None);
    let c = bake(&mut s, &cfg(25, 4), &mut Silent).unwrap();
    assert!(live(&c, 0).is_empty(), "nothing before the first step");
    // A quarter of a second at 240 a second.
    let quarter = live(&c, 6).len();
    assert!((55..=65).contains(&quarter), "{quarter} poured in a quarter second");
    assert_eq!(live(&c, 24).len(), 100, "the capacity holds");
    assert_eq!(c.points(), 100);
}

#[test]
fn particles_that_leave_the_domain_are_gone_and_hostile_settings_are_repaired() {
    let settings = LiquidSettings { spacing: 0.1, ground: None, domain: 1.0, ..LiquidSettings::default() };
    let mut s = solver(cube(Vec3::ZERO, Vec3::splat(0.3)), settings, None);
    let c = bake(&mut s, &cfg(48, 2), &mut Silent).unwrap();
    assert!(live(&c, 47).is_empty(), "they fell out of the domain");
    let mut bad =
        LiquidSettings { spacing: f32::NAN, capacity: u32::MAX, iterations: 0, viscosity: 9.0, ground: Some(f32::INFINITY), ..LiquidSettings::default() };
    bad.sanitize();
    assert!(bad.spacing > 0.0 && bad.capacity as usize == MAX_LIQUID_PARTICLES && bad.iterations == 1 && bad.viscosity == 1.0);
    assert!(bad.ground.is_some_and(f32::is_finite));
    assert!(LiquidSolver::new(LiquidDesc { settings: LiquidSettings::default(), positions: vec![], triangles: vec![], start_frame: 1.0 }, None).is_err());
    let broken = LiquidDesc { settings: LiquidSettings::default(), positions: vec![Vec3::ZERO; 3], triangles: vec![[0, 1, 7]], start_frame: 1.0 };
    assert!(LiquidSolver::new(broken, None).is_err());
}
