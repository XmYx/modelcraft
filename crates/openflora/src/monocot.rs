//! Palms, grasses and ferns: plants without branching wood, built directly from their parts.

use glam::{Vec2, Vec3};
use std::f32::consts::{PI, TAU};

use crate::dmath::{self, clampf, norm_or};
use crate::leaf::{GOLDEN_ANGLE, LeafSink, instance, leaf_tint};
use crate::limits;
use crate::params::FloraParams;
use crate::rng::{Rng, hash_unit};
use crate::skeleton::{Skeleton, SkeletonNode};
use crate::{MeshData, Parts};

const STREAM_PALM: u64 = 0x7061_6c6d;
const STREAM_GRASS: u64 = 0x6772_6173;
const STREAM_FERN: u64 = 0x6665_726e;

fn push_node(skel: &mut Skeleton, position: Vec3, parent: Option<usize>, radius: f32, order: u32, age: f32, continues_axis: bool) -> usize {
    skel.nodes.push(SkeletonNode { position, parent, radius, order, age, continues_axis });
    skel.nodes.len() - 1
}

/// An arching rachis: `segments` steps of `length / segments`, each turned toward the ground by
/// `bend` radians.
fn arch(start: Vec3, dir: Vec3, length: f32, segments: usize, bend: f32) -> Vec<Vec3> {
    let mut pts = Vec::with_capacity(segments + 1);
    pts.push(start);
    let step = length / segments.max(1) as f32;
    let mut d = dir;
    let mut cur = start;
    for _ in 0..segments {
        d = dmath::rotate_toward(d, Vec3::NEG_Y, bend);
        cur += d * step;
        pts.push(cur);
    }
    pts
}

/// Position and unit tangent at fraction `t` of a polyline (by segment index).
fn along(pts: &[Vec3], t: f32) -> (Vec3, Vec3) {
    let segs = pts.len().saturating_sub(1).max(1);
    let f = clampf(t, 0.0, 1.0) * segs as f32;
    let i = (f.floor() as usize).min(segs - 1);
    let frac = f - i as f32;
    let a = pts.get(i).copied().unwrap_or(Vec3::ZERO);
    let b = pts.get(i + 1).copied().unwrap_or(a);
    (a + (b - a) * frac, norm_or(b - a, Vec3::Y))
}

/// Add a rachis to the skeleton as an axis branching from `junction`.
fn add_axis(skel: &mut Skeleton, junction: usize, pts: &[Vec3], r0: f32, r1: f32, age: f32) {
    let mut parent = junction;
    let n = pts.len().saturating_sub(1).max(1);
    for (k, p) in pts.iter().enumerate().skip(1) {
        let t = k as f32 / n as f32;
        let r = r1 + (r0 - r1) * dmath::powf(1.0 - t, 0.8);
        parent = push_node(skel, *p, Some(parent), r, 1, age, k > 1);
    }
}

/// Leaflets in pairs along a rachis. `size(t)` gives the leaflet length at fraction `t`.
#[allow(clippy::too_many_arguments)]
fn leaflets(
    sink: &mut LeafSink,
    rng: &mut Rng,
    p: &FloraParams,
    pts: &[Vec3],
    per_side: usize,
    spread: f32,
    droop: f32,
    size: &dyn Fn(f32) -> f32,
    height: f32,
    phase: f32,
) {
    let spread = dmath::radians(spread);
    for i in 0..per_side {
        let t = 0.12 + 0.86 * (i as f32 + 0.5) / per_side as f32;
        let (pos, tan) = along(pts, t);
        let side = norm_or(tan.cross(Vec3::Y), dmath::any_perpendicular(tan));
        let up = norm_or(side.cross(tan), Vec3::Y);
        for s in [-1.0f32, 1.0] {
            if sink.full() {
                return;
            }
            if !sink.offer() {
                continue;
            }
            let y = norm_or(tan * dmath::cos(spread) + side * (s * dmath::sin(spread)) + up * 0.15 + Vec3::NEG_Y * (droop * (0.5 + t)), tan);
            let len = size(t) * sink.scale * rng.range(0.88, 1.12);
            if len <= 1e-4 {
                continue;
            }
            let tw = clampf(pos.y / height, 0.0, 1.0);
            let wind = [tw * tw, clampf(0.4 + 0.6 * t, 0.0, 1.0), (phase + 0.05 * t).fract()];
            let tint = leaf_tint(p, rng);
            sink.push(instance(pos, y, up, rng.signed() * 0.2, len, tint, wind));
        }
    }
}

