//! Deterministic scalar maths and small vector helpers.
//!
//! The standard library's `sin`, `cos`, `exp`, `ln`, `powf` and `atan2` call the platform's maths
//! library, whose last bits differ between operating systems and processors. A plant must come out
//! bit-identical everywhere, so these versions use only operations IEEE-754 rounds exactly (add,
//! subtract, multiply, divide, square root, rounding to an integer). They work in `f64` with
//! truncated Taylor series on reduced ranges and are accurate far beyond `f32` precision.

use glam::Vec3;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, LN_2, PI, SQRT_2, TAU};

/// Taylor coefficients of sine: 1/1!, -1/3!, 1/5!, ... 1/17!.
const SIN_C: [f64; 9] = [
    1.0,
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5_040.0,
    1.0 / 362_880.0,
    -1.0 / 39_916_800.0,
    1.0 / 6_227_020_800.0,
    -1.0 / 1_307_674_368_000.0,
    1.0 / 355_687_428_096_000.0,
];

/// Sine in `f64`. Non-finite input gives 0.
pub(crate) fn sin64(x: f64) -> f64 {
    if !x.is_finite() {
        return 0.0;
    }
    let k = (x / TAU).round();
    let mut r = x - k * TAU;
    if r > FRAC_PI_2 {
        r = PI - r;
    } else if r < -FRAC_PI_2 {
        r = -PI - r;
    }
    let r2 = r * r;
    let mut p = 0.0;
    for c in SIN_C.iter().rev() {
        p = p * r2 + *c;
    }
    r * p
}

/// Cosine in `f64`.
pub(crate) fn cos64(x: f64) -> f64 {
    if !x.is_finite() {
        return 1.0;
    }
    sin64(x + FRAC_PI_2)
}

/// `e^x` in `f64`, with the argument limited to ±700.
pub(crate) fn exp64(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    let x = x.clamp(-700.0, 700.0);
    let k = (x / LN_2).round();
    let r = x - k * LN_2;
    let mut p = 1.0;
    for i in (1..=13).rev() {
        p = 1.0 + r * p / f64::from(i);
    }
    let e = (k as i64 + 1023).clamp(1, 2046) as u64;
    p * f64::from_bits(e << 52)
}

/// Natural logarithm in `f64`; zero, negative or NaN input gives -745.
pub(crate) fn ln64(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return -745.0;
    }
    if x.is_infinite() {
        return 709.0;
    }
    let mut bits = x.to_bits();
    let mut e = ((bits >> 52) & 0x7ff) as i64;
    let mut adjust = 0i64;
    if e == 0 {
        // Subnormal: scale by 2^54 first.
        let y = x * f64::from_bits(1077_u64 << 52);
        bits = y.to_bits();
        e = ((bits >> 52) & 0x7ff) as i64;
        adjust = -54;
    }
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    let mut ex = e - 1023 + adjust;
    if m > SQRT_2 {
        m *= 0.5;
        ex += 1;
    }
    // ln m = 2 atanh(t), t = (m - 1) / (m + 1), |t| <= 0.172.
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let mut p = 0.0;
    for k in (0..11).rev() {
        p = p * t2 + 1.0 / f64::from(2 * k + 1);
    }
    2.0 * t * p + (ex as f64) * LN_2
}

/// `x^y` for `x > 0`; 0 for `x <= 0` or NaN.
pub(crate) fn powf64(x: f64, y: f64) -> f64 {
    if x.is_nan() || x <= 0.0 || y.is_nan() {
        return 0.0;
    }
    exp64(y * ln64(x))
}

fn atan_poly(w: f64) -> f64 {
    let w2 = w * w;
    let mut p = 0.0;
    for k in (0..12).rev() {
        let c = 1.0 / f64::from(2 * k + 1);
        let c = if k & 1 == 1 { -c } else { c };
        p = p * w2 + c;
    }
    w * p
}

