//! Gradient noise in three dimensions, and the "billow" fractal sum of its absolute value.
//!
//! The noise is the lattice kind Perlin described ("An Image Synthesizer", SIGGRAPH 1985;
//! "Improving Noise", SIGGRAPH 2002): every lattice point gets a pseudo-random gradient (one of
//! the twelve directions to the edges of a cube, chosen by hashing the point's coordinates and a
//! seed), each of the eight corners around a point contributes the dot product of its gradient
//! with the offset to the point, and the contributions are blended with the quintic fade
//! `6t⁵ − 15t⁴ + 10t³`, so the noise and its slope are continuous. It is zero at every lattice
//! point and stays within about ±1.
//!
//! Billow noise sums `|noise|` over octaves of doubling frequency, each weaker by `roughness`.
//! The absolute value folds every zero crossing into a sharp crease between rounded humps: the
//! look of cumulus and of smoke that billows.

use glam::Vec3;

/// Most octaves summed.
pub const MAX_OCTAVES: u32 = 12;

const GRADIENTS: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    // A few rounds of multiply and xor-shift (integer mixing); every input bit reaches every
    // output bit.
    let mut h = seed.wrapping_mul(0x9E37_79B9) ^ (x as u32).wrapping_mul(0x85EB_CA6B);
    h ^= (y as u32).wrapping_mul(0xC2B2_AE35);
    h = h.rotate_left(13) ^ (z as u32).wrapping_mul(0x27D4_EB2F);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Gradient noise at `p`, about −1..1 (0 where `p` is not finite or very far out).
pub fn noise(p: Vec3, seed: u32) -> f32 {
    if !p.is_finite() || p.abs().max_element() > 1e7 {
        return 0.0;
    }
    let f = p.floor();
    let t = p - f;
    let (i, j, k) = (f.x as i32, f.y as i32, f.z as i32);
    let corner = |a: i32, b: i32, c: i32| {
        let g = GRADIENTS[(hash(i + a, j + b, k + c, seed) % 12) as usize];
        let d = t - Vec3::new(a as f32, b as f32, c as f32);
        g[0] * d.x + g[1] * d.y + g[2] * d.z
    };
    let (u, v, w) = (fade(t.x), fade(t.y), fade(t.z));
    let lerp = |a: f32, b: f32, s: f32| a + (b - a) * s;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), u);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), u);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), u);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w).clamp(-1.0, 1.0)
}

/// Billow noise, 0..1: `|noise|` summed over `octaves` octaves from `p`, each at twice the
/// frequency and `roughness` (0..1) times the strength of the one before, normalised by the
/// total strength. Octave `o` is read at `at(o)`, so a caller may move finer octaves elsewhere.
pub fn billow(octaves: u32, roughness: f32, seed: u32, mut at: impl FnMut(u32) -> Vec3) -> f32 {
    let roughness = if roughness.is_finite() { roughness.clamp(0.0, 1.0) } else { 0.5 };
    let (mut sum, mut strength, mut total, mut scale) = (0.0f32, 1.0f32, 0.0f32, 1.0f32);
    for o in 0..octaves.clamp(1, MAX_OCTAVES) {
        // Each octave its own lattice offset as well as its own seed, so octaves never line up.
        let shift = Vec3::new(17.3, 41.9, 7.7) * o as f32;
        sum += noise(at(o) * scale + shift, seed.wrapping_add(o.wrapping_mul(0x68E3_1DA4))).abs() * strength;
        total += strength;
        strength *= roughness;
        scale *= 2.0;
    }
    if total > 0.0 { (sum / total).clamp(0.0, 1.0) } else { 0.0 }
}
