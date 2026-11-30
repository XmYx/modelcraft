//! The Cloth brush: the surface under the brush behaves like cloth. Vertices inside the brush are
//! pushed (along the stroke, or gathered towards the centre on a still dab), then the edges
//! within twice the radius are put back to the lengths they had before the dab, a fixed number
//! of times (position-based dynamics: Müller et al., 2007). Vertices past one and a half radii
//! and masked ones are pinned, so the cloth blends into the untouched surface. Edges cannot
//! stretch, so pushed material has to go somewhere: it rises into folds and wrinkles. A tiny
//! deterministic nudge along the normal lets a flat sheet choose a side to fold to.
//!
//! Everything runs in vertex-index order with a fixed iteration count, so a stroke replays to the
//! same bits.

use std::collections::HashMap;

use glam::Vec3;

use crate::SculptMesh;
use crate::brush::BrushSettings;

/// Most vertices one cloth dab works on (the rest of a huge region is left as it is).
pub const MAX_CLOTH_VERTS: usize = 50_000;
/// Constraint passes per dab.
pub const ITERATIONS: usize = 8;
/// The region the cloth moves in, in brush radii.
const REACH: f32 = 2.0;
/// From here (in brush radii) vertices are pinned.
const PINNED_FROM: f32 = 1.5;

/// A repeatable value in −0.5..0.5 for a vertex.
fn jitter(v: u32) -> f32 {
    let mut h = v.wrapping_mul(0x9E37_79B1) ^ 0x85EB_CA77;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0 - 0.5
}

/// One cloth dab at `center`; `delta` is how far the pointer moved since the last dab. Returns
/// the new positions of the vertices that moved.
pub(crate) fn dab(m: &mut SculptMesh, b: &BrushSettings, center: Vec3, delta: Vec3, radius: f32, strength: f32, sign: f32) -> Vec<(u32, Vec3)> {
    let mut region = Vec::new();
    m.query_sphere(center, radius * REACH, &mut region);
    if region.is_empty() {
        return Vec::new();
    }
    region.sort_unstable();
    if region.len() > MAX_CLOTH_VERTS {
        // Keep the nearest ones (ties by index, so the choice is repeatable).
        let pos = &m.positions;
        let d = |v: &u32| pos.get(*v as usize).map_or(f32::MAX, |p| p.distance_squared(center));
        region.sort_by(|a, b| d(a).total_cmp(&d(b)).then(a.cmp(b)));
        region.truncate(MAX_CLOTH_VERTS);
        region.sort_unstable();
    }
    let local: HashMap<u32, usize> = region.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    let rest: Vec<Vec3> = region.iter().map(|v| m.positions.get(*v as usize).copied().unwrap_or_default()).collect();
    // Inverse mass: 0 for pinned vertices, less for masked ones.
    let inv: Vec<f32> = region
        .iter()
        .zip(&rest)
        .map(|(v, p)| {
            let free = 1.0 - m.mask.get(*v as usize).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            if p.distance(center) >= radius * PINNED_FROM { 0.0 } else { free }
        })
        .collect();
    // The push: along the stroke when the pointer moves, else gathering towards the centre
    // (inverted: spreading out).
    let moving = delta.length() > radius * 1e-3;
    let mut pos = rest.clone();
    for (i, v) in region.iter().enumerate() {
        let (Some(p), Some(w_inv)) = (rest.get(i).copied(), inv.get(i).copied()) else { continue };
        let d = p.distance(center);
        if d >= radius || w_inv <= 0.0 {
            continue;
        }
        let w = b.weight(d / radius) * strength * w_inv;
        let push = if moving { delta * sign } else { (center - p) * 0.25 * sign };
        let n = m.normals.get(*v as usize).copied().unwrap_or(Vec3::Y);
        if let Some(q) = pos.get_mut(i) {
            *q = p + push * w + n * (jitter(*v) * radius * 0.01 * w);
        }
    }
    // Edges inside the region, each once, with their rest length.
    let mut edges: Vec<(usize, usize, f32)> = Vec::new();
    for (i, v) in region.iter().enumerate() {
        for w in m.neighbors(*v) {
            if let Some(&j) = local.get(w)
                && j > i
                && let (Some(a), Some(c)) = (rest.get(i), rest.get(j))
            {
                edges.push((i, j, a.distance(*c)));
            }
        }
    }
    for _ in 0..ITERATIONS {
        for &(i, j, len) in &edges {
            let (wi, wj) = (inv.get(i).copied().unwrap_or(0.0), inv.get(j).copied().unwrap_or(0.0));
            let sum = wi + wj;
            if sum <= 0.0 {
                continue;
            }
            let (Some(a), Some(c)) = (pos.get(i).copied(), pos.get(j).copied()) else { continue };
            let d = c - a;
            let now = d.length();
            if now <= 1e-12 {
                continue;
            }
            let fix = d * ((now - len) / now / sum);
            if let Some(a) = pos.get_mut(i) {
                *a += fix * wi;
            }
            if let Some(c) = pos.get_mut(j) {
                *c -= fix * wj;
            }
        }
    }
    region.iter().zip(pos.iter().zip(&rest)).filter(|(_, (q, p))| q.is_finite() && q.distance_squared(**p) > 0.0).map(|(v, (q, _))| (*v, *q)).collect()
}
