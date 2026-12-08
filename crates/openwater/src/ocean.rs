//! A spectral ocean surface.
//!
//! The model follows J. Tessendorf, "Simulating Ocean Water" (SIGGRAPH course notes, 2001), with
//! the empirical spectra of D. Horvath, "Empirical directional wave spectra for computer
//! graphics" (DigiPro 2015) and its sources:
//!
//! * the JONSWAP frequency spectrum (Hasselmann et al., 1973), with peak frequency and Phillips
//!   constant from wind speed and fetch;
//! * the finite-depth correction of Kitaigorodskii, in the approximation of Thompson and Vincent
//!   (1983) (the "TMA" spectrum), applied as a multiplier;
//! * the directional spreading of Donelan and Banner as given by Horvath, narrowed by a swell
//!   parameter;
//! * the linear dispersion relation with depth and optionally surface tension.
//!
//! The ocean is a sum of up to four periodic tiles ("cascades") of different size. Each tile is a
//! random realisation of the spectrum on an N by N grid of wave vectors; at time `t` the complex
//! amplitudes are advanced by their dispersion phase and turned into height, horizontal
//! displacement, slopes and displacement derivatives by inverse FFT. Each tile keeps only the
//! wave numbers between its own cut-offs, so no band of the spectrum is counted twice.
//!
//! # Conventions
//!
//! * Axes: `x` and `z` are horizontal, `y` is up. `wind_direction` is the direction the wind (and
//!   the waves) travel toward, in degrees from `+x` toward `+z`.
//! * A plane wave of wave vector `k` travels toward `+k`: the time factor is
//!   `h(k, t) = h0(k) e^(-i w t) + conj(h0(-k)) e^(+i w t)` (the same wave field as Tessendorf's
//!   `e^(+i w t)` form with `k` replaced by `-k`).
//! * The horizontal displacement is `D = +i k/|k| h(k, t)` transformed, so water at a crest moves
//!   in the direction of travel and crests sharpen; the Jacobian of the mapping
//!   `x -> x + lambda D(x)` is `J = (1 + lambda D_xx)(1 + lambda D_zz) - (lambda D_xz)^2` and the
//!   surface folds (white caps) where `J < 0`.
//! * Amplitudes: for the omnidirectional-in-`k` density `Psi(k, theta) = S(w, theta) (dw/dk) / k`
//!   the realised amplitude of grid mode `k` has `E|h0|^2 = Psi dk_x dk_z / 2`, so that the two
//!   counter-rotating terms together carry `Psi dk_x dk_z` and the height variance is the
//!   integral of the spectrum.

use crate::fft::{Complex, Direction, FftError, FftPlan};
use crate::rng::Rng;
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

/// Gravity, m/s^2.
pub const GRAVITY: f32 = 9.80665;
const G64: f64 = 9.80665;
/// Smallest tile resolution.
pub const MIN_RESOLUTION: u32 = 16;
/// Largest tile resolution.
pub const MAX_RESOLUTION: u32 = 1024;
/// Most cascades.
pub const MAX_CASCADES: u32 = 4;
/// Most vertices [`Ocean::mesh`] builds.
pub const MAX_MESH_VERTICES: usize = 4_000_000;
/// Surface tension over density, m^3/s^2 (about 0.073 N/m over 1000 kg/m^3).
const SURFACE_TENSION_OVER_RHO: f64 = 7.3e-5;
/// Ratio of the patch lengths of successive cascades (not an integer, so tiles do not line up).
const CASCADE_RATIO: f64 = 6.8;
/// Dimensionless fetch `g F / U^2` beyond which the sea is fully developed.
const FULLY_DEVELOPED_FETCH_NUMBER: f64 = 15_800.0;
/// Coarsest mip level kept (texels per side).
const MIN_MIP_SIZE: usize = 8;
/// How fast foam coverage ramps in below the threshold, per unit of Jacobian.
const FOAM_GAIN: f32 = 2.5;
/// Largest `|time|` accepted by [`Ocean::update`], seconds.
const MAX_TIME: f64 = 1.0e9;
/// Longest gap that still decays foam, seconds.
const MAX_FOAM_DT: f64 = 3600.0;
/// Upper bound of grid points over all cascades.
const MAX_TOTAL_POINTS: usize = 4 * 1024 * 1024;

// Indices into a texel.
const T_H: usize = 0;
const T_DX: usize = 1;
const T_DZ: usize = 2;
const T_SX: usize = 3;
const T_SZ: usize = 4;
const T_JXX: usize = 5;
const T_JZZ: usize = 6;
const T_JXZ: usize = 7;
const TEXEL_REST: [f32; 8] = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0];

/// What can go wrong when an ocean is built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OceanError {
    /// The transform could not run.
    #[error("transform failed: {0}")]
    Fft(#[from] FftError),
    /// The grids would hold more points than the crate allows.
    #[error("{points} grid points exceed the limit of {limit}")]
    TooLarge { points: usize, limit: usize },
}

/// Parameters of an ocean, in physical units. [`OceanParams::sanitize`] clamps every field to its
/// valid range (and replaces NaN with the default), and is applied by [`Ocean::new`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OceanParams {
    /// Wind speed at 10 m height, m/s (0.5 to 60).
    pub wind_speed: f32,
    /// Direction the wind and waves travel toward, degrees from `+x` toward `+z`.
    pub wind_direction: f32,
    /// Distance the wind has blown over open water, metres (1 000 to 10 000 000). Beyond the
    /// fully developed fetch for the wind speed it has no further effect.
    pub fetch: f32,
    /// Water depth, metres (0.5 to 10 000). Shallow water lowers and slows the long waves.
    pub depth: f32,
    /// JONSWAP peak enhancement factor (1 to 7, 3.3 is the mean of the North Sea data).
    pub gamma: f32,
    /// 0 for a wind sea to 1 for a long-crested swell: narrows the directional spread.
    pub swell: f32,
    /// Horizontal displacement scale (0 to 5); 0 gives sinusoidal waves, about 1 sharp crests.
    pub choppiness: f32,
    /// Grid points per side of every tile: a power of two from 16 to 1024 (rounded up).
    pub resolution: u32,
    /// Number of tiles with different patch lengths, 1 to 4.
    pub cascades: u32,
    /// Side of the largest tile, metres (4 to 20 000); each further tile is 6.8 times smaller.
    pub patch_length: f32,
    /// Include the capillary term of the dispersion relation (changes the ripples' speed).
    pub surface_tension: bool,
    /// Jacobian below which foam is generated (-1 to 2); each cascade's foam follows the Jacobian of
    /// the surface made of that cascade and all coarser ones.
    pub foam_threshold: f32,
    /// Exponential decay rate of foam, 1/s (0 to 50).
    pub foam_decay: f32,
}

impl Default for OceanParams {
    fn default() -> Self {
        Self::breeze()
    }
}

fn finite_or(v: f32, default: f32) -> f32 {
    if v.is_finite() { v } else { default }
}

impl OceanParams {
    /// A glassy sea: a light air of 3 m/s on a short fetch, Hs about 0.2 m.
    #[must_use]
    pub fn calm() -> Self {
        OceanParams {
            wind_speed: 3.0,
            wind_direction: 0.0,
            fetch: 15_000.0,
            depth: 500.0,
            gamma: 3.3,
            swell: 0.35,
            choppiness: 0.7,
            resolution: 256,
            cascades: 3,
            patch_length: 60.0,
            surface_tension: true,
            foam_threshold: 0.4,
            foam_decay: 2.0,
        }
    }

    /// A moderate breeze of 7.5 m/s (Beaufort 4), Hs about 1 m.
    #[must_use]
    pub fn breeze() -> Self {
        OceanParams {
            wind_speed: 7.5,
            wind_direction: 0.0,
            fetch: 60_000.0,
            depth: 1000.0,
            gamma: 3.3,
            swell: 0.25,
            choppiness: 1.1,
            resolution: 256,
            cascades: 3,
            patch_length: 250.0,
            surface_tension: true,
            foam_threshold: 0.7,
            foam_decay: 2.0,
        }
    }

    /// A gale of 17 m/s (Beaufort 8), Hs about 5 m.
    #[must_use]
    pub fn gale() -> Self {
        OceanParams {
            wind_speed: 17.0,
            wind_direction: 0.0,
            fetch: 250_000.0,
            depth: 2000.0,
            gamma: 3.3,
            swell: 0.2,
            choppiness: 1.6,
            resolution: 256,
            cascades: 4,
            patch_length: 1000.0,
            surface_tension: true,
            foam_threshold: 0.75,
            foam_decay: 1.5,
        }
    }

