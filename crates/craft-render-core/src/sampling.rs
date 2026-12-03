//! How a render spends its samples: adaptive sampling (pixels stop once their noise is low
//! enough), buckets (the image rendered tile by tile) and time limits.
//!
//! Adaptive sampling estimates each pixel's error from its own samples, in two independent ways:
//! the sample variance of the luminance divided by the sample count (the variance of the mean,
//! textbook Monte Carlo), and half the difference between the means of its even and odd samples
//! (two independent estimates of the same value, whose difference has twice the standard error
//! of their average). The larger of the two is taken, so a pixel whose few samples happen to agree
//! is not stopped early when its two halves disagree, and the other way round. The error is
//! relative: divided by the pixel's mean luminance, kept above [`DARK_LUMINANCE`] so pixels
//! that are almost black do not demand endless samples. The test uses only the pixel's own sums,
//! so it gives the same answer however the passes are split, on every thread and on the GPU.

use std::time::Duration;

use crate::math::luminance;

/// Mean luminance below which a pixel's error is measured as if it had this luminance.
pub const DARK_LUMINANCE: f32 = 0.01;
/// The largest noise threshold (a relative error of one: the pixel is as uncertain as it is bright).
pub const MAX_NOISE_THRESHOLD: f32 = 1.0;
/// The smallest noise threshold other than zero (off).
pub const MIN_NOISE_THRESHOLD: f32 = 1e-4;
/// Fewest samples a pixel takes before it may stop (two halves of one sample each).
pub const MIN_ADAPTIVE_SAMPLES: u32 = 2;
/// Smallest and largest bucket side, in pixels.
pub const MIN_BUCKET: u32 = 16;
pub const MAX_BUCKET: u32 = 4096;
/// The longest time limit, in seconds (a week).
pub const MAX_TIME_LIMIT: f64 = 7.0 * 24.0 * 3600.0;

/// Adaptive sampling: after `min_samples`, a pixel whose estimated relative error is below
/// `threshold` takes no more samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdaptiveSampling {
    /// Relative error at which a pixel stops; zero turns adaptive sampling off.
    pub threshold: f32,
    /// Samples every pixel takes before it may stop.
    pub min_samples: u32,
}

impl Default for AdaptiveSampling {
    fn default() -> Self {
        AdaptiveSampling::OFF
    }
}

impl AdaptiveSampling {
    /// Every pixel takes every sample.
    pub const OFF: AdaptiveSampling = AdaptiveSampling { threshold: 0.0, min_samples: 16 };

    /// Adaptive sampling with this threshold and minimum, put in range.
    pub fn new(threshold: f32, min_samples: u32) -> AdaptiveSampling {
        AdaptiveSampling { threshold, min_samples }.clamped()
    }

    /// The settings with every number in its range: a threshold that is not a positive finite
    /// number turns adaptive sampling off.
    pub fn clamped(&self) -> AdaptiveSampling {
        let threshold = if self.threshold.is_finite() && self.threshold > 0.0 { self.threshold.clamp(MIN_NOISE_THRESHOLD, MAX_NOISE_THRESHOLD) } else { 0.0 };
        AdaptiveSampling { threshold, min_samples: self.min_samples.clamp(MIN_ADAPTIVE_SAMPLES, crate::render::MAX_SAMPLES) }
    }

    /// Whether pixels may stop early.
    pub fn active(&self) -> bool {
        self.threshold.is_finite() && self.threshold > 0.0
    }

    /// Whether a pixel holding `n` samples (`n_odd` of them with an odd index), whose radiance
    /// sums are `sum` (all samples) and `odd` (the odd ones) and whose squared luminances add up
    /// to `lum_sq`, needs no more samples.
    pub fn converged(&self, n: u32, n_odd: u32, sum: [f32; 3], odd: [f32; 3], lum_sq: f32) -> bool {
        self.active() && n >= self.min_samples && relative_error(n, n_odd, sum, odd, lum_sq) < self.threshold
    }
}

/// The estimated relative error of a pixel's mean luminance (see the module notes); infinite
/// below two samples or for sums that are not numbers.
pub fn relative_error(n: u32, n_odd: u32, sum: [f32; 3], odd: [f32; 3], lum_sq: f32) -> f32 {
    // Sums that are not numbers (a broken sample) never converge; `max` would hide them.
    if n < 2 || !sum.iter().chain(&odd).all(|v| v.is_finite()) || !lum_sq.is_finite() {
        return f32::INFINITY;
    }
    let nf = n as f32;
    let l = luminance(glam::Vec3A::from_array(sum)) / nf;
    // Variance of one sample (unbiased), then of the mean.
    let var = (lum_sq / nf - l * l).max(0.0) * nf / (nf - 1.0);
    let mut err = (var / nf).sqrt();
    let n_even = n.saturating_sub(n_odd);
    if n_odd > 0 && n_even > 0 {
        let lo = luminance(glam::Vec3A::from_array(odd)) / n_odd as f32;
        let le = (luminance(glam::Vec3A::from_array(sum)) - luminance(glam::Vec3A::from_array(odd))) / n_even as f32;
        err = err.max((le - lo).abs() * 0.5);
    }
    let e = err / l.max(DARK_LUMINANCE);
    if e.is_finite() { e } else { f32::INFINITY }
}

