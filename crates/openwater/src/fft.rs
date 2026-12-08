//! Complex fast Fourier transforms: an in-place iterative radix-2 transform and a 2D transform of
//! an N by N array.
//!
//! The transform is the textbook decimation-in-time scheme: a bit-reversal permutation followed
//! by log2(N) passes of butterflies, each combining two half-size transforms with the twiddle
//! factors `e^(-2 pi i k / n)` (conjugated for the inverse). Neither direction scales its result:
//! `Forward` computes `X[k] = sum x[j] e^(-2 pi i jk/n)`, `Inverse` computes
//! `x[j] = sum X[k] e^(+2 pi i jk/n)`, so a forward-inverse round trip multiplies by `n`
//! (`n * n` in 2D).

use rayon::prelude::*;
use std::ops::{Add, AddAssign, Mul, Neg, Sub};

/// Largest transform length (per axis) a plan accepts.
pub const MAX_FFT_SIZE: usize = 1 << 14;

/// A complex number of two `f32`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Complex {
    pub re: f32,
    pub im: f32,
}

impl Complex {
    pub const ZERO: Complex = Complex { re: 0.0, im: 0.0 };
    pub const ONE: Complex = Complex { re: 1.0, im: 0.0 };

    #[must_use]
    pub const fn new(re: f32, im: f32) -> Self {
        Complex { re, im }
    }

    /// `r e^(i theta)`.
    #[must_use]
    pub fn from_polar(r: f32, theta: f32) -> Self {
        let (s, c) = theta.sin_cos();
        Complex { re: r * c, im: r * s }
    }

    #[must_use]
    pub fn conj(self) -> Self {
        Complex { re: self.re, im: -self.im }
    }

    /// The product with the imaginary unit.
    #[must_use]
    pub fn mul_i(self) -> Self {
        Complex { re: -self.im, im: self.re }
    }

    #[must_use]
    pub fn scale(self, s: f32) -> Self {
        Complex { re: self.re * s, im: self.im * s }
    }

    #[must_use]
    pub fn norm_sqr(self) -> f32 {
        self.re * self.re + self.im * self.im
    }

    #[must_use]
    pub fn abs(self) -> f32 {
        self.re.hypot(self.im)
    }
}

impl Add for Complex {
    type Output = Complex;
    fn add(self, o: Complex) -> Complex {
        Complex { re: self.re + o.re, im: self.im + o.im }
    }
}

impl AddAssign for Complex {
    fn add_assign(&mut self, o: Complex) {
        self.re += o.re;
        self.im += o.im;
    }
}

impl Sub for Complex {
    type Output = Complex;
    fn sub(self, o: Complex) -> Complex {
        Complex { re: self.re - o.re, im: self.im - o.im }
    }
}

impl Mul for Complex {
    type Output = Complex;
    fn mul(self, o: Complex) -> Complex {
        Complex { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
}

impl Mul<f32> for Complex {
    type Output = Complex;
    fn mul(self, s: f32) -> Complex {
        self.scale(s)
    }
}

impl Neg for Complex {
    type Output = Complex;
    fn neg(self) -> Complex {
        Complex { re: -self.re, im: -self.im }
    }
}

/// Why a transform was refused.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FftError {
    #[error("transform length {0} is not a power of two between 1 and 16384")]
    BadLength(usize),
    #[error("buffer holds {got} values, the plan needs {expected}")]
    LengthMismatch { expected: usize, got: usize },
}

/// Which way to transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Kernel `e^(-2 pi i jk/n)`.
    Forward,
    /// Kernel `e^(+2 pi i jk/n)`.
    Inverse,
}

/// Precomputed tables for transforms of one length.
#[derive(Clone, Debug)]
pub struct FftPlan {
    n: usize,
    bitrev: Vec<u32>,
    twiddles: Vec<Complex>,
}