    /// A storm of 26 m/s (Beaufort 10), Hs about 9 m.
    #[must_use]
    pub fn storm() -> Self {
        OceanParams {
            wind_speed: 26.0,
            wind_direction: 0.0,
            fetch: 500_000.0,
            depth: 3000.0,
            gamma: 3.3,
            swell: 0.15,
            choppiness: 1.8,
            resolution: 512,
            cascades: 4,
            patch_length: 2000.0,
            surface_tension: true,
            foam_threshold: 0.5,
            foam_decay: 1.2,
        }
    }

    /// Clamp every field into its valid range; NaN and infinities become the default value.
    pub fn sanitize(&mut self) {
        let d = Self::breeze();
        self.wind_speed = finite_or(self.wind_speed, d.wind_speed).clamp(0.5, 60.0);
        self.wind_direction = if self.wind_direction.is_finite() { self.wind_direction.rem_euclid(360.0) } else { 0.0 };
        self.fetch = finite_or(self.fetch, d.fetch).clamp(1_000.0, 10_000_000.0);
        self.depth = finite_or(self.depth, d.depth).clamp(0.5, 10_000.0);
        self.gamma = finite_or(self.gamma, d.gamma).clamp(1.0, 7.0);
        self.swell = finite_or(self.swell, d.swell).clamp(0.0, 1.0);
        self.choppiness = finite_or(self.choppiness, d.choppiness).clamp(0.0, 5.0);
        self.resolution = self.resolution.clamp(MIN_RESOLUTION, MAX_RESOLUTION).next_power_of_two();
        self.cascades = self.cascades.clamp(1, MAX_CASCADES);
        self.patch_length = finite_or(self.patch_length, d.patch_length).clamp(4.0, 20_000.0);
        self.foam_threshold = finite_or(self.foam_threshold, d.foam_threshold).clamp(-1.0, 2.0);
        self.foam_decay = finite_or(self.foam_decay, d.foam_decay).clamp(0.0, 50.0);
    }

    /// A sanitised copy.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let mut p = self.clone();
        p.sanitize();
        p
    }
}

// ---------------------------------------------------------------------------------------------
// Dispersion
// ---------------------------------------------------------------------------------------------

fn dispersion_f64(k: f64, depth: f64, tension: bool) -> f64 {
    let t = if tension { SURFACE_TENSION_OVER_RHO } else { 0.0 };
    let th = (k * depth).tanh();
    ((G64 * k + t * k * k * k) * th).max(0.0).sqrt()
}

fn dispersion_derivative_f64(k: f64, depth: f64, tension: bool) -> f64 {
    let t = if tension { SURFACE_TENSION_OVER_RHO } else { 0.0 };
    let w = dispersion_f64(k, depth, tension);
    if w <= 1e-12 {
        return (G64 * depth).sqrt();
    }
    let th = (k * depth).tanh();
    let sech2 = 1.0 - th * th;
    ((G64 + 3.0 * t * k * k) * th + (G64 * k + t * k * k * k) * depth * sech2) / (2.0 * w)
}

/// Angular frequency (rad/s) of a wave of wave number `k` (rad/m) in water of `depth` metres:
/// `w^2 = (g k + (sigma/rho) k^3) tanh(k h)`, with the surface-tension term only if asked.
#[must_use]
pub fn dispersion(k: f32, depth: f32, surface_tension: bool) -> f32 {
    if !k.is_finite() || !depth.is_finite() || k <= 0.0 {
        return 0.0;
    }
    dispersion_f64(f64::from(k), f64::from(depth.max(0.01)), surface_tension) as f32
}

/// The group-velocity factor `dw/dk` (m/s) of [`dispersion`], analytically.
#[must_use]
pub fn dispersion_derivative(k: f32, depth: f32, surface_tension: bool) -> f32 {
    if !k.is_finite() || !depth.is_finite() {
        return 0.0;
    }
    dispersion_derivative_f64(f64::from(k.max(0.0)), f64::from(depth.max(0.01)), surface_tension) as f32
}

// ---------------------------------------------------------------------------------------------
// Spectrum
// ---------------------------------------------------------------------------------------------

/// The wave spectrum in `f64`, derived from sanitised parameters.
#[derive(Clone, Debug)]
struct Spectrum {
    wind_dir: f64,
    omega_p: f64,
    alpha: f64,
    gamma: f64,
    swell: f64,
    depth: f64,
    tension: bool,
}

impl Spectrum {
    fn new(p: &OceanParams) -> Self {
        let u = f64::from(p.wind_speed);
        let fully_developed = FULLY_DEVELOPED_FETCH_NUMBER * u * u / G64;
        let fetch = f64::from(p.fetch).clamp(1.0, fully_developed.max(1.0));
        let omega_p = (22.0 * (G64 * G64 / (u * fetch)).cbrt()).clamp(0.05, 20.0);
        let alpha = 0.076 * (u * u / (fetch * G64)).powf(0.22);
        Spectrum {
            wind_dir: f64::from(p.wind_direction).to_radians(),
            omega_p,
            alpha,
            gamma: f64::from(p.gamma),
            swell: f64::from(p.swell),
            depth: f64::from(p.depth),
            tension: p.surface_tension,
        }
    }

    fn omega(&self, k: f64) -> f64 {
        dispersion_f64(k, self.depth, self.tension)
    }

    /// JONSWAP: `alpha g^2 / w^5 exp(-5/4 (wp/w)^4) gamma^r`.
    fn jonswap(&self, w: f64) -> f64 {
        if w.is_nan() || w < 0.1 * self.omega_p {
            return 0.0;
        }
        let wp = self.omega_p;
        let x = wp / w;
        let sigma = if w <= wp { 0.07 } else { 0.09 };
        let r = (-(w - wp) * (w - wp) / (2.0 * sigma * sigma * wp * wp)).exp();
        self.alpha * G64 * G64 / w.powi(5) * (-1.25 * x.powi(4)).exp() * self.gamma.powf(r)
    }

    /// Kitaigorodskii depth function, Thompson and Vincent approximation.
    fn depth_function(&self, w: f64) -> f64 {
        let wh = w * (self.depth / G64).sqrt();
        if wh <= 1.0 {
            0.5 * wh * wh
        } else if wh < 2.0 {
            1.0 - 0.5 * (2.0 - wh) * (2.0 - wh)
        } else {
            1.0
        }
    }

    /// The frequency spectrum, m^2 s.
    fn s_omega(&self, w: f64) -> f64 {
        self.jonswap(w) * self.depth_function(w)
    }

    /// Donelan-Banner spreading parameter as a function of `w / wp`.
    fn beta(&self, w: f64) -> f64 {
        let r = w / self.omega_p;
        if r < 0.95 {
            2.61 * r.powf(1.3)
        } else if r < 1.6 {
            2.28 * r.powf(-1.3)
        } else {
            let eps = -0.4 + 0.8393 * (-0.567 * (r * r).ln()).exp();
            10f64.powf(eps)
        }
    }

    /// The directional spreading function, integrating to one over `theta` in `(-pi, pi]`.
    fn spreading(&self, w: f64, theta: f64) -> f64 {
        let b = (self.beta(w) * (1.0 + 5.0 * self.swell)).clamp(0.01, 60.0);
        let norm = b / (2.0 * (b * PI).tanh());
        let c = (b * wrap_angle(theta)).cosh();
        norm / (c * c)
    }

    /// The spectral density per unit wave-vector area, `S(w, theta) (dw/dk) / k`.
    fn psi(&self, k: f64, theta: f64) -> f64 {
        if k <= 0.0 {
            return 0.0;
        }
        let w = self.omega(k);
        let s = self.s_omega(w);
        if s <= 0.0 {
            return 0.0;
        }
        s * self.spreading(w, theta) * dispersion_derivative_f64(k, self.depth, self.tension) / k
    }

