use std::sync::{Arc, Mutex, MutexGuard};

use glam::Vec3;
use opengrid::gpu::Gpu;
use opengrid::{SOLID, box_kinds};

use super::{LiquidError, LiquidSettings, LiquidSolver, MAX_PARTICLES, Tank, fill_box, kernel_source};
use crate::surface::{SurfaceSettings, surface};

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

/// A tank 1.6 m long, 1.2 m high and 0.8 m deep with cells of 5 cm.
fn tank() -> Tank {
    Tank::new(Vec3::ZERO, 0.05, [32, 24, 16]).unwrap()
}

fn mean(points: &[Vec3]) -> Vec3 {
    points.iter().fold(Vec3::ZERO, |s, p| s + *p) / points.len().max(1) as f32
}

#[test]
fn every_kernel_has_its_section_and_the_shared_text() {
    for name in ["water_scatter", "water_faces", "water_classify", "water_divergence", "water_gradient", "water_gather"] {
        let text = kernel_source(name).unwrap();
        assert!(text.contains("struct Liquid") && text.contains(&format!("fn {name}(")), "{name}");
        assert_eq!(text.matches("@compute").count(), 1, "{name} is alone in its module");
    }
    assert!(kernel_source("water_nothing").is_none());
}

#[test]
fn tanks_and_settings_are_checked() {
    assert!(matches!(Tank::new(Vec3::ZERO, -1.0, [8, 8, 8]), Err(LiquidError::Invalid(_))));
    assert!(Tank::new(Vec3::ZERO, 0.1, [512, 512, 512]).is_err());
    let t = Tank::new(Vec3::new(1.0, 2.0, 3.0), 0.1, [10, 20, 9]).unwrap();
    assert_eq!(t.interior(), [16, 24, 16]);
    assert!(t.contains(Vec3::new(1.5, 2.5, 3.5)) && !t.contains(Vec3::new(0.9, 2.5, 3.5)) && !t.contains(Vec3::splat(f32::NAN)));
    let mut s =
        LiquidSettings { fastest: 9000.0, per_cell: f32::NAN, crowding: -4.0, cycles: 0, gravity: [f32::INFINITY, -9.81, 0.0], ..LiquidSettings::default() };
    s.sanitize();
    assert_eq!((s.fastest, s.per_cell, s.crowding, s.cycles), (30.0, 8.0, 0.0, 1));
    assert_eq!(s.gravity, [0.0, -9.81, 0.0]);
}

#[test]
fn a_fill_puts_eight_particles_in_each_cell_inside_the_tank_only() {
    let t = tank();
    let all = fill_box(&t, Vec3::splat(-10.0), Vec3::splat(10.0), 2, 0.6, 1);
    assert_eq!(all.len(), 32 * 24 * 16 * 8);
    assert!(all.iter().all(|p| t.contains(*p)));
    let part = fill_box(&t, Vec3::new(0.2, 0.0, 0.0), Vec3::new(0.4, 0.1, 0.8), 2, 0.0, 1);
    assert_eq!(part.len(), 4 * 2 * 16 * 8, "a box of 4 x 2 x 16 cells");
    assert_eq!(fill_box(&t, Vec3::splat(f32::NAN), Vec3::ONE, 2, 0.5, 1).len(), 0);
    assert_eq!(fill_box(&t, Vec3::splat(5.0), Vec3::splat(6.0), 2, 0.5, 1).len(), 0, "outside the tank");
    assert_eq!(fill_box(&t, Vec3::ZERO, Vec3::ONE, 2, 0.5, 7), fill_box(&t, Vec3::ZERO, Vec3::ONE, 2, 0.5, 7));
    assert_ne!(fill_box(&t, Vec3::ZERO, Vec3::ONE, 2, 0.5, 7), fill_box(&t, Vec3::ZERO, Vec3::ONE, 2, 0.5, 8));
    assert!(all.len() <= MAX_PARTICLES);
}

