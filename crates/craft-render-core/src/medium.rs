//! Participating media: smoke, fog, steam, dust and fire. A medium is a box in the scene filled
//! with a density (one value, or a sparse grid of values) that absorbs, scatters and emits light.
//!
//! Light transport follows the null-collision formulation: a ray meets tentative collisions at
//! the rate of a bound on the density (the majorant), and at each one the medium's real density
//! decides between a real collision and none.
//!
//! - Free paths: delta tracking (Woodcock et al., "Techniques used in the GEM code for Monte
//!   Carlo neutronics calculations", 1965), in the weighted form that carries all three colour
//!   channels along one path and chooses events by the path's own throughput (Kutz, Habel, Li
//!   and Novák, "Spectral and Decomposition Tracking for Rendering Heterogeneous Volumes", 2017).
//! - Shadow rays: ratio tracking (Novák, Selle and Jarosz, "Residual Ratio Tracking for
//!   Estimating Attenuation in Participating Media", 2014); a closed form for uniform media.
//! - The majorant is piecewise constant on a coarse grid walked cell by cell (Amanatides and
//!   Woo, "A Fast Voxel Traversal Algorithm for Ray Tracing", 1987), so empty space costs
//!   nothing (Szirmay-Kalos et al., "Free Path Sampling in High Resolution Inhomogeneous
//!   Participating Media", 2011).
//! - Scattering direction: Henyey and Greenstein, "Diffuse radiation in the galaxy", 1941.
//! - Background: Novák, Georgiev, Hanika and Jarosz, "Monte Carlo Methods for Volumetric Light
//!   Transport Simulation", 2018; Miller, Georgiev and Jarosz, "A Null-Scattering Path Integral
//!   Formulation of Light Transport", 2019.
//!
//! Emission (fire) is gathered at the tentative collisions; a temperature field colours it as a
//! black body ([`crate::spectrum`]).

use std::f32::consts::PI;
use std::sync::Arc;

use craft_render_bvh::{Aabb, Ray};
use glam::{Affine3A, Mat4, Vec2, Vec3, Vec3A};

use crate::math::{Frame, Rgb};
use crate::medium_detail::Detail;
use crate::sampler::{Sampler, hash_combine, hash32};
use crate::scene::Scene;
use crate::spectrum::{blackbody_color, blackbody_relative};

/// Most media a scene may hold. Every ray looks at each of them, so the list stays short.
pub const MAX_MEDIA: usize = 16;
/// Longest side of a grid, in voxels.
pub const MAX_GRID_SIDE: u32 = 2048;
/// Most voxels a grid may hold, counted in whole blocks of 8 × 8 × 8 (1 GiB of values).
pub const MAX_VOXELS: u64 = 1 << 28;
/// Largest absorption or scattering coefficient, per unit of length and of density.
pub const MAX_COEFFICIENT: f32 = 1e6;
/// Largest value a grid stores.
pub const MAX_GRID_VALUE: f32 = 1e9;
/// Most tentative collisions one ray examines. A ray that needs more is treated as absorbed:
/// without the bound, a grid with one enormous value in an otherwise empty cell would keep a
/// path stepping for hours.
pub const MAX_TRACK_STEPS: u32 = 1 << 16;

/// Side of a block of voxels; blocks that hold only zeros are not stored.
pub const BLOCK: u32 = 8;
const BLOCK_VOXELS: usize = (BLOCK * BLOCK * BLOCK) as usize;
/// Longest side of the coarse grid of majorants.
const MAJORANT_SIDE: u32 = 64;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MediumError {
    #[error("a grid of {0}×{1}×{2} voxels is outside 1..={MAX_GRID_SIDE} per side or holds more than {MAX_VOXELS} voxels")]
    BadGridSize(u32, u32, u32),
    #[error("a grid of {0}×{1}×{2} voxels was given {3} values")]
    WrongValueCount(u32, u32, u32, usize),
    #[error("the box of a medium has no volume or is not a finite placement")]
    BadPlacement,
}

fn clean(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v.min(MAX_GRID_VALUE) } else { 0.0 }
}

