//! Fine detail carved into a medium's density while it is traced, so a cloud shows folds far
//! smaller than its voxels.
//!
//! The grid keeps the large shape with a soft edge. At every point a ray examines, billow noise
//! (the absolute value of gradient noise over octaves: rounded humps between sharp creases)
//! eats into that edge: humps stand out, creases cut in. This is the usual way film and game
//! clouds get their detail (Schneider and Vos, "The Real-time Volumetric Cloudscapes of Horizon
//! Zero Dawn", SIGGRAPH 2015, erode a base shape with a finer noise in the same spirit). The
//! noise is Perlin's lattice gradient noise ("Improving Noise", SIGGRAPH 2002).
//!
//! Detail only ever takes density away, so the bound the free paths are drawn with (the largest
//! density of a cell) stays a bound and the transport stays unbiased.
//!
//! `media.wgsl` holds the GPU's twin of this file.

use glam::{Vec3, Vec3A};

/// Most octaves of detail.
pub const MAX_DETAIL_OCTAVES: u32 = 10;
/// Steepest edge.
pub const MAX_SHARPNESS: f32 = 64.0;
/// Farthest the finer noise is dragged about by the swirl, in cells.
pub const MAX_SWIRL: f32 = 4.0;
/// Largest number of noise cells across the medium's box.
const MAX_CELLS: f32 = 1e6;

/// Detail carved into a medium's density as it is traced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detail {
    /// How deep the noise cuts, 0 (not at all) to 1 (through the densest parts).
    pub amount: f32,
    /// Noise cells across the medium's box, per axis: more cells, finer detail.
    pub cells: Vec3,
    /// Where the box's corner sits in the noise, in cells.
    pub offset: Vec3,
    /// Sizes of hump on hump, each half as large as the one before.
    pub octaves: u32,
    /// How strong each finer size is against the one before (0..1).
    pub roughness: f32,
    /// How steeply the density rises at the carved edge: 1 soft, 8 crisp.
    pub sharpness: f32,
    /// How far slow noise drags the detail sideways, in cells: folds that curl and trail.
    pub swirl: f32,
    pub seed: u32,
}

impl Default for Detail {
    fn default() -> Detail {
        Detail { amount: 0.0, cells: Vec3::splat(8.0), offset: Vec3::ZERO, octaves: 5, roughness: 0.5, sharpness: 4.0, swirl: 0.0, seed: 0 }
    }
}

fn finite_or(v: f32, other: f32) -> f32 {
    if v.is_finite() { v } else { other }
}

impl Detail {
    /// The settings in range, or `None` when they carve nothing.
    pub fn sanitized(&self) -> Option<Detail> {
        let amount = finite_or(self.amount, 0.0).clamp(0.0, 1.0);
        if amount <= 0.0 {
            return None;
        }
        Some(Detail {
            amount,
            cells: Vec3::from_array(self.cells.to_array().map(|c| finite_or(c, 1.0).clamp(-MAX_CELLS, MAX_CELLS))),
            offset: Vec3::from_array(self.offset.to_array().map(|c| finite_or(c, 0.0).clamp(-MAX_CELLS, MAX_CELLS))),
            octaves: self.octaves.clamp(1, MAX_DETAIL_OCTAVES),
            roughness: finite_or(self.roughness, 0.5).clamp(0.0, 1.0),
            sharpness: finite_or(self.sharpness, 1.0).clamp(1.0, MAX_SHARPNESS),
            swirl: finite_or(self.swirl, 0.0).clamp(0.0, MAX_SWIRL),
            seed: self.seed,
        })
    }

    /// What is left of `density` at `local` (a point of the unit cube): never more than
    /// `density`, and zero where there was none.
    #[inline]
    pub fn carve(&self, density: f32, local: Vec3A) -> f32 {
        if density <= 0.0 {
            return 0.0;
        }
        let x = density.min(1.0);
        // Deep inside even a crease does not reach: no noise to work out.
        if (x - self.amount) * self.sharpness >= 1.0 {
            return density;
        }
        let kept = |humps: f32| (x - self.amount * (1.0 - humps)) * self.sharpness;
        // The octaves are summed largest first; once the ones left cannot bring the answer back
        // into the range between nothing and everything, it is known.
        let humps = self.humps(local, |low, high| kept(low) >= 1.01 || kept(high) <= -0.01);
        density * kept(humps).clamp(0.0, 1.0)
    }

    /// The most [`Detail::carve`] can leave anywhere of densities up to `density`: thin gas keeps
    /// only part of itself even on the tallest humps. Never less than what is left, so it bounds
    /// the free paths, and closer than `density`, so fewer of them end in nothing.
    pub fn most_left(&self, density: f32) -> f32 {
        // (A hair more, for rounding.)
        density * (density.min(1.0) * self.sharpness * 1.0001).clamp(0.0, 1.0)
    }

    /// The billows at `local`: 0 in the creases, 1 on the tallest humps. After each octave
    /// `settled` sees the least and the most the sum can still come to, and may end it there.
    fn humps(&self, local: Vec3A, settled: impl Fn(f32, f32) -> bool) -> f32 {
        let mut p = Vec3::from(local) * self.cells + self.offset;
        if self.swirl > 0.0 {
            let q = p * 0.5;
            p += Vec3::new(
                noise(q + Vec3::new(5.2, 1.3, 8.1), self.seed ^ 0x51AB_17C3),
                noise(q + Vec3::new(9.7, 4.4, 2.6), self.seed ^ 0x2F6E_9D05),
                noise(q + Vec3::new(3.1, 7.8, 6.9), self.seed ^ 0x7C04_E8B1),
            ) * self.swirl;
        }
        let (mut strength, mut total) = (1.0f32, 0.0f32);
        for _ in 0..self.octaves {
            total += strength;
            strength *= self.roughness;
        }
        let (mut sum, mut rest) = (0.0f32, total);
        strength = 1.0;
        for o in 0..self.octaves {
            let shift = Vec3::new(17.3, 41.9, 7.7) * o as f32;
            sum += noise(p + shift, self.seed.wrapping_add(o.wrapping_mul(0x68E3_1DA4))).abs() * strength;
            rest -= strength;
            if settled((2.0 * sum / total).min(1.0), (2.0 * (sum + rest) / total).min(1.0)) {
                break;
            }
            strength *= self.roughness;
            p *= 2.0;
        }
        // The sum rarely passes a half: twice it spans the range.
        (2.0 * sum / total).clamp(0.0, 1.0)
    }
}

fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = seed.wrapping_mul(0x9E37_79B9) ^ (x as u32).wrapping_mul(0x85EB_CA6B);
    h ^= (y as u32).wrapping_mul(0xC2B2_AE35);
    h = h.rotate_left(13) ^ (z as u32).wrapping_mul(0x27D4_EB2F);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

/// The dot product of `d` with one of the twelve directions to the edges of a cube.
#[inline]
fn along_edge(h: u32, d: Vec3) -> f32 {
    let k = h % 12;
    let a = if k & 1 == 0 { 1.0 } else { -1.0 };
    let b = if k & 2 == 0 { 1.0 } else { -1.0 };
    match k >> 2 {
        0 => a * d.x + b * d.y,
        1 => a * d.x + b * d.z,
        _ => a * d.y + b * d.z,
    }
}

/// Gradient noise at `p`, about -1..1; zero at every lattice point and very far out.
pub fn noise(p: Vec3, seed: u32) -> f32 {
    if !p.is_finite() || p.abs().max_element() > 1e7 {
        return 0.0;
    }
    let f = p.floor();
    let t = p - f;
    let (i, j, k) = (f.x as i32, f.y as i32, f.z as i32);
    let corner = |a: i32, b: i32, c: i32| along_edge(hash(i + a, j + b, k + c, seed), t - Vec3::new(a as f32, b as f32, c as f32));
    let w = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let lerp = |a: f32, b: f32, s: f32| a + (b - a) * s;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), w.x);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), w.x);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), w.x);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), w.x);
    lerp(lerp(x00, x10, w.y), lerp(x01, x11, w.y), w.z).clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail() -> Detail {
        Detail { amount: 0.7, cells: Vec3::splat(12.0), octaves: 5, swirl: 0.8, seed: 9, ..Detail::default() }.sanitized().unwrap()
    }

    #[test]
    fn detail_only_takes_density_away_and_leaves_none_where_there_was_none() {
        let d = detail();
        let (mut cut, mut kept) = (0, 0);
        for n in 0..4000u32 {
            let p = Vec3A::new((n * 37 % 997) as f32 / 997.0, (n * 91 % 991) as f32 / 991.0, (n * 53 % 983) as f32 / 983.0);
            let density = (n % 13) as f32 / 8.0;
            let c = d.carve(density, p);
            assert!((0.0..=density).contains(&c), "{c} of {density} at {p}");
            assert_eq!(d.carve(0.0, p), 0.0);
            assert_eq!(c, d.carve(density, p), "the same every time");
            cut += u32::from(c < density * 0.5);
            kept += u32::from(density > 0.0 && c > density * 0.5);
        }
        assert!(cut > 400 && kept > 400, "it carves some and leaves some: {cut}, {kept}");
    }

    #[test]
    fn stopping_early_changes_nothing_and_the_bound_holds() {
        for d in
            [detail(), Detail { amount: 0.75, sharpness: 2.0, octaves: 7, roughness: 0.55, ..detail() }, Detail { amount: 1.0, sharpness: 64.0, ..detail() }]
        {
            for n in 0..4000u32 {
                let p = Vec3A::new((n * 37 % 997) as f32 / 997.0, (n * 91 % 991) as f32 / 991.0, (n * 53 % 983) as f32 / 983.0);
                let density = (n % 29) as f32 / 20.0;
                let all = d.humps(p, |_, _| false);
                let whole = density * ((density.min(1.0) - d.amount * (1.0 - all)) * d.sharpness).clamp(0.0, 1.0);
                let c = d.carve(density, p);
                assert_eq!(c, whole, "{density} at {p}");
                assert!(c <= d.most_left(density) && d.most_left(density) <= density);
            }
        }
    }

    #[test]
    fn detail_that_carves_nothing_is_none_and_bad_numbers_are_repaired() {
        assert_eq!(Detail::default().sanitized(), None);
        assert_eq!(Detail { amount: f32::NAN, ..Detail::default() }.sanitized(), None);
        let bad = Detail {
            amount: 9.0,
            cells: Vec3::new(f32::NAN, f32::INFINITY, 1e30),
            offset: Vec3::splat(f32::NAN),
            octaves: 4000,
            roughness: -1.0,
            sharpness: f32::NAN,
            swirl: 1e9,
            seed: u32::MAX,
        };
        let d = bad.sanitized().unwrap();
        assert_eq!((d.amount, d.octaves, d.roughness, d.sharpness, d.swirl), (1.0, MAX_DETAIL_OCTAVES, 0.0, 1.0, MAX_SWIRL));
        assert!(d.cells.is_finite() && d.offset.is_finite());
        for p in [Vec3A::ZERO, Vec3A::ONE, Vec3A::splat(0.37)] {
            let c = d.carve(0.6, p);
            assert!((0.0..=0.6).contains(&c), "{c}");
        }
    }
}