#[test]
fn the_surface_of_a_ball_of_particles_is_a_closed_ball() {
    let spacing = 0.05;
    let mut points = Vec::new();
    for k in -12..=12 {
        for j in -12..=12 {
            for i in -12..=12 {
                let p = Vec3::new(i as f32, j as f32, k as f32) * spacing;
                if p.length() <= 0.5 {
                    points.push(p + Vec3::new(3.0, 1.0, -2.0));
                }
            }
        }
    }
    let mesh = surface(&points, SurfaceSettings::for_spacing(spacing));
    assert!(mesh.triangles() > 500, "{} triangles", mesh.triangles());
    assert_eq!(mesh.positions.len(), mesh.normals.len());
    assert!(mesh.indices.iter().all(|i| (*i as usize) < mesh.positions.len()));
    let centre = Vec3::new(3.0, 1.0, -2.0);
    for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
        let r = (*p - centre).length();
        assert!((0.42..0.62).contains(&r), "a vertex at {r} m from the centre of a ball of 0.5 m");
        assert!((n.length() - 1.0).abs() < 1e-3);
        assert!(n.dot((*p - centre) / r) > 0.5, "normals point out of the liquid");
    }
    // Closed: every edge is shared by exactly two triangles.
    let mut edges = std::collections::BTreeMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *edges.entry((a.min(b), a.max(b))).or_insert(0u32) += 1;
        }
    }
    assert!(edges.values().all(|n| *n == 2), "the mesh is watertight");
    // And facing out: the signed volume is positive and close to the ball's.
    let volume: f32 = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| (mesh.positions[t[0] as usize] - centre).dot((mesh.positions[t[1] as usize] - centre).cross(mesh.positions[t[2] as usize] - centre)) / 6.0)
        .sum();
    let ball = 4.0 / 3.0 * std::f32::consts::PI * 0.5f32.powi(3);
    assert!((volume / ball - 1.0).abs() < 0.25, "volume {volume} against {ball}");
    assert_eq!(surface(&[], SurfaceSettings::for_spacing(spacing)).triangles(), 0);
    assert_eq!(surface(&[Vec3::splat(f32::NAN)], SurfaceSettings::for_spacing(spacing)).triangles(), 0);
    assert_eq!(surface(&points, SurfaceSettings::for_spacing(f32::NAN)).triangles(), 0);
}

#[test]
fn a_blob_in_mid_air_falls_as_gravity_says() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let mut solver = LiquidSolver::new(gpu, t, LiquidSettings::default(), 100_000).unwrap();
    let blob = fill_box(&t, Vec3::new(0.6, 0.8, 0.2), Vec3::new(1.0, 1.0, 0.6), 2, 0.5, 3);
    assert_eq!(solver.add(&blob, Vec3::ZERO), blob.len());
    let before = mean(&solver.read_positions().unwrap());
    let seconds = 0.25;
    solver.advance(seconds, 50).unwrap();
    let after = solver.read_positions().unwrap();
    assert_eq!(after.len(), blob.len(), "no particle is lost");
    let fell = before.y - mean(&after).y;
    let expected = 0.5 * 9.81 * seconds * seconds;
    eprintln!("fell {fell} m in {seconds} s; free fall is {expected} m");
    assert!((fell / expected - 1.0).abs() < 0.12, "fell {fell} m, free fall is {expected} m");
    assert!((mean(&after).x - before.x).abs() < 0.01 && (mean(&after).z - before.z).abs() < 0.01, "and straight down");
}