/// A grid of non-negative values over a box, stored in blocks of 8 × 8 × 8 voxels. Blocks that
/// hold only zeros take no memory, so a plume of smoke in a large box costs what the plume
/// costs. Values are read between voxel centres by trilinear interpolation; between the outermost
/// centres and the faces of the box the outermost values continue.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    dims: [u32; 3],
    block_dims: [u32; 3],
    /// Per block: one more than its index into `data` (in blocks), or zero for an empty block.
    top: Vec<u32>,
    data: Vec<f32>,
    /// Largest value in each block.
    block_max: Vec<f32>,
    max: f32,
}

impl Grid {
    fn check(dims: [u32; 3]) -> Result<[u32; 3], MediumError> {
        let bad = MediumError::BadGridSize(dims[0], dims[1], dims[2]);
        if dims.iter().any(|d| *d == 0 || *d > MAX_GRID_SIDE) {
            return Err(bad);
        }
        let blocks = dims.map(|d| d.div_ceil(BLOCK));
        let padded = blocks.iter().map(|b| u64::from(*b) * u64::from(BLOCK)).product::<u64>();
        if padded > MAX_VOXELS {
            return Err(bad);
        }
        Ok(blocks)
    }

    /// A grid of `dims` voxels whose voxel `(i, j, k)` holds `value(i, j, k)`. Negative values and
    /// values that are not numbers become zero.
    pub fn from_fn(dims: [u32; 3], mut value: impl FnMut(u32, u32, u32) -> f32) -> Result<Grid, MediumError> {
        let block_dims = Grid::check(dims)?;
        let blocks = block_dims.iter().map(|b| *b as usize).product::<usize>();
        let mut grid = Grid { dims, block_dims, top: vec![0; blocks], data: Vec::new(), block_max: vec![0.0; blocks], max: 0.0 };
        let mut scratch = [0.0f32; BLOCK_VOXELS];
        let mut index = 0usize;
        for bz in 0..block_dims[2] {
            for by in 0..block_dims[1] {
                for bx in 0..block_dims[0] {
                    let mut max = 0.0f32;
                    let mut slots = scratch.iter_mut();
                    for k in bz * BLOCK..(bz + 1) * BLOCK {
                        for j in by * BLOCK..(by + 1) * BLOCK {
                            for i in bx * BLOCK..(bx + 1) * BLOCK {
                                let v = if i < dims[0] && j < dims[1] && k < dims[2] { clean(value(i, j, k)) } else { 0.0 };
                                if let Some(slot) = slots.next() {
                                    *slot = v;
                                }
                                max = max.max(v);
                            }
                        }
                    }
                    if max > 0.0 {
                        grid.data.extend_from_slice(&scratch);
                        let stored = (grid.data.len() / BLOCK_VOXELS) as u32;
                        if let (Some(t), Some(m)) = (grid.top.get_mut(index), grid.block_max.get_mut(index)) {
                            *t = stored;
                            *m = max;
                        }
                        grid.max = grid.max.max(max);
                    }
                    index += 1;
                }
            }
        }
        Ok(grid)
    }

    /// A grid from `values` in rows along x, then y, then z (`values[i + nx · (j + ny · k)]`).
    pub fn from_dense(dims: [u32; 3], values: &[f32]) -> Result<Grid, MediumError> {
        Grid::check(dims)?;
        let expected = dims.iter().map(|d| *d as usize).product::<usize>();
        if values.len() != expected {
            return Err(MediumError::WrongValueCount(dims[0], dims[1], dims[2], values.len()));
        }
        let (nx, ny) = (dims[0] as usize, dims[1] as usize);
        Grid::from_fn(dims, |i, j, k| values.get(i as usize + nx * (j as usize + ny * k as usize)).copied().unwrap_or(0.0))
    }

    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    /// Voxels held in memory (whole blocks that are not empty).
    pub fn stored_voxels(&self) -> usize {
        self.data.len()
    }

    /// The largest value in the grid.
    pub fn max(&self) -> f32 {
        self.max
    }

