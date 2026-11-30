//! Ropes: hanging from a pin, keeping their length, sagging between two pins, lying on a floor,
//! determinism and hostile input.

use std::sync::Arc;

use glam::Vec3;

use crate::cloth::{ColliderMesh, ColliderProvider};
use crate::rope::*;
use crate::{BakeConfig, FrameCache, Silent, SimTiming, bake};

/// A straight horizontal chain of `n` points from the origin along +X, `length` long, at height `y`.
fn line(n: usize, length: f32, y: f32) -> Vec<Vec3> {
    (0..n).map(|k| Vec3::new(length * k as f32 / (n - 1) as f32, y, 0.0)).collect()
}

fn run(chains: Vec<Vec<Vec3>>, settings: RopeSettings, colliders: Option<ColliderProvider>, frames: u32) -> (FrameCache, RopeSolver) {
    let mut s = RopeSolver::new(RopeDesc { chains, settings, pin_motion: Vec::new(), start_frame: 1.0 }, colliders).unwrap();
    let cfg = BakeConfig { timing: SimTiming { start_frame: 1.0, end_frame: f64::from(frames), fps: 24.0, substeps: 8 }, seed: 1, ..BakeConfig::default() };
    (bake(&mut s, &cfg, &mut Silent).unwrap(), s)
}

#[test]
fn a_rope_pinned_at_one_end_swings_down_and_keeps_its_length() {
    let (c, s) = run(vec![line(21, 2.0, 3.0)], RopeSettings { collide: false, ..RopeSettings::default() }, None, 96);
    let end = c.frame(95).unwrap();
    assert_eq!(end[0], Vec3::new(0.0, 3.0, 0.0), "the pin holds");
    let lowest = (0..c.frames()).map(|f| c.frame(f).unwrap()[20].y).fold(f32::MAX, f32::min);
    assert!(lowest < 1.2, "the free end swung down to {lowest}");
    assert!(s.max_stretch() < 0.02, "a link stretched by {}", s.max_stretch());
    let length: f32 = end.windows(2).map(|w| w[0].distance(w[1])).sum();
    assert!((length - 2.0).abs() < 0.04, "length {length}");
}

#[test]
fn a_rope_pinned_at_both_ends_sags_in_the_middle_symmetrically() {
    let settings = RopeSettings { pin_end: true, stretch: 0.9, collide: false, ..RopeSettings::default() };
    let (c, _) = run(vec![line(21, 2.0, 3.0)], settings, None, 72);
    let end = c.frame(71).unwrap();
    assert!(end[10].y < 3.0 - 0.05, "the middle sagged to {}", end[10].y);
    assert_eq!(end[20], Vec3::new(2.0, 3.0, 0.0));
    assert!((end[5].y - end[15].y).abs() < 0.02, "symmetric: {} vs {}", end[5].y, end[15].y);
}

#[test]
fn a_dropped_rope_lies_on_the_floor_and_repeats() {
    let pos = vec![Vec3::new(-50.0, 0.0, -50.0), Vec3::new(50.0, 0.0, -50.0), Vec3::new(50.0, 0.0, 50.0), Vec3::new(-50.0, 0.0, 50.0)];
    let floor = ColliderMesh { positions: Arc::new(pos), triangles: Arc::new(vec![[0, 2, 1], [0, 3, 2]]) };
    let make = || -> ColliderProvider {
        let f = floor.clone();
        Box::new(move |_| vec![f.clone()])
    };
    let settings = RopeSettings { pin_start: false, thickness: 0.02, ..RopeSettings::default() };
    let (a, _) = run(vec![line(11, 1.0, 0.5)], settings.clone(), Some(make()), 48);
    let end = a.frame(47).unwrap();
    assert!(end.iter().all(|p| p.y > 0.0 && p.y < 0.06), "it lies on the floor: {:?}", end.iter().map(|p| p.y).collect::<Vec<_>>());
    let (b, _) = run(vec![line(11, 1.0, 0.5)], settings, Some(make()), 48);
    assert_eq!(a.checksum(), b.checksum());
}

#[test]
fn several_chains_and_hostile_input() {
    let (c, _) = run(vec![line(5, 1.0, 1.0), line(3, 1.0, 2.0)], RopeSettings { collide: false, ..RopeSettings::default() }, None, 4);
    assert_eq!(c.points(), 8);
    let bad = |chains: Vec<Vec<Vec3>>| {
        RopeSolver::new(RopeDesc { chains, settings: RopeSettings::default(), pin_motion: Vec::new(), start_frame: 1.0 }, None).is_err()
    };
    assert!(bad(vec![]));
    assert!(bad(vec![vec![Vec3::NAN, Vec3::ZERO]]));
    assert!(bad((0..MAX_CHAINS + 1).map(|_| vec![Vec3::ZERO]).collect()));
    let mut s = RopeSettings { stretch: f32::NAN, iterations: 0, thickness: -1.0, ..RopeSettings::default() };
    s.sanitize();
    assert!(s.stretch.is_finite() && s.iterations == 1 && s.thickness > 0.0);
}
