//! A small deterministic random generator.
//!
//! The generator is the 64-bit mixing generator described by Steele, Lea and Flood, "Fast
//! splittable pseudorandom number generators" (OOPSLA 2014): a counter advanced by an odd
//! constant and passed through a two-multiply finaliser. Gaussian numbers come from the
//! Box-Muller transform. A generator for one grid cell is seeded by hashing the cell's integer
//! coordinates into the seed ([`Rng::from_parts`]), so the number a cell draws never depends on
//! the order in which cells are visited or on the number of threads.

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// The 64-bit finaliser of the generator: a bijective mix with good avalanche behaviour.
#[must_use]
pub fn mix64(value: u64) -> u64 {
    let mut z = value;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A seeded pseudorandom generator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// A generator that starts from `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    /// A generator seeded from `seed` and a list of integer coordinates (order matters).
    #[must_use]
    pub fn from_parts(seed: u64, parts: &[u64]) -> Self {
        let mut s = mix64(seed.wrapping_add(GOLDEN));
        for &p in parts {
            s = mix64(s ^ mix64(p.wrapping_add(GOLDEN)));
        }
        Rng { state: s }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        mix64(self.state)
    }

    /// A uniform number in `[0, 1)` with 53 random bits.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    /// Two independent standard normal numbers (Box-Muller).
    pub fn gaussian_pair(&mut self) -> (f64, f64) {
        // 1 - u is in (0, 1], so the logarithm is finite.
        let u1 = 1.0 - self.next_f64();
        let u2 = self.next_f64();
        let r = (-2.0 * u1.ln()).sqrt();
        let (s, c) = (std::f64::consts::TAU * u2).sin_cos();
        (r * c, r * s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_stream() {
        let mut a = Rng::new(7);
        let mut b = Rng::new(7);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn parts_change_the_stream() {
        let a = Rng::from_parts(1, &[2, 3]).next_u64();
        let b = Rng::from_parts(1, &[3, 2]).next_u64();
        let c = Rng::from_parts(2, &[2, 3]).next_u64();
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn uniform_is_in_range_with_sane_mean() {
        let mut r = Rng::new(42);
        let mut sum = 0.0;
        for _ in 0..20_000 {
            let u = r.next_f64();
            assert!((0.0..1.0).contains(&u));
            sum += u;
        }
        assert!((sum / 20_000.0 - 0.5).abs() < 0.01);
    }

    #[test]
    fn gaussian_has_unit_variance() {
        let mut r = Rng::new(9);
        let (mut s1, mut s2, n) = (0.0, 0.0, 20_000);
        for _ in 0..n {
            let (a, b) = r.gaussian_pair();
            assert!(a.is_finite() && b.is_finite());
            s1 += a + b;
            s2 += a * a + b * b;
        }
        let count = f64::from(2 * n);
        assert!((s1 / count).abs() < 0.03);
        assert!((s2 / count - 1.0).abs() < 0.05);
    }
}