    /// The variance of the whole spectrum, `m0 = integral of S(w) dw`.
    fn m0(&self) -> f64 {
        let lo = 0.1 * self.omega_p;
        let hi = 40.0 * self.omega_p;
        let steps = 4000;
        let dl = (hi / lo).ln() / f64::from(steps);
        let mut sum = 0.0;
        for i in 0..=steps {
            let w = lo * (dl * f64::from(i)).exp();
            let weight = if i == 0 || i == steps { 0.5 } else { 1.0 };
            sum += weight * self.s_omega(w) * w * dl;
        }
        // the tail beyond `hi` is alpha g^2 / (4 w^4)
        sum + self.alpha * G64 * G64 / (4.0 * hi.powi(4))
    }
}

fn wrap_angle(a: f64) -> f64 {
    (a + PI).rem_euclid(TAU) - PI
}

/// The significant wave height `4 sqrt(m0)` (metres) of the analytic spectrum for `params`
/// (sanitised first), integrated over all frequencies: what a tile set that resolved the whole
/// spectrum would realise on average.
#[must_use]
pub fn analytic_significant_wave_height(params: &OceanParams) -> f32 {
    let p = params.sanitized();
    (4.0 * Spectrum::new(&p).m0().max(0.0).sqrt()) as f32
}

// ---------------------------------------------------------------------------------------------
// Cascades
// ---------------------------------------------------------------------------------------------

/// Patch length and wave-number band `[k_lo, k_hi)` of every cascade.
fn cascade_bands(n: usize, count: usize, patch: f64) -> Vec<(f64, f64, f64)> {
    let nyq = |l: f64| PI * n as f64 / l;
    let length = |i: usize| patch / CASCADE_RATIO.powi(i as i32);
    let cut = |i: usize| {
        let l = length(i);
        let lower = (0.5 * nyq(l)).max(0.8 * TAU / length(i + 1));
        lower.min(nyq(l))
    };
    (0..count)
        .map(|i| {
            let k_lo = if i == 0 { 0.0 } else { cut(i - 1) };
            let k_hi = if i + 1 == count { nyq(length(i)) } else { cut(i) };
            (length(i), k_lo, k_hi)
        })
        .collect()
}

/// One resolution level of a cascade's output fields.
#[derive(Clone, Debug)]
struct Level {
    size: usize,
    /// `[height, Dx, Dz, slope_x, slope_z, 1 + dDx/dx, 1 + dDz/dz, dDx/dz]` per texel.
    texels: Vec<[f32; 8]>,
    foam: Vec<f32>,
    /// Mean of `slope_x^2 + slope_z^2` over the level.
    mss: f32,
}

fn make_levels(n: usize) -> Vec<Level> {
    let mut levels = Vec::new();
    let mut s = n;
    loop {
        levels.push(Level { size: s, texels: vec![TEXEL_REST; s * s], foam: vec![0.0; s * s], mss: 0.0 });
        if s / 2 < MIN_MIP_SIZE {
            break;
        }
        s /= 2;
    }
    levels
}

fn level_mss(level: &Level) -> f32 {
    let size = level.size.max(1);
    let rows: Vec<f64> = level.texels.par_chunks(size).map(|row| row.iter().map(|t| f64::from(t[T_SX] * t[T_SX] + t[T_SZ] * t[T_SZ])).sum::<f64>()).collect();
    (rows.iter().sum::<f64>() / (size * size) as f64) as f32
}

/// Average 2 by 2 blocks of each level into the next and measure the slope energy of every level.
fn build_mips(levels: &mut [Level]) {
    for l in 1..levels.len() {
        let (head, tail) = levels.split_at_mut(l);
        let (Some(src), Some(dst)) = (head.get(l - 1), tail.first_mut()) else {
            continue;
        };
        let s = dst.size;
        let ss = src.size;
        dst.texels.par_chunks_mut(s).zip(dst.foam.par_chunks_mut(s)).enumerate().for_each(|(r, (trow, frow))| {
            for x in 0..s {
                let base = 2 * r * ss + 2 * x;
                let mut acc = [0.0f32; 8];
                let mut f = 0.0f32;
                for i in [base, base + 1, base + ss, base + ss + 1] {
                    if let Some(t) = src.texels.get(i) {
                        for (a, v) in acc.iter_mut().zip(t) {
                            *a += *v;
                        }
                    }
                    f += src.foam.get(i).copied().unwrap_or(0.0);
                }
                if let Some(o) = trow.get_mut(x) {
                    *o = acc.map(|v| v * 0.25);
                }
                if let Some(o) = frow.get_mut(x) {
                    *o = f * 0.25;
                }
            }
        });
    }
    for level in levels.iter_mut() {
        level.mss = level_mss(level);
    }
}

/// The complex amplitude of mode `k` at time `t` from `h0(k)` and `h0(-k)`:
/// `h0(k) e^(-iwt) + conj(h0(-k)) e^(+iwt)`.
fn h_tilde(a: Complex, minus_k: Complex, omega: f32, t: f64) -> Complex {
    let phase = (f64::from(omega) * t).rem_euclid(TAU);
    let (s, c) = phase.sin_cos();
    let e = Complex::new(c as f32, -(s as f32));
    a * e + minus_k.conj() * e.conj()
}

/// The four corner indices and bilinear weights of the point at tile fractions `(fx, fz)`.
fn corners(size: usize, fx: f64, fz: f64) -> ([usize; 4], [f32; 4]) {
    let u = fx * size as f64;
    let v = fz * size as f64;
    let (u0, v0) = (u.floor(), v.floor());
    let (tx, tz) = ((u - u0) as f32, (v - v0) as f32);
    let m = size.saturating_sub(1);
    let ix0 = (u0 as usize) & m;
    let iz0 = (v0 as usize) & m;
    let ix1 = (ix0 + 1) & m;
    let iz1 = (iz0 + 1) & m;
    ([iz0 * size + ix0, iz0 * size + ix1, iz1 * size + ix0, iz1 * size + ix1], [(1.0 - tx) * (1.0 - tz), tx * (1.0 - tz), (1.0 - tx) * tz, tx * tz])
}

/// The Jacobian at grid point `(ix, iz)` of a cascade (tile `length`, `n` points, own texel `own`)
/// of the surface made of that cascade and the `coarser` ones.
fn cumulative_jacobian(coarser: &[Cascade], length: f32, n: usize, ix: usize, iz: usize, own: &[f32; 8]) -> f32 {
    let (mut jxx, mut jzz, mut jxz) = (own[T_JXX], own[T_JZZ], own[T_JXZ]);
    let px = ix as f64 / n as f64 * f64::from(length);
    let pz = iz as f64 / n as f64 * f64::from(length);
    for c in coarser {
        let l = f64::from(c.length);
        let (tex, _) = c.eval(0, (px / l).rem_euclid(1.0), (pz / l).rem_euclid(1.0));
        jxx += tex[T_JXX] - 1.0;
        jzz += tex[T_JZZ] - 1.0;
        jxz += tex[T_JXZ];
    }
    jxx * jzz - jxz * jxz
}

/// The position within a periodic tile of `length`, as a fraction in `[0, 1]`.
fn wrap_fraction(coord: f32, length: f32) -> f64 {
    let c = if coord.is_finite() { f64::from(coord) } else { 0.0 };
    (c / f64::from(length)).rem_euclid(1.0)
}

#[derive(Clone, Debug)]
struct Cascade {
    length: f32,
    n: usize,
    /// Wave number of grid index `i` along either axis.
    ktab: Vec<f32>,
    h0: Vec<Complex>,
    omega: Vec<f32>,
    inv_k: Vec<f32>,
    levels: Vec<Level>,
    /// Variance carried by this tile, from the realised amplitudes.
    m0: f64,
    /// Slope variance carried by this tile, from the realised amplitudes.
    mss_spectral: f64,
}

