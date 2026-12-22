//! How a render carves folds finer than the voxels into fog and smoke.

use serde::{Deserialize, Serialize};

/// Largest and smallest hump of a volume's render detail, object units.
const DETAIL_SIZE: (f32, f32) = (1e-4, 1e6);

/// Folds finer than the voxels, carved into the soft edges of a fog volume or of smoke while it renders. The
/// voxels keep the large shape; billow noise in the object's own space cuts creases into it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeDetail {
    /// How deep the creases cut, 0 (no detail) to 1.
    pub amount: f32,
    /// Size of the largest humps, object units.
    pub size: f32,
    /// Sizes of hump on hump, each half the one before (1 to 10).
    pub octaves: u32,
    /// How strong each finer size is against the one before (0..1).
    pub roughness: f32,
    /// How crisp the carved edge is: 1 soft, 8 hard.
    pub sharpness: f32,
    /// How far slow noise drags the detail, as a share of `size`: folds that curl.
    pub swirl: f32,
    /// Humps drawn out along the object's Y axis: 1 round, 3 three times as tall as wide.
    pub stretch: f32,
    pub seed: u32,
}

impl Default for VolumeDetail {
    fn default() -> VolumeDetail {
        VolumeDetail { amount: 0.0, size: 1.0, octaves: 5, roughness: 0.55, sharpness: 4.0, swirl: 0.5, stretch: 1.0, seed: 0 }
    }
}

impl VolumeDetail {
    pub fn sanitized(self) -> VolumeDetail {
        let d = VolumeDetail::default();
        let fit = |v: f32, lo: f32, hi: f32, or: f32| if v.is_finite() { v.clamp(lo, hi) } else { or };
        VolumeDetail {
            amount: fit(self.amount, 0.0, 1.0, d.amount),
            size: fit(self.size, DETAIL_SIZE.0, DETAIL_SIZE.1, d.size),
            octaves: self.octaves.clamp(1, 10),
            roughness: fit(self.roughness, 0.0, 1.0, d.roughness),
            sharpness: fit(self.sharpness, 1.0, 64.0, d.sharpness),
            swirl: fit(self.swirl, 0.0, 4.0, d.swirl),
            stretch: fit(self.stretch, 0.05, 20.0, d.stretch),
            seed: self.seed,
        }
    }

    pub fn is_off(&self) -> bool {
        *self == VolumeDetail::default()
    }
}