/// A rectangle of pixels: its top-left corner and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Tile {
    /// The tile cut to an image of `width × height` (empty when it lies outside).
    pub fn clipped(&self, width: u32, height: u32) -> Tile {
        let x = self.x.min(width);
        let y = self.y.min(height);
        Tile { x, y, width: self.width.min(width - x), height: self.height.min(height - y) }
    }

    /// The part of this tile that `other` also covers (empty when they do not meet).
    pub fn intersect(&self, other: &Tile) -> Tile {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.x.saturating_add(self.width).min(other.x.saturating_add(other.width));
        let y1 = self.y.saturating_add(self.height).min(other.y.saturating_add(other.height));
        Tile { x: x0, y: y0, width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn contains(&self, x: u32, y: u32) -> bool {
        x >= self.x && y >= self.y && x - self.x < self.width && y - self.y < self.height
    }
}

/// The order in which buckets are rendered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BucketOrder {
    /// Outward from the centre of the image, ring by ring, each ring swept round.
    #[default]
    Spiral,
    /// Row by row from the top left.
    Rows,
}

impl BucketOrder {
    pub const ALL: [BucketOrder; 2] = [BucketOrder::Spiral, BucketOrder::Rows];

    pub fn id(self) -> &'static str {
        match self {
            BucketOrder::Spiral => "spiral",
            BucketOrder::Rows => "rows",
        }
    }

    pub fn from_id(id: &str) -> Option<BucketOrder> {
        BucketOrder::ALL.into_iter().find(|o| o.id() == id)
    }
}

/// The buckets of an image of `width × height`: squares of `size` pixels (put in
/// [`MIN_BUCKET`]..=[`MAX_BUCKET`]; those at the right and bottom edges are cut to the image) in
/// the order asked for. Every pixel is in exactly one bucket.
pub fn buckets(width: u32, height: u32, size: u32, order: BucketOrder) -> Vec<Tile> {
    let width = width.min(crate::render::MAX_IMAGE_SIDE);
    let height = height.min(crate::render::MAX_IMAGE_SIDE);
    let size = size.clamp(MIN_BUCKET, MAX_BUCKET);
    let (nx, ny) = (width.div_ceil(size), height.div_ceil(size));
    let mut tiles: Vec<(u32, u32)> = Vec::with_capacity(nx as usize * ny as usize);
    for ty in 0..ny {
        for tx in 0..nx {
            tiles.push((tx, ty));
        }
    }
    if order == BucketOrder::Spiral {
        // Twice the offset from the centre bucket, so the centre of an even count is exact.
        let key = |&(tx, ty): &(u32, u32)| {
            let dx = 2 * i64::from(tx) - (i64::from(nx) - 1);
            let dy = 2 * i64::from(ty) - (i64::from(ny) - 1);
            // Clockwise on screen from the top.
            let angle = (dx as f64).atan2(-(dy as f64));
            let angle = if angle < 0.0 { angle + std::f64::consts::TAU } else { angle };
            (dx.abs().max(dy.abs()), angle)
        };
        tiles.sort_by(|a, b| {
            let (ka, kb) = (key(a), key(b));
            ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0))
        });
    }
    tiles.into_iter().map(|(tx, ty)| Tile { x: tx * size, y: ty * size, width: size, height: size }.clipped(width, height)).collect()
}