impl Cascade {
    fn new(spec: &Spectrum, n: usize, length: f64, k_lo: f64, k_hi: f64, seed: u64, index: usize) -> Cascade {
        let dk = TAU / length;
        let signed = |i: usize| if i < n / 2 { i as f64 } else { i as f64 - n as f64 };
        let ktab: Vec<f32> = (0..n).map(|i| (signed(i) * dk) as f32).collect();
        let mut h0 = vec![Complex::ZERO; n * n];
        let mut omega = vec![0.0f32; n * n];
        let mut inv_k = vec![0.0f32; n * n];
        h0.par_chunks_mut(n).zip(omega.par_chunks_mut(n)).zip(inv_k.par_chunks_mut(n)).enumerate().for_each(|(iz, ((hrow, orow), irow))| {
            for ix in 0..n {
                // the Nyquist lines have no partner at -k: leave them empty
                if ix == n / 2 || iz == n / 2 {
                    continue;
                }
                let kx = signed(ix) * dk;
                let kz = signed(iz) * dk;
                let k = kx.hypot(kz);
                if k <= 0.0 || k < k_lo || k >= k_hi {
                    continue;
                }
                let theta = wrap_angle(kz.atan2(kx) - spec.wind_dir);
                let psi = spec.psi(k, theta);
                if !psi.is_finite() || psi <= 0.0 {
                    continue;
                }
                let scale = psi.sqrt() * dk * 0.5;
                let (a, b) = Rng::from_parts(seed, &[index as u64, ix as u64, iz as u64]).gaussian_pair();
                if let (Some(h), Some(o), Some(ik)) = (hrow.get_mut(ix), orow.get_mut(ix), irow.get_mut(ix)) {
                    *h = Complex::new((a * scale) as f32, (b * scale) as f32);
                    *o = spec.omega(k) as f32;
                    *ik = (1.0 / k) as f32;
                }
            }
        });
        // sequential sums keep the totals independent of the thread count
        let m0 = 2.0 * h0.iter().map(|c| f64::from(c.norm_sqr())).sum::<f64>();
        let mut mss = 0.0f64;
        for (iz, row) in h0.chunks(n).enumerate() {
            let kz = f64::from(ktab.get(iz).copied().unwrap_or(0.0));
            for (ix, c) in row.iter().enumerate() {
                let kx = f64::from(ktab.get(ix).copied().unwrap_or(0.0));
                mss += (kx * kx + kz * kz) * f64::from(c.norm_sqr());
            }
        }
        Cascade { length: length as f32, n, ktab, h0, omega, inv_k, levels: make_levels(n), m0, mss_spectral: 2.0 * mss }
    }

    /// Advance to time `t`: build the eight spectra, transform four packed arrays, write the
    /// fields, update the foam and rebuild the mip chain.
    fn synthesize(
        &mut self,
        plan: &FftPlan,
        work: &mut Workspace,
        coarser: &[Cascade],
        t: f64,
        lambda: f32,
        foam_threshold: f32,
        foam_keep: f32,
    ) -> Result<(), FftError> {
        let n = self.n;
        let (h0, omega, inv_k, ktab) = (&self.h0, &self.omega, &self.inv_k, &self.ktab);
        let Workspace { z0, z1, z2, z3, scratch } = work;
        z0.par_chunks_mut(n).zip(z1.par_chunks_mut(n)).zip(z2.par_chunks_mut(n)).zip(z3.par_chunks_mut(n)).enumerate().for_each(
            |(iz, (((r0, r1), r2), r3))| {
                let kz = ktab.get(iz).copied().unwrap_or(0.0);
                let jz = (n - iz) % n;
                for (ix, (((o0, o1), o2), o3)) in r0.iter_mut().zip(r1.iter_mut()).zip(r2.iter_mut()).zip(r3.iter_mut()).enumerate() {
                    let i = iz * n + ix;
                    let j = jz * n + (n - ix) % n;
                    let a = h0.get(i).copied().unwrap_or(Complex::ZERO);
                    let m = h0.get(j).copied().unwrap_or(Complex::ZERO);
                    let w = omega.get(i).copied().unwrap_or(0.0);
                    let ik = inv_k.get(i).copied().unwrap_or(0.0);
                    let kx = ktab.get(ix).copied().unwrap_or(0.0);
                    let h = h_tilde(a, m, w, t);
                    let ih = h.mul_i();
                    let (kxh, kzh) = (kx * ik, kz * ik);
                    // spectra of the eight real fields, each Hermitian
                    let dx = ih.scale(kxh);
                    let dz = ih.scale(kzh);
                    let sx = ih.scale(kx);
                    let sz = ih.scale(kz);
                    let dxx = h.scale(-kx * kxh);
                    let dzz = h.scale(-kz * kzh);
                    let dxz = h.scale(-kx * kzh);
                    // two real fields per complex transform: A + iB
                    *o0 = h + dx.mul_i();
                    *o1 = dz + sx.mul_i();
                    *o2 = sz + dxx.mul_i();
                    *o3 = dzz + dxz.mul_i();
                }
            },
        );
        for z in [&mut *z0, &mut *z1, &mut *z2, &mut *z3] {
            plan.transform_2d(z, scratch, Direction::Inverse)?;
        }
        let Some(level) = self.levels.first_mut() else {
            return Ok(());
        };
        let (z0, z1, z2, z3) = (&*z0, &*z1, &*z2, &*z3);
        level.texels.par_chunks_mut(n).zip(z0.par_chunks(n)).zip(z1.par_chunks(n)).zip(z2.par_chunks(n)).zip(z3.par_chunks(n)).for_each(
            |((((trow, a), b), c), d)| {
                for (ix, tex) in trow.iter_mut().enumerate() {
                    if let (Some(a), Some(b), Some(c), Some(d)) = (a.get(ix), b.get(ix), c.get(ix), d.get(ix)) {
                        *tex = [a.re, lambda * a.im, lambda * b.re, b.im, c.re, 1.0 + lambda * c.im, 1.0 + lambda * d.re, lambda * d.im];
                    }
                }
            },
        );
        // foam grows where the surface made of this cascade and all coarser ones folds: a ripple
        // cascade alone compresses everywhere, but a crest is steep only with the long waves under it
        let length = self.length;
        level.foam.par_chunks_mut(n).zip(level.texels.par_chunks(n)).enumerate().for_each(|(iz, (frow, trow))| {
            for (ix, (f, tex)) in frow.iter_mut().zip(trow).enumerate() {
                let j = cumulative_jacobian(coarser, length, n, ix, iz, tex);
                let source = ((foam_threshold - j) * FOAM_GAIN).clamp(0.0, 1.0);
                *f = (*f * foam_keep).max(source);
            }
        });
        build_mips(&mut self.levels);
        Ok(())
    }

    /// Bilinear fields and foam at tile fractions `(fx, fz)` of one level.
    fn eval(&self, level: usize, fx: f64, fz: f64) -> ([f32; 8], f32) {
        let Some(l) = self.levels.get(level) else {
            return (TEXEL_REST, 0.0);
        };
        let (idx, w) = corners(l.size, fx, fz);
        let mut acc = [0.0f32; 8];
        let mut foam = 0.0f32;
        for (i, wt) in idx.iter().zip(w) {
            if let Some(t) = l.texels.get(*i) {
                for (a, v) in acc.iter_mut().zip(t) {
                    *a += *v * wt;
                }
            }
            foam += l.foam.get(*i).copied().unwrap_or(0.0) * wt;
        }
        (acc, foam)
    }

    /// Trilinear fields and foam from the mip level matching `footprint` metres, and the slope
    /// variance the filtering removed.
    fn eval_filtered(&self, footprint: f32, fx: f64, fz: f64) -> ([f32; 8], f32, f32) {
        let last = self.levels.len().saturating_sub(1);
        let texel = self.length / self.n as f32;
        let lod = (footprint / texel).max(1.0).log2().min(last as f32);
        let lo = lod.floor() as usize;
        let hi = (lo + 1).min(last);
        let t = lod - lo as f32;
        let (a, fa) = self.eval(lo, fx, fz);
        let (b, fb) = self.eval(hi, fx, fz);
        let mut out = [0.0f32; 8];
        for (o, (x, y)) in out.iter_mut().zip(a.iter().zip(&b)) {
            *o = x + (y - x) * t;
        }
        let mss = |l: usize| self.levels.get(l).map_or(0.0, |lv| lv.mss);
        let here = mss(lo) + (mss(hi) - mss(lo)) * t;
        (out, fa + (fb - fa) * t, (mss(0) - here).max(0.0))
    }
}

#[derive(Clone, Debug)]
struct Workspace {
    z0: Vec<Complex>,
    z1: Vec<Complex>,
    z2: Vec<Complex>,
    z3: Vec<Complex>,
    scratch: Vec<Complex>,
}

// ---------------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------------

/// The surface at one horizontal position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfacePoint {
    /// Displacement of the water that rests at this position: `x` and `z` move horizontally by
    /// the choppy displacement, `y` is the height above mean sea level.
    pub displacement: Vec3,
    /// Unit normal of the displaced surface (`y` up).
    pub normal: Vec3,
    /// Jacobian of the horizontal displacement map, 1 for flat water, below 0 where the surface
    /// folds over itself.
    pub jacobian: f32,
    /// Foam coverage, 0 to 1.
    pub foam: f32,
}

