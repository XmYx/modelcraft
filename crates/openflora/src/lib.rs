//! OpenFlora: a procedural plant generator with no interface or scene dependency.
//!
//! [`generate`] grows a plant from [`FloraParams`] and a seed and returns a [`Plant`]: its
//! [`Skeleton`], a bark mesh, grass blades, one leaf mesh with its instances, and [`PlantStats`].
//!
//! - Woody plants (broadleaf, conifer, birch, willow, shrub) grow year by year with a
//!   self-organising model (Palubicki et al., SIGGRAPH 2009): buds read their light from a voxel
//!   grid of shadow values, the extended Borchert–Honda model shares vigour between main axes and
//!   laterals under apical control, shaded branches are shed, radii follow the pipe model
//!   (Shinozaki et al. 1964) with a flared base, and branches sag under their weight.
//! - Palms, grasses and ferns have their own simpler generators.
//! - Geometry: generalised cylinders on rotation-minimising frames with bark-true texture
//!   coordinates, parametric leaf outlines, levels of detail and per-vertex wind weights.
//! - Same parameters and seed give bit-identical output on every platform: the crate has its own
//!   random number generator and its own polynomial sine, cosine, exponential and logarithm.
//! - Everything is bounded: [`limits`] caps ages, internodes, leaves and vertices whatever the
//!   parameters say.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod dmath;
mod growth;
mod leaf;
mod mechanics;
mod monocot;
mod noise;
mod params;
mod rng;
mod shadow;
mod skeleton;
mod tube;

#[cfg(test)]
mod tests;

use glam::{Mat4, Vec2, Vec3};

pub use params::{Envelope, FloraParams, LeafShape, Phyllotaxis, Species};
pub use skeleton::{Skeleton, SkeletonNode};

/// Hard limits that hold whatever the parameters say.
pub mod limits {
    /// Oldest plant, years.
    pub const MAX_AGE_YEARS: u32 = 120;
    /// Default for [`crate::FloraParams::max_internodes`].
    pub const DEFAULT_MAX_INTERNODES: u32 = 60_000;
    /// Most internodes of a woody plant.
    pub const HARD_MAX_INTERNODES: u32 = 200_000;
    /// Default for [`crate::FloraParams::max_leaves`].
    pub const DEFAULT_MAX_LEAVES: u32 = 60_000;
    /// Most leaf instances.
    pub const HARD_MAX_LEAVES: u32 = 400_000;
    /// Most vertices of the wood mesh (the thinnest axes are dropped first).
    pub const MAX_WOOD_VERTICES: usize = 2_500_000;
    /// Most grass blades.
    pub const MAX_BLADES: u32 = 2_000;
    /// Most palm or fern fronds.
    pub const MAX_FRONDS: u32 = 64;
    /// Most leaflets on each side of a frond.
    pub const MAX_LEAFLETS_PER_SIDE: u32 = 120;
}

/// An indexed triangle mesh with one entry per vertex in every buffer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<Vec3>,
    /// Unit normals.
    pub normals: Vec<Vec3>,
    /// Texture coordinates. On wood, `u` runs once around the branch and `v` along it in units
    /// of the local circumference, so a square bark texture keeps its aspect.
    pub uvs: Vec<Vec2>,
    /// Counter-clockwise triangles seen from outside.
    pub indices: Vec<u32>,
    /// Per vertex: [trunk bend weight 0..1, branch sway weight 0..1, phase 0..1].
    pub wind: Vec<[f32; 3]>,
}

impl MeshData {
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    /// True when every buffer has one entry per vertex, the index count is a multiple of three
    /// and every index names a vertex.
    pub fn is_consistent(&self) -> bool {
        let n = self.positions.len();
        self.normals.len() == n
            && self.uvs.len() == n
            && self.wind.len() == n
            && self.indices.len().is_multiple_of(3)
            && self.indices.iter().all(|&i| (i as usize) < n)
    }

    pub(crate) fn append(&mut self, other: &MeshData) {
        let base = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        self.positions.extend_from_slice(&other.positions);
        self.normals.extend_from_slice(&other.normals);
        self.uvs.extend_from_slice(&other.uvs);
        self.wind.extend_from_slice(&other.wind);
        self.indices.extend(other.indices.iter().map(|i| i.saturating_add(base)));
    }
}

/// One leaf: [`Plant::leaf_shape`] placed by `matrix` (rotation and uniform scale; the leaf's +Y
/// is its blade, +Z its upper face).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeafInstance {
    pub matrix: Mat4,
    /// Leaf colour, linear RGB.
    pub tint: [f32; 3],
    /// [trunk bend weight 0..1, branch sway weight 0..1, phase 0..1].
    pub wind: [f32; 3],
}

/// Measurements of a generated plant.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlantStats {
    /// Top of the highest wood, blade or leaf, metres.
    pub height: f32,
    /// Farthest horizontal reach of wood or leaves from the base, metres.
    pub crown_radius: f32,
    /// Radius of the trunk (or of the bundle of stems) at the base, without the flare, metres.
    pub trunk_radius: f32,
    /// Internodes in the skeleton.
    pub internodes: usize,
    /// Leaf instances.
    pub leaves: usize,
    /// Triangles of wood and blades plus leaf instances times the leaf mesh's triangles.
    pub triangles: usize,
    /// Height of the lowest live branch on the trunk (or stems), metres; the plant height when
    /// there is none.
    pub lowest_branch: f32,
    /// Axes rising from the root.
    pub stems: usize,
    /// Growth years simulated.
    pub years: u32,
}

