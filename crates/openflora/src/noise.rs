//! Value noise for bark relief, periodic around the branch so the seam matches.

use crate::rng::hash_unit;

fn lattice(i: i32, j: i32, seed: u64) -> f32 {
    let key = (u64::from(i as u32) << 32) | u64::from(j as u32);
    hash_unit(seed, key)
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Smooth value noise in 0..1, periodic in `x` with integer `period` (at least 1).
pub(crate) fn value_wrap(x: f32, y: f32, period: i32, seed: u64) -> f32 {
    if !x.is_finite() || !y.is_finite() {
        return 0.5;
    }
    let period = period.max(1);
    let (xf, yf) = (x.floor(), y.floor());
    let (ix, iy) = (xf as i32, yf as i32);
    let (sx, sy) = (smooth(x - xf), smooth(y - yf));
    let h = |i: i32, j: i32| lattice(i.rem_euclid(period), j, seed);
    let a = h(ix, iy) + (h(ix.wrapping_add(1), iy) - h(ix, iy)) * sx;
    let b = h(ix, iy.wrapping_add(1)) + (h(ix.wrapping_add(1), iy.wrapping_add(1)) - h(ix, iy.wrapping_add(1))) * sx;
    a + (b - a) * sy
}

/// Ridged noise in 0..1: sharp crests where the value noise crosses its middle, like bark plates
/// separated by furrows.
pub(crate) fn ridged_wrap(x: f32, y: f32, period: i32, seed: u64) -> f32 {
    let n = value_wrap(x, y, period, seed);
    let r = 1.0 - (2.0 * n - 1.0).abs();
    r * r
}