/// A filtered surface sample, for shading at a given pixel footprint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilteredSample {
    /// The surface with the detail finer than the footprint averaged away.
    pub point: SurfacePoint,
    /// Variance of the slope the averaging removed (add it to a microfacet roughness: for an
    /// isotropic GGX or Beckmann lobe `alpha^2` equals this mean-square slope).
    pub roughness_variance: f32,
}

/// A displaced grid of the ocean, ready to upload.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OceanMesh {
    /// Vertex positions, metres.
    pub positions: Vec<Vec3>,
    /// Unit vertex normals.
    pub normals: Vec<Vec3>,
    /// Texture coordinates covering the grid, 0 to 1.
    pub uvs: Vec<Vec2>,
    /// Foam coverage per vertex.
    pub foam: Vec<f32>,
    /// Triangle list, counter-clockwise seen from above.
    pub indices: Vec<u32>,
}

fn surface_normal(sx: f32, sz: f32, jxx: f32, jzz: f32, jxz: f32) -> Vec3 {
    // slopes with respect to the displaced coordinates: J^-1 grad(eta)
    let det = (jxx * jzz - jxz * jxz).max(0.2);
    let gx = (jzz * sx - jxz * sz) / det;
    let gz = (jxx * sz - jxz * sx) / det;
    Vec3::new(-gx, 1.0, -gz).try_normalize().unwrap_or(Vec3::Y)
}

/// The vertices per side [`Ocean::mesh`] builds for a requested resolution.
#[must_use]
pub fn mesh_resolution(requested: u32) -> usize {
    let side = (MAX_MESH_VERTICES as f64).sqrt() as usize;
    (requested as usize).clamp(2, side)
}

// ---------------------------------------------------------------------------------------------
// The ocean
// ---------------------------------------------------------------------------------------------

/// A spectral ocean: build it once, then [`Ocean::update`] it to a time and sample or mesh it.
#[derive(Clone)]
pub struct Ocean {
    params: OceanParams,
    seed: u64,
    plan: FftPlan,
    cascades: Vec<Cascade>,
    work: Workspace,
    time: f64,
    has_time: bool,
    hs: f32,
}

impl std::fmt::Debug for Ocean {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ocean")
            .field("params", &self.params)
            .field("seed", &self.seed)
            .field("time", &self.time)
            .field("significant_wave_height", &self.hs)
            .finish_non_exhaustive()
    }
}

impl Ocean {
    /// Build an ocean from `params` (sanitised) and `seed`, already updated to time 0. The same
    /// parameters and seed always give the same sea.
    pub fn new(params: OceanParams, seed: u64) -> Result<Ocean, OceanError> {
        let params = params.sanitized();
        let n = params.resolution as usize;
        let count = params.cascades as usize;
        let points = n * n * count;
        if points > MAX_TOTAL_POINTS {
            return Err(OceanError::TooLarge { points, limit: MAX_TOTAL_POINTS });
        }
        let plan = FftPlan::new(n)?;
        let spec = Spectrum::new(&params);
        let cascades: Vec<Cascade> = cascade_bands(n, count, f64::from(params.patch_length))
            .into_iter()
            .enumerate()
            .map(|(i, (length, k_lo, k_hi))| Cascade::new(&spec, n, length, k_lo, k_hi, seed, i))
            .collect();
        let m0: f64 = cascades.iter().map(|c| c.m0).sum();
        let make = || vec![Complex::ZERO; n * n];
        let mut ocean = Ocean {
            params,
            seed,
            plan,
            cascades,
            work: Workspace { z0: make(), z1: make(), z2: make(), z3: make(), scratch: make() },
            time: 0.0,
            has_time: false,
            hs: (4.0 * m0.sqrt()) as f32,
        };
        ocean.try_update(0.0)?;
        Ok(ocean)
    }

    /// The sanitised parameters in use.
    #[must_use]
    pub fn params(&self) -> &OceanParams {
        &self.params
    }

    /// The seed the sea was drawn with.
    #[must_use]
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The time of the last [`Ocean::update`], seconds.
    #[must_use]
    pub fn time(&self) -> f64 {
        self.time
    }

    /// Number of cascades.
    #[must_use]
    pub fn cascade_count(&self) -> usize {
        self.cascades.len()
    }

    /// Side of cascade `index`'s tile, metres.
    #[must_use]
    pub fn cascade_length(&self, index: usize) -> Option<f32> {
        self.cascades.get(index).map(|c| c.length)
    }

    /// Grid points per side of each tile.
    #[must_use]
    pub fn resolution(&self) -> usize {
        self.params.resolution as usize
    }

    /// Significant wave height `4 sqrt(m0)` of the realised amplitudes of all cascades, metres.
    #[must_use]
    pub fn significant_wave_height(&self) -> f32 {
        self.hs
    }

    /// Mean-square slope of the realised amplitudes of all cascades.
    #[must_use]
    pub fn mean_square_slope(&self) -> f32 {
        self.cascades.iter().map(|c| c.mss_spectral).sum::<f64>() as f32
    }

    /// The heights of cascade `index` at the last update, row-major (`z` rows of `x` values).
    #[must_use]
    pub fn cascade_heights(&self, index: usize) -> Vec<f32> {
        self.field(index, T_H)
    }

    /// The Jacobian of cascade `index` alone at the last update, row-major.
    #[must_use]
    pub fn cascade_jacobians(&self, index: usize) -> Vec<f32> {
        self.cascades
            .get(index)
            .and_then(|c| c.levels.first())
            .map(|l| l.texels.iter().map(|t| t[T_JXX] * t[T_JZZ] - t[T_JXZ] * t[T_JXZ]).collect())
            .unwrap_or_default()
    }

    /// The Jacobian of the surface made of cascades `0..=index` at the grid points of cascade
    /// `index` at the last update, row-major: the quantity its foam is generated from.
    #[must_use]
    pub fn cascade_foam_jacobians(&self, index: usize) -> Vec<f32> {
        let (Some(c), Some(coarser)) = (self.cascades.get(index), self.cascades.get(..index)) else {
            return Vec::new();
        };
        let Some(level) = c.levels.first() else {
            return Vec::new();
        };
        let n = c.n;
        (0..n * n).map(|i| level.texels.get(i).map_or(1.0, |t| cumulative_jacobian(coarser, c.length, n, i % n, i / n, t))).collect()
    }

    /// The foam of cascade `index` at the last update, row-major.
    #[must_use]
    pub fn cascade_foam(&self, index: usize) -> Vec<f32> {
        self.cascades.get(index).and_then(|c| c.levels.first()).map(|l| l.foam.clone()).unwrap_or_default()
    }

    fn field(&self, index: usize, channel: usize) -> Vec<f32> {
        self.cascades
            .get(index)
            .and_then(|c| c.levels.first())
            .map(|l| l.texels.iter().map(|t| t.get(channel).copied().unwrap_or(0.0)).collect())
            .unwrap_or_default()
    }

    /// Advance the sea to `time_seconds`. Foam grows where a cascade's Jacobian is below
    /// `foam_threshold` and decays by `exp(-foam_decay dt)` over the gap since the previous call
    /// (no decay when time does not advance), so the result depends on the sequence of times.
    /// A non-finite time is ignored.
    pub fn update(&mut self, time_seconds: f64) {
        if let Err(e) = self.try_update(time_seconds) {
            log::warn!("ocean update failed: {e}");
        }
    }

    fn try_update(&mut self, time_seconds: f64) -> Result<(), OceanError> {
        if !time_seconds.is_finite() {
            return Ok(());
        }
        let t = time_seconds.clamp(-MAX_TIME, MAX_TIME);
        let dt = if self.has_time { (t - self.time).clamp(0.0, MAX_FOAM_DT) } else { 0.0 };
        let keep = (-f64::from(self.params.foam_decay) * dt).exp() as f32;
        for i in 0..self.cascades.len() {
            let (done, rest) = self.cascades.split_at_mut(i);
            if let Some(c) = rest.first_mut() {
                c.synthesize(&self.plan, &mut self.work, done, t, self.params.choppiness, self.params.foam_threshold, keep)?;
            }
        }
        self.time = t;
        self.has_time = true;
        Ok(())
    }