/// The state of a woody plant after one growth year (for diagnostics and tools).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GrowthYear {
    /// Year, from 1.
    pub year: u32,
    /// Live internodes.
    pub internodes: usize,
    /// Internodes grown this year.
    pub added: usize,
    /// Branches shed this year.
    pub shed: usize,
    /// Live buds at the start of the year.
    pub buds: usize,
    /// Mean light exposure Q of those buds.
    pub mean_light: f32,
    /// Highest live node, metres (before sag).
    pub height: f32,
    /// Farthest horizontal reach of a live node, metres.
    pub crown_radius: f32,
    /// Highest branching order present.
    pub max_order: u32,
}

/// A generated plant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plant {
    pub skeleton: Skeleton,
    /// Bark of trunk, branches, stems, palm trunk and frond stalks.
    pub wood: MeshData,
    /// Grass blades (empty for other species).
    pub blades: MeshData,
    /// One leaf in a unit frame, drawn once per entry of `leaves`.
    pub leaf_shape: MeshData,
    pub leaves: Vec<LeafInstance>,
    pub stats: PlantStats,
    /// Year-by-year growth of a woody plant (empty for palm, grass and fern).
    pub history: Vec<GrowthYear>,
}

/// Why a plant could not be generated.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FloraError {
    /// Nothing grew (for example the crown envelope clipped the first shoot).
    #[error("the plant produced no geometry")]
    Empty,
}

/// What a generator hands to the shared mesh and statistics code.
pub(crate) struct Parts {
    pub(crate) skeleton: Skeleton,
    pub(crate) leaves: Vec<LeafInstance>,
    pub(crate) blades: MeshData,
    pub(crate) years: u32,
    pub(crate) history: Vec<GrowthYear>,
}

fn woody(p: &FloraParams, seed: u64) -> Parts {
    let grown = growth::grow(p, seed);
    let mut skeleton = grown.skeleton;
    mechanics::sag(&mut skeleton, p);
    let leaves = leaf::place_leaves(&skeleton, p, seed);
    Parts { skeleton, leaves, blades: MeshData::default(), years: grown.years, history: grown.history }
}

/// Grow a plant. The parameters are sanitised first, so any values are accepted; the same
/// parameters and seed always give the same plant.
pub fn generate(params: &FloraParams, seed: u64) -> Result<Plant, FloraError> {
    let p = params.sanitized();
    let parts = match p.species {
        Species::Palm => monocot::palm(&p, seed),
        Species::Grass => monocot::grass(&p, seed),
        Species::Fern => monocot::fern(&p, seed),
        Species::Broadleaf | Species::Conifer | Species::Birch | Species::Willow | Species::Shrub => woody(&p, seed),
    };
    if parts.skeleton.nodes.len() < 2 {
        return Err(FloraError::Empty);
    }
    let wood = if p.species == Species::Grass {
        MeshData::default()
    } else {
        let height = parts.skeleton.height().max(0.1);
        tube::build_wood(&parts.skeleton, &tube::WoodOptions::from_params(&p, height, seed))
    };
    let leaf_shape = leaf::shape_mesh(p.leaf_shape, p.leaf_width, p.leaf_fold, p.leaf_curl);
    let stats = compute_stats(&parts, &wood, &leaf_shape);
    Ok(Plant { skeleton: parts.skeleton, wood, blades: parts.blades, leaf_shape, leaves: parts.leaves, stats, history: parts.history })
}

fn compute_stats(parts: &Parts, wood: &MeshData, leaf_shape: &MeshData) -> PlantStats {
    let mut height = 0.0f32;
    let mut crown = 0.0f32;
    let mut see = |p: Vec3| {
        if p.is_finite() {
            height = height.max(p.y);
            crown = crown.max(Vec3::new(p.x, 0.0, p.z).length());
        }
    };
    parts.skeleton.nodes.iter().for_each(|n| see(n.position));
    wood.positions.iter().for_each(|&p| see(p));
    parts.blades.positions.iter().for_each(|&p| see(p));
    for l in &parts.leaves {
        let base = l.matrix.w_axis.truncate();
        see(base);
        see(base + l.matrix.y_axis.truncate());
    }
    let skel = &parts.skeleton;
    let lowest_branch = skel
        .nodes
        .iter()
        .filter(|n| n.order == 1 && !n.continues_axis)
        .filter_map(|n| n.parent.and_then(|q| skel.nodes.get(q)))
        .filter(|pn| pn.order == 0 && pn.parent.is_some())
        .map(|pn| pn.position.y)
        .fold(f32::INFINITY, f32::min);
    PlantStats {
        height,
        crown_radius: crown,
        trunk_radius: skel.nodes.first().map_or(0.0, |n| n.radius),
        internodes: skel.nodes.len().saturating_sub(1),
        leaves: parts.leaves.len(),
        triangles: wood.triangle_count() + parts.blades.triangle_count() + parts.leaves.len().saturating_mul(leaf_shape.triangle_count()),
        lowest_branch: if lowest_branch.is_finite() { lowest_branch } else { height },
        stems: skel.nodes.iter().filter(|n| n.parent == Some(0)).count(),
        years: parts.years,
    }
}