    /// The grid as it is stored, for a copy on another device (the GPU renderer).
    pub fn parts(&self) -> GridParts<'_> {
        GridParts { dims: self.dims, block_dims: self.block_dims, top: &self.top, data: &self.data }
    }

    fn block_index(&self, bx: u32, by: u32, bz: u32) -> usize {
        bx as usize + self.block_dims[0] as usize * (by as usize + self.block_dims[1] as usize * bz as usize)
    }

    /// The value of voxel `(i, j, k)`; zero outside the grid.
    #[inline]
    pub fn voxel(&self, i: i64, j: i64, k: i64) -> f32 {
        if i < 0 || j < 0 || k < 0 || i >= i64::from(self.dims[0]) || j >= i64::from(self.dims[1]) || k >= i64::from(self.dims[2]) {
            return 0.0;
        }
        let (i, j, k) = (i as u32, j as u32, k as u32);
        let Some(slot) = self.top.get(self.block_index(i / BLOCK, j / BLOCK, k / BLOCK)).copied() else { return 0.0 };
        if slot == 0 {
            return 0.0;
        }
        let within = (i % BLOCK) as usize + BLOCK as usize * ((j % BLOCK) as usize + BLOCK as usize * (k % BLOCK) as usize);
        self.data.get((slot as usize - 1) * BLOCK_VOXELS + within).copied().unwrap_or(0.0)
    }

    /// The value at `p` in the unit cube the grid fills, interpolated between voxel centres.
    #[inline]
    pub fn sample(&self, p: Vec3A) -> f32 {
        let g = p * Vec3A::new(self.dims[0] as f32, self.dims[1] as f32, self.dims[2] as f32) - Vec3A::splat(0.5);
        if !g.is_finite() {
            return 0.0;
        }
        let base = g.floor();
        let f = g - base;
        // Past the outermost voxel centres the outermost voxels' values continue to the faces.
        let pair = |v: f32, n: u32| {
            let last = i64::from(n) - 1;
            ((v as i64).clamp(0, last), (v as i64).saturating_add(1).clamp(0, last))
        };
        let ((i0, i1), (j0, j1), (k0, k1)) = (pair(base.x, self.dims[0]), pair(base.y, self.dims[1]), pair(base.z, self.dims[2]));
        let mut acc = 0.0;
        for (k, wz) in [(k0, 1.0 - f.z), (k1, f.z)] {
            for (j, wy) in [(j0, 1.0 - f.y), (j1, f.y)] {
                let w = wy * wz;
                if w > 0.0 {
                    acc += w * (self.voxel(i0, j, k) * (1.0 - f.x) + self.voxel(i1, j, k) * f.x);
                }
            }
        }
        acc
    }

    /// An upper bound of [`Grid::sample`] over the part `lo..hi` of the unit cube: the largest
    /// value of every block that an interpolation inside the part can read.
    pub fn max_in(&self, lo: Vec3A, hi: Vec3A) -> f32 {
        if !lo.is_finite() || !hi.is_finite() {
            return self.max;
        }
        let mut range = [(0u32, 0u32); 3];
        for (a, r) in range.iter_mut().enumerate() {
            let n = self.dims[a] as f32;
            // Interpolation at x reads the voxels floor(x·n − ½) and the one after it.
            let first = (lo[a] * n - 0.5).floor().clamp(0.0, n - 1.0) as u32;
            let last = ((hi[a] * n - 0.5).floor() + 1.0).clamp(0.0, n - 1.0) as u32;
            *r = (first / BLOCK, last.max(first) / BLOCK);
        }
        let mut max = 0.0f32;
        for bz in range[2].0..=range[2].1 {
            for by in range[1].0..=range[1].1 {
                for bx in range[0].0..=range[0].1 {
                    max = max.max(self.block_max.get(self.block_index(bx, by, bz)).copied().unwrap_or(self.max));
                }
            }
        }
        max
    }
}

/// A grid as it is stored: blocks of [`BLOCK`]³ voxels in x, then y, then z order; `top` holds,
/// per block, one more than its index into `data` (in blocks of [`BLOCK`]³ values, x fastest),
/// or zero for an empty block.
#[derive(Clone, Copy, Debug)]
pub struct GridParts<'a> {
    pub dims: [u32; 3],
    pub block_dims: [u32; 3],
    pub top: &'a [u32],
    pub data: &'a [f32],
}

/// A quantity over the box of a medium: the same everywhere, or a grid.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Uniform(f32),
    Grid(Arc<Grid>),
}

impl Field {
    /// The value at `p` in the unit cube.
    #[inline]
    pub fn at(&self, p: Vec3A) -> f32 {
        match self {
            Field::Uniform(v) => *v,
            Field::Grid(g) => g.sample(p),
        }
    }

    fn max_in(&self, lo: Vec3A, hi: Vec3A) -> f32 {
        match self {
            Field::Uniform(v) => *v,
            Field::Grid(g) => g.max_in(lo, hi),
        }
    }