    /// Sum the cascades at `(x, z)`; with a footprint, from the matching mip levels.
    fn gather(&self, x: f32, z: f32, footprint: Option<f32>) -> FilteredSample {
        let mut acc = TEXEL_REST;
        let mut clear = 1.0f32;
        let mut lost = 0.0f32;
        for c in &self.cascades {
            let (fx, fz) = (wrap_fraction(x, c.length), wrap_fraction(z, c.length));
            let (tex, foam) = match footprint {
                None => c.eval(0, fx, fz),
                Some(fp) => {
                    let (tex, foam, l) = c.eval_filtered(fp, fx, fz);
                    lost += l;
                    (tex, foam)
                }
            };
            for (k, (a, v)) in acc.iter_mut().zip(&tex).enumerate() {
                // the Jacobian entries rest at 1 in every cascade
                *a += if k == T_JXX || k == T_JZZ { *v - 1.0 } else { *v };
            }
            clear *= 1.0 - foam.clamp(0.0, 1.0);
        }
        let [h, dx, dz, sx, sz, jxx, jzz, jxz] = acc;
        FilteredSample {
            point: SurfacePoint {
                displacement: Vec3::new(dx, h, dz),
                normal: surface_normal(sx, sz, jxx, jzz, jxz),
                jacobian: jxx * jzz - jxz * jxz,
                foam: 1.0 - clear,
            },
            roughness_variance: lost,
        }
    }

    /// The surface at rest position `(x, z)` (bilinear, periodic in every tile). Non-finite
    /// coordinates are treated as 0.
    #[must_use]
    pub fn sample(&self, x: f32, z: f32) -> SurfacePoint {
        self.gather(x, z, None).point
    }

    /// Like [`Ocean::sample`], but with the detail finer than `footprint` metres (the size of a
    /// pixel or vertex cell at this position) averaged away through a mip chain, so distant water
    /// does not alias; `roughness_variance` returns the slope variance that was removed.
    #[must_use]
    pub fn sample_filtered(&self, x: f32, z: f32, footprint: f32) -> FilteredSample {
        let fp = if footprint.is_finite() { footprint.max(0.0) } else { 0.0 };
        self.gather(x, z, Some(fp))
    }

    /// The displacement `(dx, height, dz)` at rest position `(x, z)`: cheaper than [`Ocean::sample`].
    #[must_use]
    pub fn displacement_at(&self, x: f32, z: f32) -> Vec3 {
        let mut acc = Vec3::ZERO;
        for c in &self.cascades {
            let (fx, fz) = (wrap_fraction(x, c.length), wrap_fraction(z, c.length));
            let Some(l) = c.levels.first() else { continue };
            let (idx, w) = corners(l.size, fx, fz);
            for (i, wt) in idx.iter().zip(w) {
                if let Some(t) = l.texels.get(*i) {
                    acc += Vec3::new(t[T_DX], t[T_H], t[T_DZ]) * wt;
                }
            }
        }
        acc
    }