#[test]
fn still_water_stays_still() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let mut solver = LiquidSolver::new(gpu, t, LiquidSettings::default(), 200_000).unwrap();
    let pool = fill_box(&t, Vec3::ZERO, Vec3::new(1.6, 0.5, 0.8), 2, 0.5, 5);
    solver.add(&pool, Vec3::ZERO);
    let before = mean(&solver.read_positions().unwrap());
    solver.advance(1.0, 120).unwrap();
    let slots = solver.read_slots().unwrap();
    let after: Vec<Vec3> = slots.iter().flatten().map(|d| d.position).collect();
    assert_eq!(after.len(), pool.len(), "no particle is lost");
    let fastest = slots.iter().flatten().fold(0.0f32, |m, d| m.max(d.velocity.length()));
    let mean_speed = slots.iter().flatten().map(|d| d.velocity.length()).sum::<f32>() / after.len().max(1) as f32;
    let sank = before.y - mean(&after).y;
    let top = after.iter().fold(0.0f32, |m, p| m.max(p.y));
    eprintln!("still water after 1 s: sank {sank} m, mean speed {mean_speed} m/s, fastest {fastest} m/s, top at {top} m");
    assert!(sank.abs() < 0.02, "the pool's centre moved {sank} m");
    assert!(top < 0.5 + 0.08, "the surface stays at 0.5 m: {top}");
    // The surface is found cell by cell, so particles on it keep a little jitter: the pool as a
    // whole is at rest, and no particle moves fast.
    assert!(mean_speed < 0.12, "the water is nearly at rest: {mean_speed} m/s on average");
    assert!(fastest < 1.5, "and no particle is thrown about: {fastest} m/s");
    assert!(after.iter().all(|p| t.contains(*p)));
}

#[test]
fn a_dam_break_runs_along_the_floor_and_repeats_exactly() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let column = fill_box(&t, Vec3::ZERO, Vec3::new(0.4, 0.9, 0.8), 2, 0.5, 9);
    let mut runs = Vec::new();
    for _ in 0..2 {
        let mut solver = LiquidSolver::new(gpu.clone(), t, LiquidSettings::default(), 200_000).unwrap();
        solver.add(&column, Vec3::ZERO);
        solver.advance(0.6, 120).unwrap();
        runs.push(solver.read_slots().unwrap());
    }
    assert!(runs[0] == runs[1], "the same start gives the same liquid, bit for bit");
    let after: Vec<Vec3> = runs[0].iter().flatten().map(|d| d.position).collect();
    assert_eq!(after.len(), column.len());
    let (start, end) = (mean(&column), mean(&after));
    let front = after.iter().fold(0.0f32, |m, p| m.max(p.x));
    eprintln!("dam break after 0.6 s: centre from {start} to {end}, front at {front} m");
    assert!(end.x > start.x + 0.15, "the water ran to the right");
    assert!(end.y < start.y - 0.1, "and came down");
    assert!(front > 1.0, "its front is past one metre: {front}");
    assert!(after.iter().all(|p| t.contains(*p)));
    // The volume holds: no cell is packed far past its rest count.
    let mut counts = std::collections::BTreeMap::new();
    for p in &after {
        let c = (*p / t.cell).floor();
        *counts.entry((c.x as i32, c.y as i32, c.z as i32)).or_insert(0u32) += 1;
    }
    let most = counts.values().copied().max().unwrap_or(0);
    eprintln!("the fullest cell holds {most} particles of a rest count of 8");
    assert!(most <= 64, "the fullest cell holds {most} particles of a rest count of 8");
}

#[test]
fn liquid_goes_around_a_solid_and_leaves_through_an_open_side() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let d = t.dims;
    let settings = LiquidSettings { open: [false, true, false, false, false, false], ..LiquidSettings::default() };
    let mut solver = LiquidSolver::new(gpu, t, settings.clone(), 200_000).unwrap();
    let mut kinds = box_kinds(d, settings.open);
    // A pillar in the water's way.
    for k in 6..12 {
        for j in 1..14 {
            for i in 14..18 {
                kinds[d.index(i, j, k)] = SOLID;
            }
        }
    }
    solver.set_solids(&kinds).unwrap();
    let column = fill_box(&t, Vec3::ZERO, Vec3::new(0.4, 0.9, 0.8), 2, 0.5, 9);
    solver.add(&column, Vec3::ZERO);
    solver.advance(2.0, 400).unwrap();
    let slots = solver.read_slots().unwrap();
    let left = slots.iter().flatten().count();
    for particle in slots.iter().flatten() {
        assert!(t.contains(particle.position), "a particle still counted is outside the tank at {}", particle.position);
        let c = (particle.position / t.cell).floor() + Vec3::ONE;
        assert_ne!(kinds[d.index(c.x as u32, c.y as u32, c.z as u32)], SOLID, "a particle is inside the pillar at {}", particle.position);
    }
    eprintln!("{left} of {} particles are still in the tank after 2 s with the +x side open", column.len());
    assert!(left < column.len(), "some of the water left through the open side");
    assert!(left > 0, "and some is still on its way");
    assert_eq!(solver.slots(), column.len(), "slots are not reused");
}

