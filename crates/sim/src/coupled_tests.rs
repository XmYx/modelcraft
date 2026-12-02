//! Cloth that pushes rigid bodies: momentum passes from the cloth to the body it lands on, an
//! off-centre landing turns a body, passive and excluded bodies stay put, and the bake repeats.

use glam::Vec3;

use crate::cloth::{ClothDesc, ClothSettings, ClothSolver};
use crate::coupled::{CoupledWorld, MAX_PUSHING_CLOTHS, PushingCloth};
use crate::rigid::{BodyDesc, BodyRole, RigidSettings, RigidWorld, WorldDesc};
use crate::{BakeConfig, FrameCache, Silent, SimTiming, bake};

const BOX: u64 = 7;
const FRAMES: u32 = 36;
const FPS: f64 = 24.0;

/// The eight corners and twelve triangles of an axis-aligned box.
fn cuboid(centre: Vec3, half: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut pts = Vec::new();
    for z in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for x in [-1.0, 1.0] {
                pts.push(centre + half * Vec3::new(x, y, z));
            }
        }
    }
    let quads = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];
    let tris = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    (pts, tris)
}

/// A 1 m box at the origin in a world without gravity or ground, so only the cloth moves it.
fn floating_box(role: BodyRole, mass: f32) -> RigidWorld {
    let (points, triangles) = cuboid(Vec3::ZERO, Vec3::splat(0.5));
    let settings = RigidSettings { role, mass, linear_damping: 0.0, angular_damping: 0.0, can_sleep: false, ..RigidSettings::default() };
    let body = BodyDesc { id: BOX, points, triangles, settings, motion: Vec::new() };
    RigidWorld::new(WorldDesc { gravity: Vec3::ZERO, ground: None, bodies: vec![body] }).unwrap()
}

/// A flat square sheet of `n` × `n` quads, `size` across, centred over (`x`, 0) at height `y`.
fn sheet(n: u32, size: f32, x: f32, y: f32) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    let mut points = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            let (u, v) = (i as f32 / n as f32 - 0.5, j as f32 / n as f32 - 0.5);
            points.push(Vec3::new(x + u * size, y, v * size));
        }
    }
    let row = n + 1;
    let mut polygons = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let a = j * row + i;
            polygons.push(vec![a, a + row, a + row + 1, a + 1]);
        }
    }
    (points, polygons)
}

/// An 0.8 m, 1 kg cloth that falls under its own gravity from 0.3 m above the box.
fn falling_cloth(x: f32, settings: ClothSettings) -> ClothSolver {
    let (points, polygons) = sheet(8, 0.8, x, 0.8);
    ClothSolver::new(ClothDesc { points, polygons, settings, pin_motion: Vec::new(), start_frame: 1.0 }, None).unwrap()
}

/// No air drag: nothing but the cloth's gravity acts from outside.
fn plain() -> ClothSettings {
    ClothSettings { damping: 0.0, ..ClothSettings::default() }
}

fn config() -> BakeConfig {
    BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: f64::from(FRAMES), fps: FPS, substeps: 8 }, seed: 3, ..BakeConfig::default() }
}

fn centre(points: &[Vec3]) -> Vec3 {
    points.iter().copied().sum::<Vec3>() / points.len().max(1) as f32
}

/// The box's points and the cloth's points of frame `f`.
fn split(cache: &FrameCache, f: usize) -> (Vec<Vec3>, Vec<Vec3>) {
    let frame = cache.frame(f).unwrap();
    (frame[..8].to_vec(), frame[8..].to_vec())
}