    /// The height at rest position `(x, z)`, ignoring the horizontal displacement.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.displacement_at(x, z).y
    }

    /// A displaced grid of `resolution` by `resolution` vertices (2 to 2 000, so at most
    /// [`MAX_MESH_VERTICES`]) covering `extent_metres` around the origin. Normals come from the
    /// summed slopes corrected for the horizontal displacement.
    #[must_use]
    pub fn mesh(&self, extent_metres: f32, resolution: u32) -> OceanMesh {
        self.mesh_at(Vec2::ZERO, extent_metres, resolution)
    }

    /// Like [`Ocean::mesh`], centred on `center` (x, z).
    #[must_use]
    pub fn mesh_at(&self, center: Vec2, extent_metres: f32, resolution: u32) -> OceanMesh {
        let res = mesh_resolution(resolution);
        let extent = if extent_metres.is_finite() { extent_metres.clamp(0.01, 1.0e6) } else { 100.0 };
        let center = if center.is_finite() { center } else { Vec2::ZERO };
        let verts: Vec<(Vec3, Vec3, f32)> = (0..res * res)
            .into_par_iter()
            .map(|idx| {
                let (i, j) = (idx % res, idx / res);
                let u = i as f32 / (res - 1) as f32;
                let v = j as f32 / (res - 1) as f32;
                let x = center.x + (u - 0.5) * extent;
                let z = center.y + (v - 0.5) * extent;
                let s = self.sample(x, z);
                (Vec3::new(x + s.displacement.x, s.displacement.y, z + s.displacement.z), s.normal, s.foam)
            })
            .collect();
        let mut mesh = OceanMesh {
            positions: Vec::with_capacity(verts.len()),
            normals: Vec::with_capacity(verts.len()),
            uvs: Vec::with_capacity(verts.len()),
            foam: Vec::with_capacity(verts.len()),
            indices: Vec::with_capacity((res - 1) * (res - 1) * 6),
        };
        for (idx, (p, n, f)) in verts.into_iter().enumerate() {
            let (i, j) = (idx % res, idx / res);
            mesh.positions.push(p);
            mesh.normals.push(n);
            mesh.uvs.push(Vec2::new(i as f32 / (res - 1) as f32, j as f32 / (res - 1) as f32));
            mesh.foam.push(f);
        }
        for j in 0..res - 1 {
            for i in 0..res - 1 {
                let a = (j * res + i) as u32;
                let b = a + res as u32;
                mesh.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn small(wind: f32, fetch: f32, patch: f32) -> OceanParams {
        OceanParams { wind_speed: wind, fetch, patch_length: patch, resolution: 128, cascades: 1, surface_tension: false, ..OceanParams::breeze() }
    }

    #[test]
    fn dispersion_limits() {
        // deep water: w^2 = g k
        let w = dispersion(0.1, 10_000.0, false);
        assert!((w * w - GRAVITY * 0.1).abs() < 1e-4 * GRAVITY * 0.1);
        // shallow water: w = k sqrt(g h)
        let w = dispersion(1e-3, 1.0, false);
        assert!((w - 1e-3 * GRAVITY.sqrt()).abs() < 1e-3 * w);
        // surface tension speeds short waves up
        assert!(dispersion(300.0, 100.0, true) > 1.2 * dispersion(300.0, 100.0, false));
        assert_eq!(dispersion(f32::NAN, 1.0, true), 0.0);
        assert_eq!(dispersion(-1.0, 1.0, true), 0.0);
    }

    #[test]
    fn dispersion_derivative_matches_finite_difference() {
        for &depth in &[2.0f32, 20.0, 5000.0] {
            for &tension in &[false, true] {
                for &k in &[0.01f32, 0.2, 3.0, 60.0] {
                    let h = k * 1e-3;
                    let fd = (f64::from(dispersion(k + h, depth, tension)) - f64::from(dispersion(k - h, depth, tension))) / f64::from(2.0 * h);
                    let an = f64::from(dispersion_derivative(k, depth, tension));
                    assert!((fd - an).abs() < 2e-2 * an.abs(), "k={k} depth={depth} fd={fd} an={an}");
                }
            }
        }
    }

    #[test]
    fn spreading_integrates_to_one() {
        let spec = Spectrum::new(&OceanParams::gale());
        for ratio in [0.5, 1.0, 1.3, 2.0, 5.0] {
            let w = spec.omega_p * ratio;
            let steps = 20_000;
            let sum: f64 = (0..steps).map(|i| spec.spreading(w, -PI + TAU * (f64::from(i) + 0.5) / f64::from(steps))).sum();
            assert!((sum * TAU / f64::from(steps) - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn tma_depth_function_is_continuous() {
        let spec = Spectrum::new(&OceanParams { depth: 10.0, ..OceanParams::breeze() });
        let at = |wh: f64| spec.depth_function(wh / (spec.depth / G64).sqrt());
        assert!((at(1.0) - 0.5).abs() < 1e-9);
        assert!((at(2.0) - 1.0).abs() < 1e-9);
        assert!((at(0.999_999) - at(1.000_001)).abs() < 1e-5);
    }

    #[test]
    fn realised_wave_height_matches_the_spectrum() {
        for (wind, fetch, patch, res) in [(10.0, 100_000.0, 1000.0, 128), (5.0, 20_000.0, 300.0, 256), (15.0, 200_000.0, 2000.0, 128)] {
            let p = OceanParams { resolution: res, ..small(wind, fetch, patch) };
            let analytic = analytic_significant_wave_height(&p);
            let mean: f32 = (0..4u64).map(|seed| Ocean::new(p.clone(), seed).map(|o| o.significant_wave_height()).unwrap_or(0.0)).sum::<f32>() / 4.0;
            assert!(((mean - analytic) / analytic).abs() < 0.15, "U={wind} F={fetch}: realised {mean}, analytic {analytic}");
        }
    }

    #[test]
    fn wave_heights_are_physical() {
        // a 10 m/s wind over 100 km of fetch, and over a fully developed fetch
        let fetch_limited = analytic_significant_wave_height(&small(10.0, 100_000.0, 1000.0));
        assert!((1.4..2.6).contains(&fetch_limited), "{fetch_limited}");
        let developed = analytic_significant_wave_height(&small(10.0, 5.0e6, 1000.0));
        assert!((1.8..3.3).contains(&developed), "{developed}");
        assert!(developed > fetch_limited);
        // more wind, more sea
        let storm = analytic_significant_wave_height(&OceanParams::storm());
        let gale = analytic_significant_wave_height(&OceanParams::gale());
        let calm = analytic_significant_wave_height(&OceanParams::calm());
        assert!(storm > gale && gale > calm);
        assert!(calm < 0.6 && storm > 6.0, "calm {calm}, storm {storm}");
        // shallow water lowers the waves
        let shallow = analytic_significant_wave_height(&OceanParams { depth: 3.0, ..small(10.0, 100_000.0, 1000.0) });
        assert!(shallow < 0.7 * fetch_limited);
    }

    #[test]
    fn height_variance_matches_the_wave_height() {
        let o = Ocean::new(small(10.0, 100_000.0, 1000.0), 5).unwrap();
        let h = o.cascade_heights(0);
        let n = h.len() as f64;
        let mean = h.iter().map(|v| f64::from(*v)).sum::<f64>() / n;
        let var = h.iter().map(|v| (f64::from(*v) - mean).powi(2)).sum::<f64>() / n;
        let hs = 4.0 * var.sqrt();
        let ratio = hs / f64::from(o.significant_wave_height());
        assert!((0.6..1.4).contains(&ratio), "ratio {ratio}");
        assert!(mean.abs() < 1e-3 * hs + 1e-4, "mean {mean}");
    }

    /// Inverse transform of one field's spectrum, computed directly from `h_tilde`.
    fn direct_field(o: &Ocean, t: f64, weight: impl Fn(f32, f32, f32) -> Complex) -> Vec<Complex> {
        let c = &o.cascades[0];
        let n = c.n;
        let mut z = vec![Complex::ZERO; n * n];
        for iz in 0..n {
            for ix in 0..n {
                let i = iz * n + ix;
                let j = ((n - iz) % n) * n + (n - ix) % n;
                let h = h_tilde(c.h0[i], c.h0[j], c.omega[i], t);
                z[i] = h * weight(c.ktab[ix], c.ktab[iz], c.inv_k[i]);
            }
        }
        let mut scratch = vec![Complex::ZERO; n * n];
        o.plan.transform_2d(&mut z, &mut scratch, Direction::Inverse).unwrap();
        z
    }

    #[test]
    fn fields_are_real_and_match_the_packed_transform() {
        let mut o = Ocean::new(OceanParams { resolution: 64, ..small(12.0, 80_000.0, 300.0) }, 11).unwrap();
        o.update(3.7);
        let height = direct_field(&o, 3.7, |_, _, _| Complex::ONE);
        let peak = height.iter().map(|c| c.re.abs()).fold(0.0, f32::max);
        let residue = height.iter().map(|c| c.im.abs()).fold(0.0, f32::max);
        assert!(peak > 0.1, "peak {peak}");
        assert!(residue < 1e-4 * peak, "imaginary residue {residue} against {peak}");
        let packed = o.cascade_heights(0);
        for (p, d) in packed.iter().zip(&height) {
            assert!((p - d.re).abs() < 1e-3 * peak);
        }
        // slope along x: i kx h
        let slope = direct_field(&o, 3.7, |kx, _, _| Complex::new(0.0, kx));
        let s_peak = slope.iter().map(|c| c.re.abs()).fold(0.0, f32::max);
        let s_residue = slope.iter().map(|c| c.im.abs()).fold(0.0, f32::max);
        assert!(s_residue < 1e-4 * s_peak);
        let l = &o.cascades[0].levels[0];
        for (t, d) in l.texels.iter().zip(&slope) {
            assert!((t[T_SX] - d.re).abs() < 1e-3 * s_peak);
        }
        // displacement along x: i kx/|k| h, scaled by the choppiness
        let lambda = o.params().choppiness;
        let disp = direct_field(&o, 3.7, |kx, _, ik| Complex::new(0.0, kx * ik));
        let d_peak = disp.iter().map(|c| c.re.abs()).fold(0.0, f32::max);
        for (t, d) in l.texels.iter().zip(&disp) {
            assert!((t[T_DX] - lambda * d.re).abs() < 1e-3 * lambda * d_peak + 1e-6);
        }
    }

    #[test]
    fn surface_is_periodic() {
        let mut o = Ocean::new(OceanParams { resolution: 64, ..small(10.0, 100_000.0, 400.0) }, 2).unwrap();
        o.update(1.25);
        let l = o.cascade_length(0).unwrap();
        for &(x, z) in &[(3.3f32, -7.1f32), (120.0, 55.5), (-250.0, 399.0)] {
            let a = o.sample(x, z);
            let b = o.sample(x + l, z - 2.0 * l);
            assert!((a.displacement - b.displacement).length() < 1e-3, "{a:?} {b:?}");
            assert!((a.normal - b.normal).length() < 1e-3);
        }
        // at a grid point the sample is the stored texel
        let h = o.cascade_heights(0);
        let n = o.resolution();
        let dx = l / n as f32;
        let s = o.sample(5.0 * dx, 9.0 * dx);
        assert!((s.displacement.y - h[9 * n + 5]).abs() < 1e-3);
    }

    #[test]
    fn waves_travel_downwind() {
        for &dir in &[0.0f32, 90.0, 215.0] {
            let p = OceanParams { wind_direction: dir, ..small(10.0, 100_000.0, 500.0) };
            let mut o = Ocean::new(p, 3).unwrap();
            let n = o.resolution();
            let h0 = o.cascade_heights(0);
            o.update(1.0);
            let h1 = o.cascade_heights(0);
            // cross-correlate along the axis closest to the wind
            let (step_x, step_z) = if dir == 90.0 { (0usize, 1usize) } else { (1, 0) };
            let sign: i64 = if dir == 215.0 { -1 } else { 1 };
            let mut best = (f64::MIN, 0i64);
            for lag in -10i64..=10 {
                let shift = lag * sign;
                let mut sum = 0.0f64;
                for z in 0..n {
                    for x in 0..n {
                        let xs = (x as i64 + step_x as i64 * shift).rem_euclid(n as i64) as usize;
                        let zs = (z as i64 + step_z as i64 * shift).rem_euclid(n as i64) as usize;
                        sum += f64::from(h0[z * n + x]) * f64::from(h1[zs * n + xs]);
                    }
                }
                if sum > best.0 {
                    best = (sum, lag);
                }
            }
            assert!(best.1 > 0, "wind {dir}: best lag {} (waves must move downwind)", best.1);
        }
    }

    #[test]
    fn more_choppiness_folds_more() {
        let fold_fraction = |lambda: f32| {
            let p = OceanParams { choppiness: lambda, ..small(20.0, 200_000.0, 400.0) };
            let o = Ocean::new(p, 8).unwrap();
            let j = o.cascade_jacobians(0);
            j.iter().filter(|v| **v < 0.0).count() as f32 / j.len() as f32
        };
        let none = fold_fraction(0.0);
        let some = fold_fraction(0.5);
        let lots = fold_fraction(5.0);
        assert_eq!(none, 0.0);
        assert!(lots > some && lots > 0.0, "{none} {some} {lots}");
    }

    #[test]
    fn foam_decays_exponentially() {
        let p = OceanParams { choppiness: 0.0, foam_threshold: -1.0, foam_decay: 1.0, ..small(8.0, 50_000.0, 300.0) };
        let mut o = Ocean::new(p, 4).unwrap();
        assert!(o.cascade_foam(0).iter().all(|f| *f == 0.0));
        o.cascades[0].levels[0].foam.fill(1.0);
        o.update(0.0);
        assert!(o.cascade_foam(0).iter().all(|f| (*f - 1.0).abs() < 1e-6), "no time passed, no decay");
        o.update(1.0);
        let expect = (-1.0f32).exp();
        assert!(o.cascade_foam(0).iter().all(|f| (*f - expect).abs() < 1e-4));
        o.update(0.5);
        assert!(o.cascade_foam(0).iter().all(|f| (*f - expect).abs() < 1e-4), "going back does not decay");
        let sampled = o.sample(10.0, 10.0).foam;
        assert!((sampled - expect).abs() < 1e-3);
    }

    #[test]
    fn rough_seas_make_foam() {
        let mut o = Ocean::new(OceanParams { choppiness: 4.0, foam_threshold: 0.6, ..small(20.0, 200_000.0, 400.0) }, 9).unwrap();
        o.update(2.0);
        assert!(o.cascade_foam(0).iter().any(|f| *f > 0.5));
    }

    #[test]
    fn deterministic_for_equal_seeds() {
        let p = OceanParams { resolution: 64, cascades: 3, ..OceanParams::gale() };
        let run = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(|| {
                let mut o = Ocean::new(p.clone(), 77).unwrap();
                for t in [0.5, 1.0, 1.7] {
                    o.update(t);
                }
                let bits: Vec<u32> = (0..3).flat_map(|c| o.cascade_heights(c).into_iter().chain(o.cascade_foam(c))).map(f32::to_bits).collect();
                (bits, o.significant_wave_height().to_bits())
            })
        };
        let a = run(1);
        assert_eq!(a, run(1));
        assert_eq!(a, run(4), "result must not depend on the thread count");
        let other = Ocean::new(p, 78).unwrap();
        assert_ne!(a.1, other.significant_wave_height().to_bits());
    }

    #[test]
    fn cascades_have_disjoint_bands_and_lengths() {
        let bands = cascade_bands(256, 4, 800.0);
        assert_eq!(bands.len(), 4);
        for pair in bands.windows(2) {
            assert!((pair[0].2 - pair[1].1).abs() < 1e-9, "bands must touch without overlap");
            assert!(pair[1].0 < pair[0].0);
            assert!(((pair[0].0 / pair[1].0) - CASCADE_RATIO).abs() < 1e-9);
        }
        assert_eq!(bands[0].1, 0.0);
        // four cascades add detail but keep the same swell energy
        let one = Ocean::new(OceanParams { cascades: 1, ..OceanParams::gale() }, 1).unwrap();
        let four = Ocean::new(OceanParams { cascades: 4, ..OceanParams::gale() }, 1).unwrap();
        assert!(four.mean_square_slope() > one.mean_square_slope());
        let ratio = four.significant_wave_height() / one.significant_wave_height();
        assert!((0.9..1.1).contains(&ratio), "{ratio}");
    }

    #[test]
    fn filtered_samples_lose_detail_not_the_swell() {
        let mut o = Ocean::new(OceanParams { resolution: 128, ..OceanParams::gale() }, 6).unwrap();
        o.update(4.0);
        let sharp = o.sample_filtered(30.0, 40.0, 0.0);
        assert_eq!(sharp.roughness_variance, 0.0);
        assert_eq!(sharp.point, o.sample(30.0, 40.0));
        let far = o.sample_filtered(30.0, 40.0, 40.0);
        assert!(far.roughness_variance > 0.0);
        assert!(far.point.normal.y > 0.0 && (far.point.normal.length() - 1.0).abs() < 1e-3);
        assert!((far.point.displacement.y - sharp.point.displacement.y).abs() < 3.0);
        assert!(!o.sample_filtered(f32::NAN, f32::INFINITY, f32::NAN).point.normal.is_nan());
    }

    #[test]
    fn mesh_is_valid() {
        let mut o = Ocean::new(OceanParams { resolution: 64, cascades: 2, choppiness: 0.0, ..OceanParams::breeze() }, 1).unwrap();
        o.update(2.0);
        let m = o.mesh(120.0, 33);
        let count = 33 * 33;
        assert_eq!(m.positions.len(), count);
        assert_eq!(m.normals.len(), count);
        assert_eq!(m.uvs.len(), count);
        assert_eq!(m.foam.len(), count);
        assert_eq!(m.indices.len(), 32 * 32 * 6);
        assert!(m.indices.iter().all(|i| (*i as usize) < count));
        for n in &m.normals {
            assert!((n.length() - 1.0).abs() < 1e-3 && n.y > 0.0, "{n:?}");
        }
        assert!(m.foam.iter().all(|f| (0.0..=1.0).contains(f)));
        // triangles face up
        let tri_up = m.indices.chunks(3).all(|t| {
            let p = |i: usize| m.positions[t[i] as usize];
            (p(1) - p(0)).cross(p(2) - p(0)).y > 0.0
        });
        assert!(tri_up);
        assert_eq!(mesh_resolution(0), 2);
        assert_eq!(mesh_resolution(u32::MAX), 2000);
        assert!(mesh_resolution(u32::MAX).pow(2) <= MAX_MESH_VERTICES);
        // hostile arguments still give a valid, small mesh
        let m = o.mesh(f32::NAN, 1);
        assert_eq!(m.positions.len(), 4);
    }

    #[test]
    fn sanitize_clamps_hostile_values() {
        let mut p = OceanParams {
            wind_speed: f32::NAN,
            wind_direction: f32::INFINITY,
            fetch: -1.0,
            depth: 0.0,
            gamma: 1e9,
            swell: f32::NEG_INFINITY,
            choppiness: 1e9,
            resolution: 0,
            cascades: u32::MAX,
            patch_length: 0.0,
            surface_tension: true,
            foam_threshold: f32::NAN,
            foam_decay: -5.0,
        };
        p.sanitize();
        assert!(p.resolution.is_power_of_two() && (16..=1024).contains(&p.resolution));
        assert_eq!(p.cascades, 4);
        assert!(p.fetch >= 1000.0 && p.depth >= 0.5 && p.patch_length >= 4.0);
        assert_eq!(p.gamma, 7.0);
        assert_eq!(p.foam_decay, 0.0);
        assert_eq!(OceanParams { resolution: 100, ..p.clone() }.sanitized().resolution, 128);
        assert_eq!(p.sanitized(), p);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(12))]

        #[test]
        fn hostile_parameters_never_panic(
            a in (any::<f32>(), any::<f32>(), any::<f32>(), any::<f32>(), any::<f32>(), any::<f32>(), any::<f32>()),
            b in (any::<u32>(), any::<u32>(), any::<f32>(), any::<bool>(), any::<f32>(), any::<f32>()),
            c in (any::<u64>(), any::<f64>(), any::<f32>(), any::<f32>()),
        ) {
            let (wind, dir, fetch, depth, gamma, swell, chop) = a;
            let (res, casc, patch, tension, thr, decay) = b;
            let (seed, t, x, z) = c;
            let raw = OceanParams {
                wind_speed: wind, wind_direction: dir, fetch, depth, gamma, swell, choppiness: chop,
                resolution: res, cascades: casc, patch_length: patch, surface_tension: tension,
                foam_threshold: thr, foam_decay: decay,
            };
            let s = raw.sanitized();
            for v in [s.wind_speed, s.wind_direction, s.fetch, s.depth, s.gamma, s.swell, s.choppiness,
                      s.patch_length, s.foam_threshold, s.foam_decay] {
                prop_assert!(v.is_finite());
            }
            prop_assert!(s.resolution.is_power_of_two() && (16..=1024).contains(&s.resolution));
            prop_assert!((1..=4).contains(&s.cascades));
            prop_assert!(analytic_significant_wave_height(&raw).is_finite());
            // build a small ocean from the sanitised values
            let reduced = OceanParams { resolution: 32, cascades: s.cascades.min(3), ..raw };
            let mut o = Ocean::new(reduced, seed).unwrap();
            o.update(t);
            o.update(t * 0.5);
            let p = o.sample(x, z);
            prop_assert!(p.displacement.is_finite() && p.normal.is_finite());
            prop_assert!(p.jacobian.is_finite() && (0.0..=1.0).contains(&p.foam));
            prop_assert!(o.significant_wave_height().is_finite());
            let m = o.mesh(x, 3);
            prop_assert!(m.positions.iter().all(|v| v.is_finite()));
        }
    }
}