/// A palm: a curved, ringed, slightly bulged trunk and a crown of arching pinnate fronds.
pub(crate) fn palm(p: &FloraParams, seed: u64) -> Parts {
    let mut rng = Rng::new(seed, STREAM_PALM);
    let mut skel = Skeleton::default();
    let h = p.trunk_height;
    let r0 = p.trunk_radius;
    let az = rng.f32() * TAU;
    let lean_dir = Vec3::new(dmath::cos(az), 0.0, dmath::sin(az));
    let wobble_dir = Vec3::new(-lean_dir.z, 0.0, lean_dir.x);
    let lean = dmath::sin(dmath::radians(p.trunk_lean)) / dmath::cos(dmath::radians(p.trunk_lean)).max(0.3);
    let step = 0.03;
    let n = ((h / step).ceil() as usize).clamp(2, 1600);
    let ring_spacing = 0.15;
    let years = p.age.max(1.0);
    let mut top = push_node(&mut skel, Vec3::ZERO, None, r0, 0, years, false);
    let mut top_dir = Vec3::Y;
    for k in 1..=n {
        let t = k as f32 / n as f32;
        let y = h * t;
        let offset = lean_dir * (h * lean * 0.6 * t * t) + wobble_dir * (0.04 * h * dmath::sin(PI * t));
        let pos = Vec3::new(offset.x, y, offset.z);
        let f = (y / ring_spacing).fract();
        let d = f.min(1.0 - f);
        let groove = (1.0 - d / 0.18).max(0.0);
        let r = r0 * (1.0 - 0.3 * t) * (1.0 - 0.06 * groove * groove);
        let prev = skel.nodes.get(top).map_or(Vec3::ZERO, |g| g.position);
        top_dir = norm_or(pos - prev, top_dir);
        top = push_node(&mut skel, pos, Some(top), r, 0, years * (1.0 - t), true);
    }
    let crown = skel.nodes.get(top).map_or(Vec3::Y * h, |g| g.position);
    let fronds = p.frond_count as usize;
    let height = (crown.y + p.frond_length * 0.5).max(0.1);
    let expected = fronds * p.leaflets_per_side as usize * 2;
    let mut sink = LeafSink::new(expected, p.lod, p.max_leaves);
    let segments = match p.lod {
        0 => 14,
        1 => 10,
        2 => 7,
        _ => 5,
    };
    for f in 0..fronds {
        let rel = if fronds > 1 { f as f32 / (fronds - 1) as f32 } else { 0.5 };
        let a = f as f32 * GOLDEN_ANGLE + rng.signed() * 0.15;
        let el = dmath::radians(65.0 * (1.0 - rel) - 30.0 * rel + rng.signed() * 6.0);
        let dir = norm_or(Vec3::new(dmath::cos(el) * dmath::cos(a), dmath::sin(el), dmath::cos(el) * dmath::sin(a)) + top_dir * 0.2, Vec3::Y);
        let young = if rel < 0.2 { 0.7 + 1.5 * rel } else { 1.0 };
        let len = p.frond_length * young * rng.range(0.88, 1.08);
        let bend = (0.03 + 0.07 * rel) * 14.0 / segments as f32;
        let pts = arch(crown, dir, len, segments, bend);
        let rr = 0.012 * len.sqrt() + 0.01;
        add_axis(&mut skel, top, &pts, rr, 0.004, 2.0 * rel);
        let phase = hash_unit(seed, f as u64);
        let max_leaf = p.leaf_length * (len / p.frond_length.max(0.05)).sqrt();
        let size = move |t: f32| max_leaf * dmath::powf(dmath::sin(PI * clampf((t - 0.04) / 0.96, 0.0, 1.0)).max(0.15), 0.5);
        leaflets(&mut sink, &mut rng, p, &pts, p.leaflets_per_side as usize, 62.0, 0.25 + 0.25 * rel, &size, height, phase);
    }
    Parts { skeleton: skel, leaves: sink.out, blades: MeshData::default(), years: years as u32, history: Vec::new() }
}

/// A fern: a rosette of arching fronds with paired pinnae shrinking toward the tip.
pub(crate) fn fern(p: &FloraParams, seed: u64) -> Parts {
    let mut rng = Rng::new(seed, STREAM_FERN);
    let mut skel = Skeleton::default();
    let root = push_node(&mut skel, Vec3::ZERO, None, 0.01, 0, p.age, false);
    let fronds = p.frond_count as usize;
    let expected = fronds * p.leaflets_per_side as usize * 2;
    let mut sink = LeafSink::new(expected, p.lod, p.max_leaves);
    let height = (p.frond_length * 0.8).max(0.05);
    let segments = match p.lod {
        0 => 12,
        1 => 9,
        2 => 6,
        _ => 4,
    };
    for f in 0..fronds {
        let rel = if fronds > 1 { f as f32 / (fronds - 1) as f32 } else { 0.5 };
        let a = f as f32 * GOLDEN_ANGLE + rng.signed() * 0.2;
        let el = dmath::radians(72.0 - 32.0 * rel + rng.signed() * 5.0);
        let dir = Vec3::new(dmath::cos(el) * dmath::cos(a), dmath::sin(el), dmath::cos(el) * dmath::sin(a));
        let len = p.frond_length * (1.0 - 0.25 * rel) * rng.range(0.88, 1.1);
        let bend = (0.07 + 0.06 * rel) * 12.0 / segments as f32;
        let start = Vec3::new(dmath::cos(a), 0.0, dmath::sin(a)) * 0.02;
        let pts = arch(start, dir, len, segments, bend);
        add_axis(&mut skel, root, &pts, 0.004, 0.0012, 1.0);
        let phase = hash_unit(seed, f as u64);
        let max_leaf = p.leaf_length * (len / p.frond_length.max(0.05));
        let size = move |t: f32| max_leaf * (1.0 - 0.85 * t) * (0.45 + 2.5 * t).min(1.0);
        leaflets(&mut sink, &mut rng, p, &pts, p.leaflets_per_side as usize, 68.0, 0.08, &size, height, phase);
    }
    Parts { skeleton: skel, leaves: sink.out, blades: MeshData::default(), years: p.age.max(1.0) as u32, history: Vec::new() }
}