#[test]
fn a_falling_cloth_hands_its_momentum_to_the_box_it_lands_on() {
    let cloth = falling_cloth(0.0, plain());
    let masses = cloth.vertex_masses();
    let cloth_mass: f32 = masses.iter().sum();
    assert!((cloth_mass - 1.0).abs() < 1e-3);
    let box_mass = 1.0;
    let mut w = CoupledWorld::new(floating_box(BodyRole::Active, box_mass), vec![PushingCloth { solver: cloth, others: None }], 1.0).unwrap();
    assert_eq!(w.cloth_ranges(), vec![8..89]);
    let cache = bake(&mut w, &config(), &mut Silent).unwrap();
    let last = cache.frames() - 1;
    let (box0, cloth0) = split(&cache, 0);
    let (box1, cloth1) = split(&cache, last);
    // The box moved down with the cloth on it, and the cloth did not pass through it.
    let drop = centre(&box0).y - centre(&box1).y;
    assert!(drop > 1.0, "the box was pushed down {drop} m");
    let top = box1.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let middle = cloth1[40];
    assert!(middle.y > top - 0.01, "the middle of the cloth is still on the box: {} against {top}", middle.y);
    // Gravity acts on the cloth only and nothing else pushes from outside, so the centre of mass
    // of box and cloth together falls as their total mass pulled by the cloth's weight.
    let com = |b: &[Vec3], c: &[Vec3]| (centre(b) * box_mass + c.iter().zip(&masses).map(|(p, m)| *p * *m).sum::<Vec3>()) / (box_mass + cloth_mass);
    let t = last as f32 / FPS as f32;
    let expected = 0.5 * 9.81 * t * t * cloth_mass / (box_mass + cloth_mass);
    let fell = com(&box0, &cloth0).y - com(&box1, &cloth1).y;
    assert!((fell - expected).abs() < 0.05 * expected, "the centre of mass fell {fell} m, momentum says {expected} m");
    // The box alone does not move.
    let mut alone = floating_box(BodyRole::Active, box_mass);
    let still = bake(&mut alone, &config(), &mut Silent).unwrap();
    assert_eq!(still.frame(last).unwrap(), &box0[..], "nothing else moves the box");
}

#[test]
fn a_cloth_landing_on_one_side_turns_the_box() {
    let mut w = CoupledWorld::new(floating_box(BodyRole::Active, 2.0), vec![PushingCloth { solver: falling_cloth(0.35, plain()), others: None }], 1.0).unwrap();
    let cache = bake(&mut w, &config(), &mut Silent).unwrap();
    let (box0, _) = split(&cache, 0);
    let (box1, _) = split(&cache, cache.frames() - 1);
    // Corners 1 and 3 are on the +X side, 0 and 2 on the -X side (bottom and top, at -Z).
    let side = |b: &[Vec3], i: usize, k: usize| (b[i].y + b[k].y) / 2.0;
    let plus = side(&box0, 1, 3) - side(&box1, 1, 3);
    let minus = side(&box0, 0, 2) - side(&box1, 0, 2);
    assert!(plus > minus + 0.05, "the loaded side went down further: {plus} against {minus}");
}

#[test]
fn passive_and_excluded_bodies_stay_put_and_the_bake_repeats() {
    // A passive box holds the cloth and is never moved by it; it writes no points.
    let mut w = CoupledWorld::new(floating_box(BodyRole::Passive, 1.0), vec![PushingCloth { solver: falling_cloth(0.0, plain()), others: None }], 1.0).unwrap();
    let cache = bake(&mut w, &config(), &mut Silent).unwrap();
    assert_eq!(cache.points(), 81);
    let middle = cache.frame(cache.frames() - 1).unwrap()[40];
    assert!(middle.y > 0.5 - 0.01 && middle.y < 0.6, "the cloth rests on the passive box: {}", middle.y);
    // A cloth told to collide with something else falls past the box and leaves it alone.
    let other = ClothSettings { collide_with: vec![BOX + 1], ..plain() };
    let mut w = CoupledWorld::new(floating_box(BodyRole::Active, 1.0), vec![PushingCloth { solver: falling_cloth(0.0, other), others: None }], 1.0).unwrap();
    let cache = bake(&mut w, &config(), &mut Silent).unwrap();
    let (box0, _) = split(&cache, 0);
    let (box1, cloth1) = split(&cache, cache.frames() - 1);
    assert_eq!(box0, box1);
    assert!(cloth1[40].y < -1.0, "the cloth fell through: {}", cloth1[40].y);
    // The same world bakes the same bits.
    let twice = || {
        let mut w =
            CoupledWorld::new(floating_box(BodyRole::Active, 1.0), vec![PushingCloth { solver: falling_cloth(0.2, plain()), others: None }], 1.0).unwrap();
        bake(&mut w, &config(), &mut Silent).unwrap().checksum()
    };
    assert_eq!(twice(), twice());
}

#[test]
fn a_world_takes_a_bounded_number_of_pushing_cloths() {
    let cloths = || (0..=MAX_PUSHING_CLOTHS).map(|_| PushingCloth { solver: falling_cloth(0.0, plain()), others: None }).collect::<Vec<_>>();
    assert!(CoupledWorld::new(floating_box(BodyRole::Active, 1.0), cloths(), 1.0).is_err());
    let mut fewer = cloths();
    fewer.truncate(MAX_PUSHING_CLOTHS);
    assert!(CoupledWorld::new(floating_box(BodyRole::Active, 1.0), fewer, 1.0).is_ok());
}