/// Arc tangent in `f64`.
pub(crate) fn atan64(x: f64) -> f64 {
    if x.is_nan() {
        return 0.0;
    }
    let neg = x < 0.0;
    let a = x.abs();
    let (inv, z) = if a > 1.0 { (true, 1.0 / a) } else { (false, a) };
    let tan15 = 2.0 - 3f64.sqrt();
    let r = if z > tan15 {
        let c = 3f64.sqrt() / 3.0;
        FRAC_PI_6 + atan_poly((z - c) / (1.0 + z * c))
    } else {
        atan_poly(z)
    };
    let r = if inv { FRAC_PI_2 - r } else { r };
    if neg { -r } else { r }
}

/// Four-quadrant arc tangent of `y / x` in `f64`.
pub(crate) fn atan2_64(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return 0.0;
    }
    if x > 0.0 {
        atan64(y / x)
    } else if x < 0.0 {
        if y >= 0.0 { atan64(y / x) + PI } else { atan64(y / x) - PI }
    } else if y > 0.0 {
        FRAC_PI_2
    } else if y < 0.0 {
        -FRAC_PI_2
    } else {
        0.0
    }
}

/// Arc cosine in `f64`, input clamped to -1..1.
pub(crate) fn acos64(x: f64) -> f64 {
    let x = if x.is_nan() { 1.0 } else { x.clamp(-1.0, 1.0) };
    atan2_64((1.0 - x * x).max(0.0).sqrt(), x)
}

pub(crate) fn sin(x: f32) -> f32 {
    sin64(f64::from(x)) as f32
}

pub(crate) fn cos(x: f32) -> f32 {
    cos64(f64::from(x)) as f32
}

pub(crate) fn exp(x: f32) -> f32 {
    exp64(f64::from(x)) as f32
}

pub(crate) fn powf(x: f32, y: f32) -> f32 {
    powf64(f64::from(x), f64::from(y)) as f32
}

pub(crate) fn acos(x: f32) -> f32 {
    acos64(f64::from(x)) as f32
}

/// Degrees to radians.
pub(crate) fn radians(deg: f32) -> f32 {
    deg * (std::f32::consts::PI / 180.0)
}

/// `x` limited to `lo..=hi`; NaN gives `lo`. Never panics, unlike `f32::clamp`.
pub(crate) fn clampf(x: f32, lo: f32, hi: f32) -> f32 {
    x.max(lo).min(hi)
}

/// `v` scaled to unit length, or `fallback` when `v` is (nearly) zero or not finite.
pub(crate) fn norm_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let l = v.length();
    if l.is_finite() && l > 1e-12 { v / l } else { fallback }
}

/// A unit vector perpendicular to `v` (which need not be unit length).
pub(crate) fn any_perpendicular(v: Vec3) -> Vec3 {
    let a = if v.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
    norm_or(v.cross(a), Vec3::Z)
}

/// `side` made perpendicular to the unit vector `dir` (a parallel-transport step for small
/// turns), falling back to any perpendicular.
pub(crate) fn transport(side: Vec3, dir: Vec3) -> Vec3 {
    let s = side - dir * side.dot(dir);
    let l = s.length();
    if l.is_finite() && l > 1e-4 { s / l } else { any_perpendicular(dir) }
}

/// `v` rotated by `angle` radians about the unit `axis` (Rodrigues' formula).
pub(crate) fn rotate_about(v: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    let (s, c) = (sin(angle), cos(angle));
    v * c + axis.cross(v) * s + axis * (axis.dot(v) * (1.0 - c))
}

/// The unit vector `d` turned by up to `angle` radians toward the unit vector `target`.
pub(crate) fn rotate_toward(d: Vec3, target: Vec3, angle: f32) -> Vec3 {
    let perp = target - d * target.dot(d);
    let l = perp.length();
    if l.is_finite() && l > 1e-6 {
        let between = acos(d.dot(target));
        let a = angle.min(between).max(0.0);
        norm_or(d * cos(a) + (perp / l) * sin(a), d)
    } else {
        d
    }
}