    fn dims(&self) -> [u32; 3] {
        match self {
            Field::Uniform(_) => [1; 3],
            Field::Grid(g) => g.dims(),
        }
    }

    fn sanitized(&self) -> Field {
        match self {
            Field::Uniform(v) => Field::Uniform(clean(*v)),
            Field::Grid(g) => Field::Grid(g.clone()),
        }
    }
}

/// A medium as the user describes it. Lengths are scene units; coefficients are per scene unit
/// at a density of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Medium {
    /// Places the unit cube `0..1` in the world: the box the medium fills.
    pub placement: Mat4,
    pub density: Field,
    /// Light absorbed per unit of length (and of density), by colour channel.
    pub absorption: Vec3,
    /// Light scattered per unit of length (and of density), by colour channel.
    pub scattering: Vec3,
    /// Mean cosine of the scattering angle: 0 scatters evenly, towards 1 mostly forwards (water
    /// droplets are near 0.85), below 0 backwards.
    pub anisotropy: f32,
    /// Radiance emitted per unit of length where `flame` is one.
    pub emission: Vec3,
    /// Where the medium glows (fire). Zero everywhere means no glow.
    pub flame: Field,
    /// Temperature in kelvin; when present, the glow takes the colour of a black body at the
    /// local temperature.
    pub temperature: Option<Field>,
    /// With a temperature field: the temperature whose glow has the brightness `emission`
    /// states, hotter parts being brighter and cooler ones darker as Planck's law says. Zero
    /// uses the black-body colour alone, at the same brightness everywhere.
    pub blackbody_reference: f32,
    /// The glow is also among the scene's lights (point lights that add up to it), so a path
    /// gathers it only where sampling the lights could not have found it: straight from the
    /// camera and by way of mirrors and clear glass.
    pub sampled: bool,
    /// Finer detail than the density's voxels hold, carved into it as it is traced.
    pub detail: Option<Detail>,
}

impl Medium {
    /// A medium that fills the box from `min` to `max` with scattering fog of density one.
    pub fn in_box(min: Vec3, max: Vec3) -> Medium {
        Medium {
            placement: Mat4::from_translation(min) * Mat4::from_scale(max - min),
            density: Field::Uniform(1.0),
            absorption: Vec3::ZERO,
            scattering: Vec3::ONE,
            anisotropy: 0.0,
            emission: Vec3::ZERO,
            flame: Field::Uniform(0.0),
            temperature: None,
            blackbody_reference: 0.0,
            sampled: false,
            detail: None,
        }
    }
}

fn coefficient(c: Vec3) -> Vec3A {
    Vec3A::from(c.to_array().map(|v| if v.is_finite() { v.clamp(0.0, MAX_COEFFICIENT) } else { 0.0 }))
}

/// A medium ready to render: its box, cleaned coefficients and the grid of majorants.
#[derive(Clone, Debug)]
pub struct Volume {
    to_local: Affine3A,
    pub bounds: Aabb,
    density: Field,
    absorption: Vec3A,
    scattering: Vec3A,
    anisotropy: f32,
    emission: Vec3A,
    flame: Field,
    temperature: Option<Field>,
    blackbody_reference: f32,
    sampled: bool,
    detail: Option<Detail>,
    /// The object it stands for, for light linking (`None`: every light reaches it).
    pub(crate) object: Option<u32>,
    emissive: bool,
    majorant_dims: [u32; 3],
    /// Rate of tentative collisions per unit of length in each coarse cell: at least the largest
    /// extinction any channel can have there.
    rates: Vec<f32>,
}

/// A volume as it is prepared for rendering, for a copy on another device (the GPU renderer).
#[derive(Clone, Copy, Debug)]
pub struct VolumeParts<'a> {
    /// From the world to the unit cube the medium fills.
    pub to_local: Affine3A,
    pub density: &'a Field,
    pub absorption: Vec3A,
    pub scattering: Vec3A,
    pub anisotropy: f32,
    pub emission: Vec3A,
    pub flame: &'a Field,
    pub temperature: Option<&'a Field>,
    pub blackbody_reference: f32,
    /// Whether the glow is also among the scene's lights.
    pub sampled: bool,
    pub detail: Option<Detail>,
    /// The object it stands for, for light linking.
    pub object: Option<u32>,
    /// Whether the medium glows anywhere.
    pub emissive: bool,
    pub majorant_dims: [u32; 3],
    /// Rate of tentative collisions per coarse cell, x fastest.
    pub rates: &'a [f32],
}

