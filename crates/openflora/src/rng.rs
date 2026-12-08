//! A small seeded random number generator: the SplitMix64 sequence (a Weyl sequence with step
//! 0x9E3779B97F4A7C15 passed through a 64-bit finaliser), written from its published description.
//! It needs only wrapping integer arithmetic, so it gives the same numbers on every platform.

use glam::Vec3;

const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// The SplitMix64 finaliser: a bijective scramble of a 64-bit word.
pub(crate) fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A number in 0..1 derived from two words (a stateless hash).
pub(crate) fn hash_unit(a: u64, b: u64) -> f32 {
    to_unit(mix64(a ^ mix64(b.wrapping_add(GOLDEN_GAMMA))))
}

fn to_unit(x: u64) -> f32 {
    (x >> 40) as f32 * (1.0 / 16_777_216.0)
}

/// Independent random streams for one seed.
#[derive(Clone, Debug)]
pub(crate) struct Rng {
    state: u64,
}

impl Rng {
    /// The stream `stream` of `seed`: different streams of one seed are unrelated.
    pub(crate) fn new(seed: u64, stream: u64) -> Rng {
        Rng { state: mix64(seed ^ mix64(stream.wrapping_add(GOLDEN_GAMMA))) }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN_GAMMA);
        mix64(self.state)
    }

    /// Uniform in `0..1`.
    pub(crate) fn f32(&mut self) -> f32 {
        to_unit(self.next_u64())
    }

    /// Uniform in `lo..hi`.
    pub(crate) fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }

    /// Uniform in `-1..1`.
    pub(crate) fn signed(&mut self) -> f32 {
        self.f32() * 2.0 - 1.0
    }

    /// A uniformly distributed unit vector.
    pub(crate) fn unit_vector(&mut self) -> Vec3 {
        let z = self.signed();
        let a = self.f32() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        Vec3::new(r * crate::dmath::cos(a), z, r * crate::dmath::sin(a))
    }
}