/// A particle almost on a wall, carried toward it by the water behind it, can end its step a
/// rounding step outside the tank. Measured from the grid's corner that point lies exactly on
/// the wall's face, so the first cell seems to hold it and no wall stops it: the solver has to
/// tell by the tank's own corner. (Found on a software adapter, where a dam break left one
/// particle 5e-10 m outside the tank.)
#[test]
fn a_particle_a_hair_from_a_wall_stays_in_the_tank() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let mut solver = LiquidSolver::new(gpu, t, LiquidSettings::default(), 16).unwrap();
    // Close enough to the wall for one step to cross it, and far enough for the grid to see
    // the gap at all (the gap is under a ten-millionth of a cell).
    let gap = 3.1e-9;
    for axis in 0..3 {
        let (mut moved, mut stopped) = (0, 0);
        // From too slow to reach the wall to far past it, in steps fine enough that some speed
        // ends the step within a rounding step of the wall's far side.
        for n in 0..24 {
            let mut probe = Vec3::splat(0.425);
            let mut behind = probe;
            probe[axis] = gap;
            behind[axis] = 0.045;
            let mut toward_wall = Vec3::ZERO;
            toward_wall[axis] = -1.15f32.powi(n);
            solver.clear();
            assert_eq!(solver.add(&[probe, behind], toward_wall), 2);
            solver.step(0.01).unwrap();
            let after = solver.read_slots().unwrap()[0].unwrap();
            assert!(
                t.contains(after.position),
                "at {} m/s toward the low wall of axis {axis} the particle ended outside the tank at {}",
                toward_wall[axis],
                after.position
            );
            if after.velocity[axis] == 0.0 {
                assert_eq!(after.position[axis], gap, "a particle the wall stopped stays where it was");
                stopped += 1;
            } else {
                assert!(after.position[axis] < gap, "the particle moved toward the wall");
                moved += 1;
            }
        }
        eprintln!("axis {axis}: {moved} speeds moved the particle closer to the wall, {stopped} ran it into the wall");
        assert!(moved > 0 && stopped > 0, "the speeds cover both sides of the wall on axis {axis}: {moved} moved, {stopped} stopped");
    }
}

#[test]
fn particles_past_the_capacity_or_outside_the_tank_are_not_added() {
    let Some((gpu, _turn)) = gpu() else { return };
    let t = tank();
    let mut solver = LiquidSolver::new(gpu, t, LiquidSettings::default(), 100).unwrap();
    let points = fill_box(&t, Vec3::ZERO, Vec3::splat(0.2), 2, 0.0, 1);
    assert!(points.len() > 100);
    assert_eq!(solver.add(&[Vec3::splat(-1.0), Vec3::splat(f32::NAN)], Vec3::ZERO), 0);
    assert_eq!(solver.add(&points, Vec3::splat(f32::NAN)), 100);
    assert_eq!(solver.add(&points, Vec3::ZERO), 0);
    assert_eq!(solver.slots(), 100);
    solver.advance(0.05, 5).unwrap();
    assert_eq!(solver.read_positions().unwrap().len(), 100);
    assert!(solver.step(f32::NAN).is_err());
    solver.clear();
    assert_eq!(solver.slots(), 0);
    solver.step(0.01).unwrap();
    assert!(solver.read_positions().unwrap().is_empty());
    assert!(solver.set_solids(&[0; 5]).is_err());
}