impl Volume {
    /// The prepared volume as it is stored (see [`VolumeParts`]).
    pub fn parts(&self) -> VolumeParts<'_> {
        VolumeParts {
            to_local: self.to_local,
            density: &self.density,
            absorption: self.absorption,
            scattering: self.scattering,
            anisotropy: self.anisotropy,
            emission: self.emission,
            flame: &self.flame,
            temperature: self.temperature.as_ref(),
            blackbody_reference: self.blackbody_reference,
            sampled: self.sampled,
            detail: self.detail,
            object: self.object,
            emissive: self.emissive,
            majorant_dims: self.majorant_dims,
            rates: &self.rates,
        }
    }

    pub fn new(medium: &Medium) -> Result<Volume, MediumError> {
        let m = medium.placement;
        let det = m.determinant();
        if !m.is_finite() || !det.is_finite() || det.abs() < 1e-30 {
            return Err(MediumError::BadPlacement);
        }
        let to_world = Affine3A::from_mat4(m);
        let to_local = to_world.inverse();
        if !to_local.is_finite() {
            return Err(MediumError::BadPlacement);
        }
        let mut bounds = Aabb::default();
        for corner in 0..8u32 {
            let c = Vec3A::new((corner & 1) as f32, ((corner >> 1) & 1) as f32, ((corner >> 2) & 1) as f32);
            bounds.grow(to_world.transform_point3a(c));
        }
        if !bounds.is_finite() {
            return Err(MediumError::BadPlacement);
        }
        let absorption = coefficient(medium.absorption);
        let scattering = coefficient(medium.scattering);
        let emission = coefficient(medium.emission);
        let flame = medium.flame.sanitized();
        let emissive = emission.max_element() > 0.0 && flame.max_in(Vec3A::ZERO, Vec3A::ONE) > 0.0;
        let temperature = medium.temperature.as_ref().map(Field::sanitized);
        let density = medium.density.sanitized();
        let anisotropy = if medium.anisotropy.is_finite() { medium.anisotropy.clamp(-0.99, 0.99) } else { 0.0 };
        let blackbody_reference = if medium.blackbody_reference.is_finite() { medium.blackbody_reference.max(0.0) } else { 0.0 };

        // The coarse grid: one cell per block of the finest field, at most MAJORANT_SIDE a side.
        let mut majorant_dims = [1u32; 3];
        for (a, d) in majorant_dims.iter_mut().enumerate() {
            let finest = density.dims()[a].max(if emissive { flame.dims()[a] } else { 1 });
            *d = finest.div_ceil(BLOCK).clamp(1, MAJORANT_SIDE);
        }
        // Where the medium glows, tentative collisions come at least every other voxel of the
        // flame (and a few times across the box), so that the glow is seen in all its detail
        // even where there is no smoke to stop the ray.
        let axes = [to_world.matrix3.x_axis.length(), to_world.matrix3.y_axis.length(), to_world.matrix3.z_axis.length()];
        let shortest = axes.iter().copied().fold(f32::INFINITY, f32::min).max(1e-30);
        let mut glow_rate = 4.0 / shortest;
        for (a, edge) in axes.iter().enumerate() {
            glow_rate = glow_rate.max(0.5 * flame.dims()[a] as f32 / edge.max(1e-30));
        }
        let glow_rate = if emissive && glow_rate.is_finite() { glow_rate.min(MAX_COEFFICIENT) } else { 0.0 };
        let extinction = (absorption + scattering).max_element();
        let detail = medium.detail.as_ref().and_then(Detail::sanitized);
        let cells = majorant_dims.iter().map(|d| *d as usize).product::<usize>();
        let mut rates = Vec::with_capacity(cells);
        let size = Vec3A::new(majorant_dims[0] as f32, majorant_dims[1] as f32, majorant_dims[2] as f32);
        for z in 0..majorant_dims[2] {
            for y in 0..majorant_dims[1] {
                for x in 0..majorant_dims[0] {
                    let lo = Vec3A::new(x as f32, y as f32, z as f32) / size;
                    let hi = Vec3A::new(x as f32 + 1.0, y as f32 + 1.0, z as f32 + 1.0) / size;
                    let most = density.max_in(lo, hi);
                    let mut rate = detail.as_ref().map_or(most, |d| d.most_left(most)) * extinction;
                    if glow_rate > 0.0 && flame.max_in(lo, hi) > 0.0 {
                        rate = rate.max(glow_rate);
                    }
                    rates.push(if rate.is_finite() { rate.max(0.0) } else { 0.0 });
                }
            }
        }
        Ok(Volume {
            to_local,
            bounds,
            density,
            absorption,
            scattering,
            anisotropy,
            emission,
            flame,
            temperature,
            blackbody_reference,
            sampled: medium.sampled,
            detail,
            object: None,
            emissive,
            majorant_dims,
            rates,
        })
    }

    /// Whether the density is the same everywhere (so attenuation has a closed form).
    pub fn is_uniform(&self) -> bool {
        matches!(self.density, Field::Uniform(_)) && self.detail.is_none()
    }

    /// Absorption and scattering coefficients at `local` (a point of the unit cube).
    #[inline]
    fn coefficients(&self, local: Vec3A) -> (Rgb, Rgb) {
        let mut d = self.density.at(local);
        if let Some(detail) = &self.detail {
            d = detail.carve(d, local);
        }
        (self.absorption * d, self.scattering * d)
    }

    /// Radiance emitted per unit of length at `local`.
    #[inline]
    fn glow(&self, local: Vec3A) -> Rgb {
        let f = self.flame.at(local);
        if f <= 0.0 {
            return Vec3A::ZERO;
        }
        let tint = match &self.temperature {
            None => Vec3A::ONE,
            Some(t) if self.blackbody_reference > 0.0 => blackbody_relative(t.at(local), self.blackbody_reference),
            Some(t) => blackbody_color(t.at(local)),
        };
        self.emission * tint * f
    }

    fn rate(&self, cell: [i32; 3]) -> f32 {
        let d = self.majorant_dims;
        let i = cell[0] as usize + d[0] as usize * (cell[1] as usize + d[1] as usize * cell[2] as usize);
        self.rates.get(i).copied().unwrap_or(0.0)
    }
}