impl FftPlan {
    /// A plan for length `n`, a power of two from 1 to [`MAX_FFT_SIZE`].
    pub fn new(n: usize) -> Result<Self, FftError> {
        if n == 0 || n > MAX_FFT_SIZE || !n.is_power_of_two() {
            return Err(FftError::BadLength(n));
        }
        let bits = n.trailing_zeros();
        let bitrev = (0..n)
            .map(|i| {
                let r = (i as u32).reverse_bits();
                r.checked_shr(32 - bits).unwrap_or(0)
            })
            .collect();
        let twiddles = (0..n / 2)
            .map(|k| {
                let a = -std::f64::consts::TAU * k as f64 / n as f64;
                Complex::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        Ok(FftPlan { n, bitrev, twiddles })
    }

    /// The transform length.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    /// Always false: a plan has at least length 1.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Transform `data` (length `n`) in place.
    pub fn transform(&self, data: &mut [Complex], dir: Direction) -> Result<(), FftError> {
        if data.len() != self.n {
            return Err(FftError::LengthMismatch { expected: self.n, got: data.len() });
        }
        self.run(data, dir);
        Ok(())
    }

    /// The butterflies; `data.len()` must equal `n` (callers check, a mismatch does nothing).
    fn run(&self, data: &mut [Complex], dir: Direction) {
        let n = self.n;
        if data.len() != n {
            return;
        }
        for (i, &r) in self.bitrev.iter().enumerate() {
            let j = r as usize;
            if j > i && j < n {
                data.swap(i, j);
            }
        }
        let inverse = dir == Direction::Inverse;
        let mut len = 2;
        while len <= n {
            let half = len / 2;
            let step = n / len;
            for chunk in data.chunks_exact_mut(len) {
                let (lo, hi) = chunk.split_at_mut(half);
                for ((a, b), w) in lo.iter_mut().zip(hi.iter_mut()).zip(self.twiddles.iter().step_by(step)) {
                    let w = if inverse { w.conj() } else { *w };
                    let v = *b * w;
                    let u = *a;
                    *a = u + v;
                    *b = u - v;
                }
            }
            len *= 2;
        }
    }

    /// Transform an `n` by `n` row-major array in place: all rows, then all columns (through a
    /// transpose into `scratch`, which must also hold `n * n` values). Rows run in parallel.
    pub fn transform_2d(&self, data: &mut [Complex], scratch: &mut [Complex], dir: Direction) -> Result<(), FftError> {
        let n = self.n;
        let total = n * n;
        if data.len() != total {
            return Err(FftError::LengthMismatch { expected: total, got: data.len() });
        }
        if scratch.len() != total {
            return Err(FftError::LengthMismatch { expected: total, got: scratch.len() });
        }
        data.par_chunks_mut(n).for_each(|row| self.run(row, dir));
        transpose(data, scratch, n);
        scratch.par_chunks_mut(n).for_each(|row| self.run(row, dir));
        transpose(scratch, data, n);
        Ok(())
    }
}

/// `dst[r][c] = src[c][r]` for square `n` by `n` arrays (both of length `n * n`).
fn transpose(src: &[Complex], dst: &mut [Complex], n: usize) {
    if src.len() != n * n || dst.len() != n * n {
        return;
    }
    let rows = n.clamp(1, 16);
    dst.par_chunks_mut(n * rows).enumerate().for_each(|(block, out)| {
        let r0 = block * rows;
        for c in 0..n {
            let base = c * n + r0;
            if let Some(col) = src.get(base..base + rows) {
                for (rr, v) in col.iter().enumerate() {
                    if let Some(slot) = out.get_mut(rr * n + c) {
                        *slot = *v;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Rng;

    fn random_vec(n: usize, seed: u64) -> Vec<Complex> {
        let mut r = Rng::new(seed);
        (0..n)
            .map(|_| {
                let (a, b) = r.gaussian_pair();
                Complex::new(a as f32, b as f32)
            })
            .collect()
    }

    fn naive_dft(x: &[Complex], dir: Direction) -> Vec<Complex> {
        let n = x.len();
        let sign = if dir == Direction::Forward { -1.0 } else { 1.0 };
        (0..n)
            .map(|k| {
                let (mut re, mut im) = (0.0f64, 0.0f64);
                for (j, v) in x.iter().enumerate() {
                    let a = sign * std::f64::consts::TAU * ((j * k) % n) as f64 / n as f64;
                    let (s, c) = a.sin_cos();
                    re += f64::from(v.re) * c - f64::from(v.im) * s;
                    im += f64::from(v.re) * s + f64::from(v.im) * c;
                }
                Complex::new(re as f32, im as f32)
            })
            .collect()
    }

    #[test]
    fn matches_naive_dft() {
        for &n in &[1usize, 2, 4, 8, 32, 64] {
            let plan = FftPlan::new(n).unwrap();
            for dir in [Direction::Forward, Direction::Inverse] {
                let x = random_vec(n, n as u64);
                let expect = naive_dft(&x, dir);
                let mut got = x.clone();
                plan.transform(&mut got, dir).unwrap();
                for (g, e) in got.iter().zip(&expect) {
                    assert!((*g - *e).abs() < 1e-3 * (n as f32).sqrt().max(1.0), "n={n} {g:?} vs {e:?}");
                }
            }
        }
    }

    #[test]
    fn round_trip_1d() {
        let n = 256;
        let plan = FftPlan::new(n).unwrap();
        let x = random_vec(n, 3);
        let mut y = x.clone();
        plan.transform(&mut y, Direction::Forward).unwrap();
        plan.transform(&mut y, Direction::Inverse).unwrap();
        for (a, b) in x.iter().zip(&y) {
            assert!((a.scale(n as f32) - *b).abs() < 1e-2);
        }
    }

    #[test]
    fn parseval_1d() {
        let n = 128;
        let plan = FftPlan::new(n).unwrap();
        let x = random_vec(n, 5);
        let e_time: f64 = x.iter().map(|v| f64::from(v.norm_sqr())).sum();
        let mut y = x;
        plan.transform(&mut y, Direction::Forward).unwrap();
        let e_freq: f64 = y.iter().map(|v| f64::from(v.norm_sqr())).sum();
        assert!((e_freq / n as f64 - e_time).abs() < 1e-3 * e_time);
    }

    #[test]
    fn two_d_matches_separable_naive() {
        let n = 8;
        let plan = FftPlan::new(n).unwrap();
        let x = random_vec(n * n, 11);
        // naive: DFT of every row, then of every column
        let mut tmp = Vec::new();
        for r in 0..n {
            tmp.extend(naive_dft(&x[r * n..(r + 1) * n], Direction::Inverse));
        }
        let mut expect = vec![Complex::ZERO; n * n];
        for c in 0..n {
            let col: Vec<Complex> = (0..n).map(|r| tmp[r * n + c]).collect();
            for (r, v) in naive_dft(&col, Direction::Inverse).into_iter().enumerate() {
                expect[r * n + c] = v;
            }
        }
        let mut got = x;
        let mut scratch = vec![Complex::ZERO; n * n];
        plan.transform_2d(&mut got, &mut scratch, Direction::Inverse).unwrap();
        for (g, e) in got.iter().zip(&expect) {
            assert!((*g - *e).abs() < 1e-3, "{g:?} vs {e:?}");
        }
    }

    #[test]
    fn round_trip_and_parseval_2d() {
        let n = 64;
        let plan = FftPlan::new(n).unwrap();
        let x = random_vec(n * n, 21);
        let mut y = x.clone();
        let mut scratch = vec![Complex::ZERO; n * n];
        plan.transform_2d(&mut y, &mut scratch, Direction::Forward).unwrap();
        let e_time: f64 = x.iter().map(|v| f64::from(v.norm_sqr())).sum();
        let e_freq: f64 = y.iter().map(|v| f64::from(v.norm_sqr())).sum();
        assert!((e_freq / (n * n) as f64 - e_time).abs() < 1e-3 * e_time);
        plan.transform_2d(&mut y, &mut scratch, Direction::Inverse).unwrap();
        let scale = (n * n) as f32;
        for (a, b) in x.iter().zip(&y) {
            assert!((a.scale(scale) - *b).abs() < 0.05);
        }
    }

    #[test]
    fn rejects_bad_lengths() {
        assert!(FftPlan::new(0).is_err());
        assert!(FftPlan::new(12).is_err());
        assert!(FftPlan::new(MAX_FFT_SIZE * 2).is_err());
        let plan = FftPlan::new(8).unwrap();
        let mut short = vec![Complex::ZERO; 4];
        assert!(plan.transform(&mut short, Direction::Forward).is_err());
        let mut a = vec![Complex::ZERO; 64];
        let mut b = vec![Complex::ZERO; 63];
        assert!(plan.transform_2d(&mut a, &mut b, Direction::Forward).is_err());
    }
}
