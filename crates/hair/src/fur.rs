//! Instanced fur and feathers: a copy of an object at the root of every strand, turned to follow
//! the strand.
//!
//! Each copy's own +Y axis points from the strand's root toward its tip (or along the surface
//! normal), its +Z axis leans toward the surface normal, so a flat feather modelled in the XY
//! plane with its face toward +Z lies along the strand with its face up. A seeded roll about the
//! strand and a seeded size change make a coat look less regular; with `scale_by_length` a copy is
//! as long as its strand is (so a groomed length carries over to the feathers).
//!
//! The copies are plain matrices; the scene turns them into instances that the viewport, the
//! renderer and the export already draw. Their count is capped before anything is allocated.

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::rng::rand;
use crate::{HairError, in_range};

/// Most copies one hair object may place.
pub const MAX_FUR_INSTANCES: usize = 1_000_000;

/// Which curves get a copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrandSet {
    /// One copy per guide: a few hundred to a few thousand feathers or scales.
    #[default]
    Guides,
    /// One copy per render hair (up to [`FurSpec::max_instances`]).
    Strands,
}

/// Where a copy's +Y axis points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FurAlign {
    /// From the root toward the tip of its strand, so grooming turns the copies.
    #[default]
    Strand,
    /// Along the surface normal at the root.
    Normal,
}

/// How a hair object places copies of its source object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FurSpec {
    #[serde(default)]
    pub source: StrandSet,
    #[serde(default)]
    pub align: FurAlign,
    /// A uniform scale on every copy.
    pub size: f32,
    /// Multiply the scale by the strand's length.
    #[serde(default)]
    pub scale_by_length: bool,
    /// Each copy's scale varies by up to this fraction (0 to 1).
    #[serde(default)]
    pub size_variation: f32,
    /// Each copy turns about its +Y axis by up to this many degrees either way (0 to 180).
    #[serde(default)]
    pub random_roll: f32,
    /// The most copies drawn (a prefix of the strands, which is a uniform subset).
    pub max_instances: u32,
    #[serde(default = "one")]
    pub seed: u64,
}

fn one() -> u64 {
    1
}

impl Default for FurSpec {
    fn default() -> FurSpec {
        FurSpec {
            source: StrandSet::Guides,
            align: FurAlign::Strand,
            size: 1.0,
            scale_by_length: true,
            size_variation: 0.2,
            random_roll: 15.0,
            max_instances: 10_000,
            seed: 1,
        }
    }
}

impl FurSpec {
    pub fn validate(&self) -> Result<(), HairError> {
        in_range("fur size", self.size, 1e-6, 1e6)?;
        in_range("size variation", self.size_variation, 0.0, 1.0)?;
        in_range("random roll", self.random_roll, 0.0, 180.0)?;
        if self.max_instances as usize > MAX_FUR_INSTANCES {
            return Err(HairError::TooMany { what: "fur copies", requested: self.max_instances as usize, max: MAX_FUR_INSTANCES });
        }
        Ok(())
    }

    /// Pull every number into range (for data read from a file).
    pub fn sanitized(mut self) -> FurSpec {
        let d = FurSpec::default();
        self.size = if self.size.is_finite() { self.size.clamp(1e-6, 1e6) } else { d.size };
        self.size_variation = if self.size_variation.is_finite() { self.size_variation.clamp(0.0, 1.0) } else { 0.0 };
        self.random_roll = if self.random_roll.is_finite() { self.random_roll.clamp(0.0, 180.0) } else { 0.0 };
        self.max_instances = self.max_instances.min(MAX_FUR_INSTANCES as u32);
        self
    }
}

const ROLL: u64 = 0x40;
const SIZE: u64 = 0x41;

/// The placement of a copy at each strand.
///
/// `points` holds `normals.len()` strands of `points_per_strand` points, root first; `normals` is
/// the surface normal at each root. At most `spec.max_instances` matrices come back (the first
/// strands); strands with a non-finite point are skipped.
pub fn fur_matrices(points: &[Vec3], points_per_strand: usize, normals: &[Vec3], spec: &FurSpec) -> Result<Vec<Mat4>, HairError> {
    spec.validate()?;
    let pps = points_per_strand;
    if pps < 2 {
        return Err(HairError::OutOfRange { what: "points per strand", min: 2.0, max: 256.0, found: pps as f64 });
    }
    if points.len() != normals.len().saturating_mul(pps) {
        return Err(HairError::LengthMismatch { what: "strand points", expected: normals.len().saturating_mul(pps), found: points.len() });
    }
    let count = normals.len().min(spec.max_instances as usize);
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| HairError::OutOfMemory(count.saturating_mul(64)))?;
    for (i, n) in normals.iter().take(count).enumerate() {
        let strand = &points[i * pps..(i + 1) * pps];
        if strand.iter().any(|p| !p.is_finite()) || !n.is_finite() {
            continue;
        }
        let normal = n.try_normalize().unwrap_or(Vec3::Y);
        let length: f32 = strand.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        let y = match spec.align {
            FurAlign::Strand => (strand[pps - 1] - strand[0]).try_normalize().unwrap_or(normal),
            FurAlign::Normal => normal,
        };
        // +Z leans toward the surface normal; where the strand lies along it, any perpendicular.
        let z = (normal - y * normal.dot(y)).try_normalize().unwrap_or_else(|| {
            let other = if y.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
            y.cross(other).normalize_or(Vec3::Z)
        });
        let x = y.cross(z);
        let basis = Quat::from_mat3(&glam::Mat3::from_cols(x, y, z));
        let roll = (rand(spec.seed, i as u64, ROLL) * 2.0 - 1.0) * spec.random_roll.to_radians();
        let variation = 1.0 + (rand(spec.seed, i as u64, SIZE) * 2.0 - 1.0) * spec.size_variation;
        let scale = spec.size * variation * if spec.scale_by_length { length.max(1e-6) } else { 1.0 };
        let m = Mat4::from_scale_rotation_translation(Vec3::splat(scale), basis * Quat::from_rotation_y(roll), strand[0]);
        if m.is_finite() {
            out.push(m);
        }
    }
    Ok(out)
}