/// A small generator for the long, cheap sequences of numbers that tracking needs (a Weyl
/// sequence through a mixing function). It is seeded from the path's own sampler, so renders stay
/// repeatable. Subsurface walks ([`crate::subsurface`]) draw from it too.
pub(crate) struct Rng(u32);

impl Rng {
    pub(crate) fn new(sampler: &mut Sampler) -> Rng {
        let u = sampler.next2();
        Rng(hash_combine(u.x.to_bits(), u.y.to_bits()))
    }
    #[inline]
    pub(crate) fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9);
        (hash32(self.0) >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

/// The tentative collisions of one ray with one medium, in order along the ray.
struct Stream<'a> {
    volume: &'a Volume,
    /// The ray in the medium's unit cube; the parameter is the world's.
    origin: Vec3A,
    dir: Vec3A,
    t: f32,
    end: f32,
    cell: [i32; 3],
    step: [i32; 3],
    next: [f32; 3],
    delta: [f32; 3],
    cell_end: f32,
    rate: f32,
}

impl<'a> Stream<'a> {
    /// The part of `ray` up to `limit` that lies inside `volume`, or `None` when it misses.
    fn new(volume: &'a Volume, ray: &Ray, limit: f32) -> Option<Stream<'a>> {
        let origin = volume.to_local.transform_point3a(ray.origin);
        let dir = volume.to_local.transform_vector3a(ray.dir);
        if !origin.is_finite() || !dir.is_finite() {
            return None;
        }
        let (mut t0, mut t1) = (ray.tmin.max(0.0), limit.min(ray.tmax));
        for a in 0..3 {
            if dir[a].abs() < 1e-30 {
                if !(0.0..=1.0).contains(&origin[a]) {
                    return None;
                }
                continue;
            }
            let (near, far) = ((0.0 - origin[a]) / dir[a], (1.0 - origin[a]) / dir[a]);
            t0 = t0.max(near.min(far));
            t1 = t1.min(near.max(far));
        }
        // A NaN from a degenerate ray also counts as a miss.
        if t0.is_nan() || t1.is_nan() || t1 <= t0 {
            return None;
        }
        let dims = volume.majorant_dims;
        // The cell is found a little inside the box, where rounding cannot put it outside.
        let inside = t0 + (t1 - t0).min(1.0) * 1e-4;
        let (mut cell, mut step, mut next, mut delta) = ([0i32; 3], [0i32; 3], [f32::INFINITY; 3], [f32::INFINITY; 3]);
        for a in 0..3 {
            let n = dims[a] as f32;
            let g = (origin[a] + dir[a] * inside) * n;
            cell[a] = (g.floor() as i32).clamp(0, dims[a] as i32 - 1);
            let dg = dir[a] * n;
            if dg.abs() > 1e-30 {
                step[a] = if dg > 0.0 { 1 } else { -1 };
                let boundary = if dg > 0.0 { cell[a] as f32 + 1.0 } else { cell[a] as f32 };
                next[a] = (boundary / n - origin[a]) / dir[a];
                delta[a] = 1.0 / dg.abs();
            }
        }
        let cell_end = next[0].min(next[1]).min(next[2]).min(t1);
        Some(Stream { volume, origin, dir, t: t0, end: t1, cell, step, next, delta, cell_end, rate: volume.rate(cell) })
    }

    /// The point of the unit cube at parameter `t`.
    #[inline]
    fn local(&self, t: f32) -> Vec3A {
        self.origin + self.dir * t
    }

    /// The next tentative collision, or `None` when the ray has left the medium.
    fn advance(&mut self, rng: &mut Rng) -> Option<f32> {
        loop {
            if self.t >= self.end {
                return None;
            }
            if self.rate > 0.0 {
                // Distances between collisions are exponential; a step that crosses into the next
                // cell is drawn again there, which is exact because the process has no memory.
                let dt = -(1.0 - rng.next()).ln() / self.rate;
                if self.t + dt < self.cell_end {
                    self.t += dt;
                    return Some(self.t);
                }
            }
            self.t = self.t.max(self.cell_end);
            if self.t >= self.end {
                return None;
            }
            let a = if self.next[0] <= self.next[1] && self.next[0] <= self.next[2] {
                0
            } else if self.next[1] <= self.next[2] {
                1
            } else {
                2
            };
            self.cell[a] += self.step[a];
            if self.step[a] == 0 || self.cell[a] < 0 || self.cell[a] >= self.volume.majorant_dims[a] as i32 {
                self.t = self.end;
                return None;
            }
            self.next[a] += self.delta[a];
            self.cell_end = self.next[0].min(self.next[1]).min(self.next[2]).min(self.end);
            self.rate = self.volume.rate(self.cell);
        }
    }
}

/// What happened to a ray on its way to the nearest surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tracked {
    /// It reached the surface (or left the scene).
    Through,
    /// It was absorbed.
    Absorbed,
    /// It was scattered at `p`, at distance `t`, by a medium with this `anisotropy`; `albedo` is
    /// the share of the light met there that is scattered on, and `object` the object the medium
    /// stands for (light linking).
    Scatter { p: Vec3A, t: f32, anisotropy: f32, albedo: Rgb, object: Option<u32> },
}