/// A grass tuft: tapered, curved, twisted ribbons. The blades go into their own mesh; the
/// skeleton holds each blade's centre line.
pub(crate) fn grass(p: &FloraParams, seed: u64) -> Parts {
    let mut rng = Rng::new(seed, STREAM_GRASS);
    let mut skel = Skeleton::default();
    let root = push_node(&mut skel, Vec3::ZERO, None, 0.005, 0, p.age, false);
    let keep = match p.lod {
        0 => 1.0,
        1 => 0.7,
        2 => 0.5,
        _ => 0.35,
    };
    let count = ((p.blade_count as f32 * keep).round() as usize).clamp(1, limits::MAX_BLADES as usize);
    let width_scale = 1.0 / keep.sqrt();
    let segs: usize = match p.lod {
        0 => 7,
        1 => 5,
        2 => 4,
        _ => 3,
    };
    let tuft = 0.02 + 0.004 * (p.blade_count as f32).sqrt();
    let mut mesh = MeshData::default();
    for blade in 0..count {
        let az = rng.f32() * TAU;
        let rad = tuft * rng.f32().sqrt();
        let outward = Vec3::new(dmath::cos(az), 0.0, dmath::sin(az));
        let base = outward * rad;
        let lean = dmath::radians(4.0 + 32.0 * (rad / tuft) * rng.range(0.5, 1.2));
        let h = p.blade_height * rng.range(0.55, 1.15);
        let w = p.blade_width * width_scale * rng.range(0.7, 1.3);
        let bend_total = p.blade_curvature * rng.range(0.4, 1.3);
        let twist_total = dmath::radians(p.blade_twist) * rng.signed();
        let axis = norm_or(Vec3::Y.cross(outward), Vec3::X);
        let mut d = norm_or(Vec3::Y * dmath::cos(lean) + outward * dmath::sin(lean), Vec3::Y);
        let step = h / segs as f32;
        let phase = hash_unit(seed, blade as u64);
        let start = mesh.positions.len() as u32;
        let mut cur = base;
        let mut parent = root;
        for k in 0..=segs {
            let t = k as f32 / segs as f32;
            let side = dmath::rotate_about(axis, d, twist_total * t);
            let normal = norm_or(side.cross(d), Vec3::Z);
            let wind = [0.0, clampf(dmath::powf(t, 1.5), 0.0, 1.0), phase];
            if k < segs {
                let half = 0.5 * w * dmath::powf(1.0 - t, 0.5).max(0.05);
                for (x, u) in [(-half, 0.0f32), (half, 1.0)] {
                    mesh.positions.push(cur + side * x);
                    mesh.normals.push(normal);
                    mesh.uvs.push(Vec2::new(u, t));
                    mesh.wind.push(wind);
                }
            } else {
                mesh.positions.push(cur);
                mesh.normals.push(normal);
                mesh.uvs.push(Vec2::new(0.5, 1.0));
                mesh.wind.push(wind);
            }
            if k > 0 {
                parent = push_node(&mut skel, cur, Some(parent), (0.5 * w * (1.0 - t)).max(0.0005), 1, 0.0, k > 1);
            }
            cur += d * step;
            d = norm_or(dmath::rotate_about(d, axis, bend_total / segs as f32), d);
        }
        for k in 0..segs as u32 {
            let l0 = start + 2 * k;
            let r0 = l0 + 1;
            if k + 1 < segs as u32 {
                let (l1, r1) = (l0 + 2, l0 + 3);
                mesh.indices.extend_from_slice(&[l0, r0, l1, r0, r1, l1]);
            } else {
                let tip = l0 + 2;
                mesh.indices.extend_from_slice(&[l0, r0, tip]);
            }
        }
    }
    Parts { skeleton: skel, leaves: Vec::new(), blades: mesh, years: 1, history: Vec::new() }
}