/// A time limit in seconds as a duration: `None` for zero, a negative number or one that is not
/// a number; at most [`MAX_TIME_LIMIT`].
pub fn time_limit(seconds: f64) -> Option<Duration> {
    (seconds.is_finite() && seconds > 0.0).then(|| Duration::from_secs_f64(seconds.min(MAX_TIME_LIMIT)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_put_in_range() {
        assert!(!AdaptiveSampling::OFF.active());
        assert!(!AdaptiveSampling::new(f32::NAN, 4).active());
        assert!(!AdaptiveSampling::new(-1.0, 4).active());
        let a = AdaptiveSampling::new(1e9, 0);
        assert_eq!((a.threshold, a.min_samples), (MAX_NOISE_THRESHOLD, MIN_ADAPTIVE_SAMPLES));
        assert_eq!(AdaptiveSampling::new(1e-9, u32::MAX).threshold, MIN_NOISE_THRESHOLD);
        assert_eq!(AdaptiveSampling::new(0.5, u32::MAX).min_samples, crate::render::MAX_SAMPLES);
        assert_eq!(time_limit(0.0), None);
        assert_eq!(time_limit(f64::NAN), None);
        assert_eq!(time_limit(-3.0), None);
        assert_eq!(time_limit(f64::INFINITY), None);
        assert_eq!(time_limit(1e300), Some(Duration::from_secs_f64(MAX_TIME_LIMIT)));
        assert_eq!(time_limit(1.5), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn the_error_estimate_falls_with_samples_and_sees_disagreeing_halves() {
        // Samples of 0 and 2 alternating (even 0, odd 2): mean 1, every sample far from it.
        let grey = |v: f32| [v; 3];
        let alternating = |n: u32| {
            let n_odd = n / 2;
            (n, n_odd, grey(2.0 * n_odd as f32), grey(2.0 * n_odd as f32), 4.0 * n_odd as f32)
        };
        let e = |(n, o, s, d, q): (u32, u32, [f32; 3], [f32; 3], f32)| relative_error(n, o, s, d, q);
        // The even and odd halves never agree, however many samples: the error stays at one.
        assert!(e(alternating(64)) > 0.99, "the halves disagree completely: {}", e(alternating(64)));
        // Samples 0, 0, 2, 2, …: the halves agree, and the variance estimate falls with samples.
        let paired = |n: u32| (n, n / 2, grey(n as f32), grey(n as f32 / 2.0), 2.0 * n as f32);
        assert!(e(paired(8)) > 2.0 * e(paired(64)), "{} {}", e(paired(8)), e(paired(64)));
        assert!(e(paired(64)) < e(alternating(64)));
        // Identical samples: no error at all; one sample: unknown.
        assert_eq!(relative_error(16, 8, grey(16.0), grey(8.0), 16.0), 0.0);
        assert_eq!(relative_error(1, 0, grey(1.0), grey(0.0), 1.0), f32::INFINITY);
        assert_eq!(relative_error(4, 2, [f32::NAN; 3], grey(0.0), 1.0), f32::INFINITY);
        // Black pixels: measured against the dark floor, so they converge.
        assert!(relative_error(16, 8, grey(0.0), grey(0.0), 0.0) < 1e-6);
        let a = AdaptiveSampling::new(0.05, 8);
        assert!(!a.converged(4, 2, grey(4.0), grey(2.0), 4.0), "below the minimum");
        assert!(a.converged(8, 4, grey(8.0), grey(4.0), 8.0));
        assert!(!AdaptiveSampling::OFF.converged(8, 4, grey(8.0), grey(4.0), 8.0));
    }

    #[test]
    fn buckets_cover_every_pixel_once_in_order() {
        for (w, h, size) in [(100, 70, 16), (64, 64, 32), (17, 300, 16), (5, 5, 1), (4000, 30, 4096)] {
            for order in BucketOrder::ALL {
                let tiles = buckets(w, h, size, order);
                let mut seen = vec![0u8; (w * h) as usize];
                for t in &tiles {
                    assert!(!t.is_empty() && t.x + t.width <= w && t.y + t.height <= h, "{t:?}");
                    for y in t.y..t.y + t.height {
                        for x in t.x..t.x + t.width {
                            seen[(y * w + x) as usize] += 1;
                        }
                    }
                }
                assert!(seen.iter().all(|c| *c == 1), "{w}×{h} by {size}, {order:?}");
            }
        }
        // Rows go left to right, top to bottom; the spiral starts at the centre and moves outward.
        let rows = buckets(64, 48, 16, BucketOrder::Rows);
        assert_eq!((rows[0], rows[1].x, rows[4].y), (Tile { x: 0, y: 0, width: 16, height: 16 }, 16, 16));
        let spiral = buckets(80, 80, 16, BucketOrder::Spiral);
        assert_eq!((spiral[0].x, spiral[0].y), (32, 32), "the centre bucket of five by five");
        let ring = |t: &Tile| ((t.x / 16) as i32 - 2).abs().max(((t.y / 16) as i32 - 2).abs());
        assert!(spiral.windows(2).all(|p| ring(&p[0]) <= ring(&p[1])), "rings grow outward");
        assert_eq!(spiral.iter().filter(|t| ring(t) == 1).count(), 8);
        assert_eq!(BucketOrder::from_id("rows"), Some(BucketOrder::Rows));
        assert_eq!(BucketOrder::from_id("zigzag"), None);
        let t = Tile { x: 10, y: 10, width: 50, height: 50 }.clipped(20, 100);
        assert_eq!((t.width, t.height), (10, 50));
        assert!(Tile { x: 30, y: 0, width: 5, height: 5 }.clipped(20, 20).is_empty());
    }
}