/// Follow `ray` through the scene's media up to `limit` (the distance of the nearest surface).
/// `beta`, the path's throughput, is multiplied by what the media do to it on the way, and the
/// glow met on the way, already weighted by the throughput, is added to `glow`. `by_chance` says
/// that light sampling could not have found that glow; without it, media whose glow is among the
/// scene's lights ([`Medium::sampled`]) add none.
pub fn track(scene: &Scene, ray: &Ray, limit: f32, sampler: &mut Sampler, beta: &mut Rgb, glow: &mut Rgb, by_chance: bool) -> Tracked {
    let mut rng = Rng::new(sampler);
    let mut streams: [Option<Stream<'_>>; MAX_MEDIA] = [const { None }; MAX_MEDIA];
    let mut pending = [f32::INFINITY; MAX_MEDIA];
    let mut any = false;
    for ((volume, slot), t) in scene.media.iter().zip(streams.iter_mut()).zip(pending.iter_mut()) {
        if let Some(mut s) = Stream::new(volume, ray, limit)
            && let Some(first) = s.advance(&mut rng)
        {
            *t = first;
            *slot = Some(s);
            any = true;
        }
    }
    if !any {
        return Tracked::Through;
    }
    // Media may overlap: their collisions are independent, so the nearest pending one comes next.
    for _ in 0..MAX_TRACK_STEPS {
        let mut nearest = 0usize;
        let mut t = f32::INFINITY;
        for (i, p) in pending.iter().enumerate() {
            if *p < t {
                t = *p;
                nearest = i;
            }
        }
        if !t.is_finite() {
            return Tracked::Through;
        }
        let Some(stream) = streams.get_mut(nearest).and_then(Option::as_mut) else { return Tracked::Through };
        let volume = stream.volume;
        let local = stream.local(t);
        let (absorb, scatter) = volume.coefficients(local);
        let rate = stream.rate;
        if volume.emissive && (by_chance || !volume.sampled) {
            *glow += *beta * volume.glow(local) / rate;
        }
        let null = (Vec3A::splat(rate) - absorb - scatter).max(Vec3A::ZERO);
        // A real scattering or no collision, chosen by what each would leave of the path's light
        // summed over the channels; absorption is carried in the weights.
        let (ws, wn) = (beta.dot(scatter), beta.dot(null));
        let sum = ws + wn;
        if sum.is_nan() || sum <= 0.0 {
            *beta = Vec3A::ZERO;
            return Tracked::Absorbed;
        }
        if rng.next() * sum < ws {
            *beta *= scatter * (sum / (ws * rate));
            let total = absorb + scatter;
            let albedo = Vec3A::select(total.cmpgt(Vec3A::ZERO), scatter / total, Vec3A::ZERO);
            return Tracked::Scatter { p: ray.origin + ray.dir * t, t, anisotropy: volume.anisotropy, albedo, object: volume.object };
        }
        *beta *= null * (sum / (wn * rate));
        if let Some(p) = pending.get_mut(nearest) {
            *p = stream.advance(&mut rng).unwrap_or(f32::INFINITY);
        }
    }
    *beta = Vec3A::ZERO;
    Tracked::Absorbed
}

/// The share of light, by channel, that the scene's media let through from `origin` along `dir`
/// over `distance` (surfaces are not looked at).
pub fn transmittance(scene: &Scene, origin: Vec3A, dir: Vec3A, distance: f32, sampler: &mut Sampler) -> Rgb {
    let ray = Ray { origin, dir, tmin: 0.0, tmax: distance };
    let mut through = Vec3A::ONE;
    let mut rng: Option<Rng> = None;
    for volume in &scene.media {
        let Some(mut stream) = Stream::new(volume, &ray, distance) else { continue };
        if let Field::Uniform(density) = volume.density {
            // Beer–Lambert law.
            let depth = (volume.absorption + volume.scattering) * (density * (stream.end - stream.t));
            through *= Vec3A::new((-depth.x).exp(), (-depth.y).exp(), (-depth.z).exp());
            continue;
        }
        let rng = rng.get_or_insert_with(|| Rng::new(sampler));
        let mut steps = 0u32;
        while let Some(t) = stream.advance(rng) {
            steps += 1;
            if steps > MAX_TRACK_STEPS {
                return Vec3A::ZERO;
            }
            let (absorb, scatter) = volume.coefficients(stream.local(t));
            through *= (Vec3A::ONE - (absorb + scatter) / stream.rate).max(Vec3A::ZERO);
            let most = through.max_element();
            if most.is_nan() || most <= 0.0 {
                return Vec3A::ZERO;
            }
            // Nearly opaque: stop at random rather than refine a value close to zero.
            if most < 0.05 {
                let keep = most / 0.05;
                if rng.next() >= keep {
                    return Vec3A::ZERO;
                }
                through /= keep;
            }
        }
    }
    through
}

/// The Henyey–Greenstein phase function for the cosine between the direction light travels in
/// and the direction it is scattered to; also the density of [`sample_phase`].
#[inline]
pub fn phase(cos: f32, g: f32) -> f32 {
    let d = (1.0 + g * g - 2.0 * g * cos).max(1e-8);
    (1.0 - g * g) / (4.0 * PI * d * d.sqrt())
}

/// A direction scattered from light travelling along `dir`, drawn in proportion to [`phase`].
#[inline]
pub fn sample_phase(dir: Vec3A, g: f32, u: Vec2) -> Vec3A {
    let cos = if g.abs() < 1e-3 {
        1.0 - 2.0 * u.x
    } else {
        let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * u.x);
        ((1.0 + g * g - s * s) / (2.0 * g)).clamp(-1.0, 1.0)
    };
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let phi = 2.0 * PI * u.y;
    Frame::new(dir).to_world(Vec3A::new(sin * phi.cos(), sin * phi.sin(), cos)).normalize_or(dir)
}
