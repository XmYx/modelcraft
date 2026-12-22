//! Sparse voxel volumes: a signed distance (negative inside) or a fog density on a regular lattice,
//! stored in blocks of 8 × 8 × 8 voxels ("leaves") so that empty space costs nothing.
//!
//! The layout follows the leaf level of a sparse volume tree as described in Museth, "VDB:
//! High-Resolution Sparse Volumes with Dynamic Topology" (ACM TOG 32(3), 2013): voxel `(i, j, k)`
//! sits at `origin + voxel × (i, j, k)` in the object's space (index points are voxel centres),
//! leaf `[a, b, c]` holds voxels `8a..8a+8` along x (and likewise along y and z), with x varying
//! fastest inside a leaf. A voxel outside every stored leaf holds the background: for a signed
//! distance the band width (outside), for fog zero. A signed-distance volume stores its narrow
//! band and its interior, so the sign is right everywhere. A reader or writer of a sparse volume
//! file maps its leaves one to one onto [`SparseGrid::leaves`] and [`SparseGrid::from_parts`]
//! (an all-inside leaf may become a tile there).
//!
//! The operations:
//! - [`from_mesh`]: a closed mesh as a signed distance (nearest point of the surface for the
//!   distance, the parity of ray crossings for the sign) or as fog (filled, or a shell).
//! - [`combine`]: union, subtract, intersect; on signed distances the minimum and maximum, joined
//!   over a smooth radius by the polynomial smooth minimum; on fog the maximum, the product with
//!   what the other leaves (`a × (1 − b)`) and the minimum.
//! - [`smooth`]: a Gaussian (`1 2 1` / 4) or mean (`1 1 1` / 3) filter along each axis in turn.
//! - [`offset`]: dilate or erode a signed distance by a distance (within its band).
//! - [`noise`]: fractal value noise added to a signed distance or multiplied into fog.
//! - [`billow`]: a signed distance grown into billows of gradient noise and turned into fog.
//! - [`to_mesh`]: the iso-surface, meshed by marching tetrahedra ([`crate::implicit::surface_nets`]),
//!   optionally reduced where it is flat ([`crate::decimate`]).
//! - [`resample`] and [`convert`]: another voxel size, the other kind.
//!
//! Every operation is bounded: a volume covers at most [`MAX_VOXELS`] voxels (counted in whole
//! leaves of the box it fills) and voxel indices stay within ±[`MAX_INDEX`]; a request beyond
//! that is refused with an error that says to use a larger voxel size.

use std::collections::{BTreeMap, BTreeSet};

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::bvh::TriBvh;
use crate::implicit::{Blend, smooth_min, surface_nets};
use crate::{OpError, PolyMesh};

/// Side of a leaf, in voxels.
pub const LEAF: i32 = 8;
/// Voxels in one leaf.
pub const LEAF_VOXELS: usize = 512;
/// Most voxels one volume or operation covers, counted in whole leaves (64 MiB of values).
pub const MAX_VOXELS: u64 = 1 << 24;
/// Most leaves one volume holds.
pub const MAX_LEAVES: usize = (MAX_VOXELS / LEAF_VOXELS as u64) as usize;
/// Largest voxel index along an axis, either way.
pub const MAX_INDEX: i32 = 1 << 20;
/// Smallest and largest voxel size.
pub const MIN_VOXEL: f32 = 1e-5;
pub const MAX_VOXEL: f32 = 1e5;
/// Band of a signed distance, in voxels: the usual one and the widest.
pub const DEFAULT_BAND: f32 = 3.0;
pub const MAX_BAND: f32 = 32.0;
/// Most passes of a smoothing filter.
pub const MAX_ITERATIONS: u32 = 32;
/// Largest fog density stored.
pub const MAX_DENSITY: f32 = 1e6;
/// Widest smooth join of a boolean, in object units.
pub const MAX_SMOOTH: f32 = 1e4;

/// What the values of a volume are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridClass {
    /// Signed distance to a surface: negative inside, clamped to the band.
    #[default]
    Sdf,
    /// Density of a fog, zero or more.
    Fog,
}

impl GridClass {
    pub fn name(self) -> &'static str {
        match self {
            GridClass::Sdf => "sdf",
            GridClass::Fog => "fog",
        }
    }
}

/// The weights a smoothing pass gives a voxel and its two neighbours along an axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    /// `1 2 1` / 4: a small Gaussian (binomial) kernel.
    #[default]
    Gaussian,
    /// `1 1 1` / 3: three passes make the mean of the 3 × 3 × 3 neighbourhood.
    Mean,
}

/// One leaf: 8 × 8 × 8 values, x fastest.
pub type Leaf = Box<[f32; LEAF_VOXELS]>;

/// A sparse volume (see the module documentation).
#[derive(Clone, Debug, PartialEq)]
pub struct SparseGrid {
    class: GridClass,
    voxel: f32,
    origin: Vec3,
    background: f32,
    leaves: BTreeMap<[i32; 3], Leaf>,
}

impl Default for SparseGrid {
    fn default() -> SparseGrid {
        SparseGrid { class: GridClass::Sdf, voxel: 0.1, origin: Vec3::ZERO, background: 0.1 * DEFAULT_BAND, leaves: BTreeMap::new() }
    }
}

/// The slot of voxel `(x, y, z)` inside its leaf.
#[inline]
fn slot(x: usize, y: usize, z: usize) -> usize {
    (z * LEAF as usize + y) * LEAF as usize + x
}

fn clean(class: GridClass, background: f32, v: f32) -> f32 {
    match class {
        GridClass::Sdf => {
            if v.is_finite() {
                v.clamp(-background, background)
            } else {
                background
            }
        }
        GridClass::Fog => {
            if v.is_finite() && v > 0.0 {
                v.min(MAX_DENSITY)
            } else {
                0.0
            }
        }
    }
}

/// Whether a leaf holds only the background (so it need not be stored).
fn is_background(class: GridClass, background: f32, leaf: &[f32; LEAF_VOXELS]) -> bool {
    match class {
        GridClass::Sdf => leaf.iter().all(|v| *v >= background),
        GridClass::Fog => leaf.iter().all(|v| *v <= 0.0),
    }
}

fn check_voxel(voxel: f32) -> Result<f32, OpError> {
    if voxel.is_finite() && (MIN_VOXEL..=MAX_VOXEL).contains(&voxel) {
        Ok(voxel)
    } else {
        Err(OpError::Invalid(format!("the voxel size must be between {MIN_VOXEL} and {MAX_VOXEL}")))
    }
}

fn too_large(voxels: u64) -> OpError {
    OpError::Invalid(format!("the volume would cover {voxels} voxels, more than the limit of {MAX_VOXELS}; use a larger voxel size"))
}

fn too_far() -> OpError {
    OpError::Invalid("the volume would reach too far from its origin; use a larger voxel size".into())
}

/// The voxel box from `lo` to `hi` (index space, rounded outwards), checked against [`MAX_INDEX`].
fn index_box(lo: Vec3, hi: Vec3) -> Result<([i32; 3], [i32; 3]), OpError> {
    let (a, b) = (lo.floor(), hi.ceil());
    let limit = MAX_INDEX as f32;
    if !a.is_finite() || !b.is_finite() || a.abs().max_element() > limit || b.abs().max_element() > limit {
        return Err(too_far());
    }
    let a = [a.x as i32, a.y as i32, a.z as i32];
    let b = [b.x as i32, b.y as i32, b.z as i32];
    Ok(([a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])], [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])]))
}

/// The leaves covering a voxel box, checked against [`MAX_LEAVES`].
fn leaf_box(lo: [i32; 3], hi: [i32; 3]) -> Result<([i32; 3], [i32; 3]), OpError> {
    if lo.iter().zip(hi.iter()).any(|(l, h)| l > h || *l < -MAX_INDEX || *h > MAX_INDEX) {
        return Err(too_far());
    }
    let (klo, khi) = (lo.map(|v| v >> 3), hi.map(|v| v >> 3));
    let count: u64 = (0..3).map(|a| (i64::from(khi[a]) - i64::from(klo[a]) + 1) as u64).product();
    if count > MAX_LEAVES as u64 {
        return Err(too_large(count.saturating_mul(LEAF_VOXELS as u64)));
    }
    Ok((klo, khi))
}

impl SparseGrid {
    /// An empty volume. `background` is the band width of a signed distance (in object units,
    /// more than zero and at most [`MAX_BAND`] voxels); fog ignores it.
    pub fn new(class: GridClass, voxel: f32, origin: Vec3, background: f32) -> Result<SparseGrid, OpError> {
        let voxel = check_voxel(voxel)?;
        if !origin.is_finite() || origin.abs().max_element() > 1e7 {
            return Err(OpError::Invalid("the origin of the volume is out of range".into()));
        }
        let background = match class {
            GridClass::Sdf => {
                if background.is_finite() && background > 0.0 && background <= voxel * MAX_BAND * 1.001 {
                    background
                } else {
                    return Err(OpError::Invalid(format!("the band of a signed-distance volume must be more than 0 and at most {MAX_BAND} voxels")));
                }
            }
            GridClass::Fog => 0.0,
        };
        Ok(SparseGrid { class, voxel, origin, background, leaves: BTreeMap::new() })
    }

    /// A volume from its parts (a file reader's way in): every value is cleaned (not a number:
    /// the background; a distance clamped to the band; fog at least zero), a leaf listed twice
    /// or out of range is refused, and leaves that hold only the background are dropped.
    pub fn from_parts(class: GridClass, voxel: f32, origin: Vec3, background: f32, leaves: Vec<([i32; 3], Leaf)>) -> Result<SparseGrid, OpError> {
        let mut g = SparseGrid::new(class, voxel, origin, background)?;
        if leaves.len() > MAX_LEAVES {
            return Err(too_large((leaves.len() as u64).saturating_mul(LEAF_VOXELS as u64)));
        }
        let (class, bg) = (g.class, g.background);
        for (key, mut leaf) in leaves {
            if key.iter().any(|c| c.abs() > MAX_INDEX / LEAF) {
                return Err(too_far());
            }
            for v in leaf.iter_mut() {
                *v = clean(class, bg, *v);
            }
            if g.leaves.insert(key, leaf).is_some() {
                return Err(OpError::Invalid("a leaf of the volume is listed twice".into()));
            }
        }
        g.leaves.retain(|_, l| !is_background(class, bg, l));
        Ok(g)
    }

    pub fn class(&self) -> GridClass {
        self.class
    }
    pub fn voxel(&self) -> f32 {
        self.voxel
    }
    pub fn origin(&self) -> Vec3 {
        self.origin
    }
    /// The value of every voxel outside the stored leaves.
    pub fn background(&self) -> f32 {
        self.background
    }
    pub fn leaf_count(&self) -> usize {
        self.leaves.len()
    }
    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }
    /// The stored leaves by their leaf coordinate (voxel index divided by 8, rounded down).
    pub fn leaves(&self) -> impl Iterator<Item = (&[i32; 3], &[f32; LEAF_VOXELS])> {
        self.leaves.iter().map(|(k, l)| (k, &**l))
    }
    /// Index space to the object's space.
    pub fn index_to_local(&self) -> Mat4 {
        Mat4::from_translation(self.origin) * Mat4::from_scale(Vec3::splat(self.voxel))
    }
    pub fn heap_bytes(&self) -> usize {
        self.leaves.len() * (LEAF_VOXELS * 4 + 64)
    }

    /// The same settings, no leaves.
    fn with_leaves(&self, leaves: BTreeMap<[i32; 3], Leaf>) -> SparseGrid {
        SparseGrid { class: self.class, voxel: self.voxel, origin: self.origin, background: self.background, leaves }
    }

    /// The position of voxel `idx` in the object's space.
    pub fn local(&self, idx: [i32; 3]) -> Vec3 {
        self.origin + Vec3::new(idx[0] as f32, idx[1] as f32, idx[2] as f32) * self.voxel
    }

    /// The value of voxel `(i, j, k)`.
    pub fn get(&self, i: i32, j: i32, k: i32) -> f32 {
        match self.leaves.get(&[i >> 3, j >> 3, k >> 3]) {
            Some(l) => l[slot((i & 7) as usize, (j & 7) as usize, (k & 7) as usize)],
            None => self.background,
        }
    }

    /// The value at `p` (object space), interpolated trilinearly between voxels.
    pub fn sample(&self, p: Vec3) -> f32 {
        let q = (p - self.origin) / self.voxel;
        if !q.is_finite() || q.abs().max_element() > MAX_INDEX as f32 {
            return self.background;
        }
        let f = q.floor();
        let t = q - f;
        let (i, j, k) = (f.x as i32, f.y as i32, f.z as i32);
        let c = |a: i32, b: i32, d: i32| self.get(i + a, j + b, k + d);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x00 = lerp(c(0, 0, 0), c(1, 0, 0), t.x);
        let x10 = lerp(c(0, 1, 0), c(1, 1, 0), t.x);
        let x01 = lerp(c(0, 0, 1), c(1, 0, 1), t.x);
        let x11 = lerp(c(0, 1, 1), c(1, 1, 1), t.x);
        lerp(lerp(x00, x10, t.y), lerp(x01, x11, t.y), t.z)
    }

    /// The voxels the stored leaves cover (inclusive), or `None` for an empty volume.
    pub fn index_bounds(&self) -> Option<([i32; 3], [i32; 3])> {
        let mut keys = self.leaves.keys();
        let first = *keys.next()?;
        let (mut lo, mut hi) = (first, first);
        for k in keys {
            lo = [lo[0].min(k[0]), lo[1].min(k[1]), lo[2].min(k[2])];
            hi = [hi[0].max(k[0]), hi[1].max(k[1]), hi[2].max(k[2])];
        }
        Some((lo.map(|v| v * LEAF), hi.map(|v| v * LEAF + LEAF - 1)))
    }

    /// The box of the stored leaves' voxels in the object's space.
    pub fn local_bounds(&self) -> Option<(Vec3, Vec3)> {
        let (lo, hi) = self.index_bounds()?;
        Some((self.local(lo), self.local(hi)))
    }

    /// The volume of the voxel box `lo..=hi`, each leaf filled by `fill(leaf, values)` (prefilled
    /// with the background); values are cleaned and background-only leaves dropped.
    fn fill_box(&self, lo: [i32; 3], hi: [i32; 3], mut fill: impl FnMut([i32; 3], &mut [f32; LEAF_VOXELS])) -> Result<SparseGrid, OpError> {
        let (klo, khi) = leaf_box(lo, hi)?;
        let (class, bg) = (self.class, self.background);
        let mut leaves = BTreeMap::new();
        for c in klo[2]..=khi[2] {
            for b in klo[1]..=khi[1] {
                for a in klo[0]..=khi[0] {
                    let key = [a, b, c];
                    let mut leaf: Leaf = Box::new([bg; LEAF_VOXELS]);
                    let values: &mut [f32; LEAF_VOXELS] = &mut leaf;
                    fill(key, values);
                    for v in leaf.iter_mut() {
                        *v = clean(class, bg, *v);
                    }
                    if !is_background(class, bg, &leaf) {
                        leaves.insert(key, leaf);
                    }
                }
            }
        }
        Ok(self.with_leaves(leaves))
    }

    /// Every voxel of the stored leaves (and of the leaves at the offsets `grow` from them) set to
    /// `f(voxel index)`, in a volume whose background is `background` (a signed distance's band
    /// narrows when its values move: see [`offset`]).
    fn remap(&self, background: f32, grow: &[[i32; 3]], f: impl Fn([i32; 3]) -> f32) -> Result<SparseGrid, OpError> {
        let mut keys: BTreeSet<[i32; 3]> = self.leaves.keys().copied().collect();
        for k in self.leaves.keys() {
            for g in grow {
                keys.insert([k[0] + g[0], k[1] + g[1], k[2] + g[2]]);
            }
            if keys.len() > MAX_LEAVES {
                return Err(too_large((keys.len() as u64).saturating_mul(LEAF_VOXELS as u64)));
            }
        }
        let (class, bg) = (self.class, if self.class == GridClass::Fog { 0.0 } else { background });
        let mut leaves = BTreeMap::new();
        for key in keys {
            if key.iter().any(|c| c.abs() > MAX_INDEX / LEAF) {
                continue;
            }
            let mut leaf: Leaf = Box::new([bg; LEAF_VOXELS]);
            for z in 0..LEAF {
                for y in 0..LEAF {
                    for x in 0..LEAF {
                        let idx = [key[0] * LEAF + x, key[1] * LEAF + y, key[2] * LEAF + z];
                        leaf[slot(x as usize, y as usize, z as usize)] = clean(class, bg, f(idx));
                    }
                }
            }
            if !is_background(class, bg, &leaf) {
                leaves.insert(key, leaf);
            }
        }
        let mut out = self.with_leaves(leaves);
        out.background = bg;
        Ok(out)
    }
}

/// A closed mesh (in its own space) as a volume with voxels of `voxel`. A signed distance keeps a
/// band of `band` voxels each side of the surface (1 to [`MAX_BAND`]) and its interior; fog is 1
/// inside with a one-voxel ramp at the surface (`fill`), or a shell `band` voxels thick each side
/// of the surface fading from 1 on it to 0 (not `fill`).
pub fn from_mesh(mesh: &PolyMesh, class: GridClass, voxel: f32, band: f32, fill: bool) -> Result<SparseGrid, OpError> {
    let voxel = check_voxel(voxel)?;
    if mesh.face_count() == 0 {
        return Err(OpError::Invalid("the mesh has no faces".into()));
    }
    if (0..mesh.edge_count() as u32).any(|e| mesh.is_boundary_edge(e)) {
        return Err(OpError::Invalid("the mesh is not a closed surface: a volume needs one (close its holes first)".into()));
    }
    let band = if band.is_finite() { band.clamp(1.0, MAX_BAND) } else { DEFAULT_BAND };
    let width = band * voxel;
    let template = SparseGrid::new(class, voxel, Vec3::ZERO, width)?;
    let (lo, hi) = mesh.bounds();
    let reach = Vec3::splat(width + voxel);
    let (ilo, ihi) = index_box((lo - reach) / voxel, (hi + reach) / voxel)?;
    // Refuse an oversize box before building the hierarchy.
    leaf_box(ilo, ihi)?;
    let bvh = TriBvh::from_mesh(mesh, Mat4::IDENTITY);
    let signed = |p: Vec3| -> f32 {
        match bvh.closest(p) {
            Some(h) if bvh.contains(p) => -h.distance,
            Some(h) => h.distance,
            None => f32::MAX,
        }
    };
    let value = |d: f32| -> f32 {
        match class {
            GridClass::Sdf => d.clamp(-width, width),
            GridClass::Fog if fill => (0.5 - d / voxel).clamp(0.0, 1.0),
            GridClass::Fog => (1.0 - d.abs() / width).clamp(0.0, 1.0),
        }
    };
    // How far from the surface values still change, and the reach of a leaf from its centre.
    let edge = if class == GridClass::Fog && fill { voxel } else { width };
    let half_diagonal = voxel * 3.5 * 3f32.sqrt();
    template.fill_box(ilo, ihi, |key, leaf| {
        let centre = (Vec3::new(key[0] as f32, key[1] as f32, key[2] as f32) * LEAF as f32 + 3.5) * voxel;
        let dc = signed(centre);
        if dc > edge + half_diagonal {
            // Wholly outside: the background.
            return;
        }
        if dc < -(edge + half_diagonal) {
            // Wholly inside.
            leaf.fill(value(-2.0 * (edge + half_diagonal)));
            return;
        }
        for z in 0..LEAF {
            for y in 0..LEAF {
                for x in 0..LEAF {
                    let idx = Vec3::new((key[0] * LEAF + x) as f32, (key[1] * LEAF + y) as f32, (key[2] * LEAF + z) as f32);
                    leaf[slot(x as usize, y as usize, z as usize)] = value(signed(idx * voxel));
                }
            }
        }
    })
}

/// `a` combined with `b` (placed in `a`'s space by `b_to_a`), on `a`'s voxels. Both must be of
/// one kind. Signed distances: union is the minimum, subtract `max(a, -b)`, intersect the
/// maximum, each joined over `smooth` (object units) by the polynomial smooth minimum. Fog: union
/// is the maximum, subtract `a × (1 − b)`, intersect the minimum; `smooth` is not used.
pub fn combine(a: &SparseGrid, b: &SparseGrid, b_to_a: Mat4, op: Blend, smooth: f32) -> Result<SparseGrid, OpError> {
    if a.class != b.class {
        return Err(OpError::Invalid("both volumes must be of one kind (signed distance or fog): convert one first".into()));
    }
    let a_to_b = b_to_a.inverse();
    // A placement's scale changes distances: the mean scale (cube root of the volume change).
    let scale = b_to_a.determinant().abs().cbrt();
    if !b_to_a.is_finite() || !a_to_b.is_finite() || !scale.is_finite() || scale < 1e-6 {
        return Err(OpError::Invalid("the second volume's placement is degenerate".into()));
    }
    let k = if smooth.is_finite() { smooth.clamp(0.0, MAX_SMOOTH) } else { 0.0 };
    let to_index = |p: Vec3| (p - a.origin) / a.voxel;
    let a_box = a.index_bounds().map(|(lo, hi)| (Vec3::new(lo[0] as f32, lo[1] as f32, lo[2] as f32), Vec3::new(hi[0] as f32, hi[1] as f32, hi[2] as f32)));
    let b_box = b.local_bounds().map(|(lo, hi)| {
        let (mut l, mut h) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for c in 0..8 {
            let corner = Vec3::new(if c & 1 == 0 { lo.x } else { hi.x }, if c & 2 == 0 { lo.y } else { hi.y }, if c & 4 == 0 { lo.z } else { hi.z });
            let p = to_index(b_to_a.transform_point3(corner));
            l = l.min(p);
            h = h.max(p);
        }
        (l, h)
    });
    let margin = Vec3::splat(k / a.voxel + 1.0);
    let extent = match (op, a_box, b_box) {
        (Blend::Union, Some((al, ah)), Some((bl, bh))) => Some((al.min(bl) - margin, ah.max(bh) + margin)),
        (Blend::Union, Some((l, h)), None) | (Blend::Union, None, Some((l, h))) => Some((l - margin, h + margin)),
        (Blend::Subtract, Some((l, h)), _) => Some((l, h)),
        (Blend::Intersect, Some((al, ah)), Some((bl, bh))) => {
            let (l, h) = (al.max(bl - margin), ah.min(bh + margin));
            l.cmple(h).all().then_some((l, h))
        }
        _ => None,
    };
    let Some((lo, hi)) = extent else { return Ok(a.with_leaves(BTreeMap::new())) };
    let (ilo, ihi) = index_box(lo, hi)?;
    a.fill_box(ilo, ihi, |key, leaf| {
        for z in 0..LEAF {
            for y in 0..LEAF {
                for x in 0..LEAF {
                    let idx = [key[0] * LEAF + x, key[1] * LEAF + y, key[2] * LEAF + z];
                    let va = a.get(idx[0], idx[1], idx[2]);
                    let vb = b.sample(a_to_b.transform_point3(a.local(idx)));
                    let v = match a.class {
                        GridClass::Sdf => {
                            let vb = vb * scale;
                            // At the band's edge a distance is only known to be "far": the smooth
                            // join of two such values must stay far, or empty space fills with
                            // leaves just under the band and each join grows the volume.
                            let (out_a, out_b) = (va >= a.background, vb >= b.background * scale);
                            match op {
                                Blend::Union if out_a && out_b => a.background,
                                Blend::Subtract if out_a => a.background,
                                Blend::Intersect if out_a || out_b => a.background,
                                Blend::Union => smooth_min(va, vb, k),
                                Blend::Subtract => -smooth_min(-va, vb, k),
                                Blend::Intersect => -smooth_min(-va, -vb, k),
                            }
                        }
                        GridClass::Fog => match op {
                            Blend::Union => va.max(vb),
                            Blend::Subtract => va * (1.0 - vb.clamp(0.0, 1.0)),
                            Blend::Intersect => va.min(vb),
                        },
                    };
                    leaf[slot(x as usize, y as usize, z as usize)] = v;
                }
            }
        }
    })
}

/// `iterations` passes of `filter` (at most [`MAX_ITERATIONS`]), each along x, y and z in turn.
/// On a signed distance this rounds the surface off (its corners first); on fog it softens it.
pub fn smooth(g: &SparseGrid, filter: Filter, iterations: u32) -> Result<SparseGrid, OpError> {
    let w: [f32; 3] = match filter {
        Filter::Gaussian => [0.25, 0.5, 0.25],
        Filter::Mean => [1.0 / 3.0; 3],
    };
    let mut cur = g.clone();
    for _ in 0..iterations.min(MAX_ITERATIONS) {
        for step in [[1i32, 0, 0], [0, 1, 0], [0, 0, 1]] {
            let grow = [step, step.map(|v| -v)];
            let src = &cur;
            let next = src.remap(src.background, &grow, |i| {
                let at = |d: i32| src.get(i[0] + step[0] * d, i[1] + step[1] * d, i[2] + step[2] * d);
                w[0] * at(-1) + w[1] * at(0) + w[2] * at(1)
            })?;
            cur = next;
        }
    }
    Ok(cur)
}

/// A signed distance moved outwards by `distance` (dilate; negative erodes). The move must stay
/// within the band (less than its width less half a voxel), where the distances are known; the
/// band narrows by the move, since past it the distances are not known any more (making the
/// volume again from its mesh restores it).
pub fn offset(g: &SparseGrid, distance: f32) -> Result<SparseGrid, OpError> {
    if g.class != GridClass::Sdf {
        return Err(OpError::Invalid("dilate and erode work on signed-distance volumes; convert the fog first".into()));
    }
    if !distance.is_finite() {
        return Err(OpError::Invalid("the distance must be a number".into()));
    }
    let limit = g.background - 0.5 * g.voxel;
    if distance.abs() >= limit {
        return Err(OpError::Invalid(format!(
            "dilate or erode by less than {limit:.4} (the band less half a voxel); make the volume again with a wider band to go further"
        )));
    }
    g.remap(g.background - distance.abs(), &[], |i| g.get(i[0], i[1], i[2]) - distance)
}

/// Fractal value noise (`octaves` octaves at `frequency` cycles per unit, from `seed`) of
/// strength `amplitude`: added to a signed distance (in object units, less than the band less
/// half a voxel; the band narrows by it, as for [`offset`]), or scaling fog by
/// `1 + amplitude × noise` (noise in −1..1).
pub fn noise(g: &SparseGrid, amplitude: f32, frequency: f32, octaves: u32, seed: u32) -> Result<SparseGrid, OpError> {
    if !amplitude.is_finite() {
        return Err(OpError::Invalid("the amplitude must be a number".into()));
    }
    if g.class == GridClass::Sdf && amplitude.abs() >= g.background - 0.5 * g.voxel {
        return Err(OpError::Invalid(format!(
            "the amplitude must be less than {:.4} (the band less half a voxel) on a signed-distance volume",
            g.background - 0.5 * g.voxel
        )));
    }
    let frequency = if frequency.is_finite() && frequency > 0.0 { frequency.min(1e6) } else { 1.0 };
    let amplitude = amplitude.clamp(-1e6, 1e6);
    g.remap(g.background - amplitude.abs(), &[], |i| {
        let v = g.get(i[0], i[1], i[2]);
        let n = crate::deform::fbm(g.local(i) * frequency, octaves, seed) * 2.0 - 1.0;
        match g.class {
            GridClass::Sdf => v + amplitude * n,
            GridClass::Fog => v * (1.0 + amplitude * n).max(0.0),
        }
    })
}

/// How [`billow`] grows a surface into a billowing cloud.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Billow {
    /// Tallest billow, in object units (less than the band less the edge).
    pub amplitude: f32,
    /// Cycles of the largest billows per object unit.
    pub frequency: f32,
    /// Sizes of billow on billow (1..[`crate::gradient_noise::MAX_OCTAVES`]).
    pub octaves: u32,
    /// How strong each smaller size is against the one above it (0..1).
    pub roughness: f32,
    /// Width of the soft edge where the density falls from 1 to 0, in object units (at least a
    /// voxel).
    pub edge: f32,
    pub seed: u32,
}

impl Default for Billow {
    fn default() -> Self {
        Billow { amplitude: 1.0, frequency: 1.0, octaves: 5, roughness: 0.5, edge: 0.0, seed: 0 }
    }
}

/// A signed distance grown outwards into billows and turned into fog: a cloud, as smoke from a
/// fire or an explosion piles up. Each voxel's distance `d` is lowered by `amplitude × b`, where
/// `b` (0..1) is billow noise ([`crate::gradient_noise::billow`]) read where the voxel's nearest
/// point of the surface is (`p − n d`, with `n` the distance's gradient), so a billow rises
/// straight out of the surface and never folds over itself; the finer octaves are read
/// progressively nearer the voxel itself, so small billows sit on the big ones in every direction.
/// The density is 1 inside the grown surface and falls to 0 over `edge` across it. The result
/// covers the stored band of the distance, which must be wider than `amplitude + edge`.
pub fn billow(g: &SparseGrid, b: &Billow) -> Result<SparseGrid, OpError> {
    if g.class != GridClass::Sdf {
        return Err(OpError::Invalid("billows grow from a signed-distance volume; make one from a mesh with mode sdf".into()));
    }
    if ![b.amplitude, b.frequency, b.roughness, b.edge].iter().all(|v| v.is_finite()) {
        return Err(OpError::Invalid("the billow settings must be numbers".into()));
    }
    let amplitude = b.amplitude.max(0.0);
    let edge = b.edge.max(g.voxel);
    let frequency = if b.frequency > 0.0 { b.frequency.min(1e6) } else { 1.0 };
    let room = g.background - 0.5 * g.voxel;
    if amplitude + edge > room {
        return Err(OpError::Invalid(format!(
            "the billows ({amplitude:.4}) and their edge ({edge:.4}) must fit in the band less half a voxel ({room:.4}); make the volume with a wider band or use smaller billows"
        )));
    }
    let octaves = b.octaves.clamp(1, crate::gradient_noise::MAX_OCTAVES);
    let last = (octaves.max(2) - 1) as f32;
    let out = SparseGrid::new(GridClass::Fog, g.voxel, g.origin, 0.0)?;
    let mut leaves: BTreeMap<[i32; 3], Leaf> = BTreeMap::new();
    for key in g.leaves.keys() {
        let mut leaf: Leaf = Box::new([0.0; LEAF_VOXELS]);
        for z in 0..LEAF {
            for y in 0..LEAF {
                for x in 0..LEAF {
                    let idx = [key[0] * LEAF + x, key[1] * LEAF + y, key[2] * LEAF + z];
                    let d = g.get(idx[0], idx[1], idx[2]);
                    let density = if d < -edge {
                        1.0
                    } else if d >= g.background {
                        0.0
                    } else {
                        let at = |dx: i32, dy: i32, dz: i32| g.get(idx[0] + dx, idx[1] + dy, idx[2] + dz);
                        let grad = Vec3::new(at(1, 0, 0) - at(-1, 0, 0), at(0, 1, 0) - at(0, -1, 0), at(0, 0, 1) - at(0, 0, -1));
                        let p = g.local(idx);
                        let surface = grad.try_normalize().map_or(p, |n| p - n * d);
                        let n = crate::gradient_noise::billow(octaves, b.roughness, b.seed, |o| surface.lerp(p, o as f32 / last) * frequency);
                        (0.5 - (d - amplitude * n) / edge).clamp(0.0, 1.0)
                    };
                    leaf[slot(x as usize, y as usize, z as usize)] = density;
                }
            }
        }
        if !is_background(GridClass::Fog, 0.0, &leaf) {
            leaves.insert(*key, leaf);
        }
    }
    Ok(out.with_leaves(leaves))
}

/// The volume on voxels of another size (trilinear resampling; a signed distance keeps the width
/// of its band, within half a voxel to [`MAX_BAND`] voxels of the new size).
pub fn resample(g: &SparseGrid, voxel: f32) -> Result<SparseGrid, OpError> {
    let voxel = check_voxel(voxel)?;
    let background = match g.class {
        GridClass::Sdf => g.background.clamp(0.5 * voxel, MAX_BAND * voxel),
        GridClass::Fog => 0.0,
    };
    let out = SparseGrid::new(g.class, voxel, g.origin, background)?;
    let Some((lo, hi)) = g.local_bounds() else { return Ok(out) };
    let (ilo, ihi) = index_box((lo - g.origin) / voxel - 1.0, (hi - g.origin) / voxel + 1.0)?;
    out.fill_box(ilo, ihi, |key, leaf| {
        for z in 0..LEAF {
            for y in 0..LEAF {
                for x in 0..LEAF {
                    let idx = [key[0] * LEAF + x, key[1] * LEAF + y, key[2] * LEAF + z];
                    leaf[slot(x as usize, y as usize, z as usize)] = g.sample(out.local(idx));
                }
            }
        }
    })
}

/// The volume as the other kind: a signed distance becomes fog that is 1 inside the surface at
/// `iso` with a one-voxel ramp; fog becomes the signed distance of its surface at `iso` (meshed,
/// then measured, with the usual band).
pub fn convert(g: &SparseGrid, to: GridClass, iso: f32) -> Result<SparseGrid, OpError> {
    if g.class == to {
        return Ok(g.clone());
    }
    match to {
        GridClass::Fog => {
            let iso = if iso.is_finite() { iso } else { 0.0 };
            let out = SparseGrid::new(GridClass::Fog, g.voxel, g.origin, 0.0)?;
            let leaves: BTreeMap<[i32; 3], Leaf> = g
                .leaves
                .iter()
                .filter_map(|(k, l)| {
                    let mut n: Leaf = Box::new([0.0; LEAF_VOXELS]);
                    for (o, v) in n.iter_mut().zip(l.iter()) {
                        *o = (0.5 - (*v - iso) / g.voxel).clamp(0.0, 1.0);
                    }
                    (!is_background(GridClass::Fog, 0.0, &n)).then_some((*k, n))
                })
                .collect();
            Ok(out.with_leaves(leaves))
        }
        GridClass::Sdf => {
            let (mesh, _) = to_mesh(g, iso, 0.0)?;
            from_mesh(&mesh, GridClass::Sdf, g.voxel, DEFAULT_BAND, true)
        }
    }
}

/// The surface of the volume where it crosses `iso` (a distance inside the band of a signed
/// distance; a density above zero for fog), meshed by marching tetrahedra on the voxels (a
/// volume wider than the mesher's grid is sampled more coarsely), faces outwards. `adaptivity`
/// (0..1) reduces the triangles where the surface is flat, to as few as a tenth. Returns the mesh
/// and the cell the mesher used.
pub fn to_mesh(g: &SparseGrid, iso: f32, adaptivity: f32) -> Result<(PolyMesh, f32), OpError> {
    let Some((lo, hi)) = g.index_bounds() else { return Err(OpError::Invalid("the volume is empty".into())) };
    if !iso.is_finite() {
        return Err(OpError::Invalid("the iso value must be a number".into()));
    }
    match g.class {
        GridClass::Sdf if iso.abs() >= g.background => {
            return Err(OpError::Invalid(format!("the iso value must lie inside the band (±{:.4})", g.background)));
        }
        GridClass::Fog if iso <= 0.0 => return Err(OpError::Invalid("the iso value of fog must be above zero".into())),
        _ => {}
    }
    let a = g.local(lo.map(|v| v - 1));
    let b = g.local(hi.map(|v| v + 1));
    let class = g.class;
    let field = |p: Vec3| {
        let v = g.sample(p);
        match class {
            GridClass::Sdf => v - iso,
            GridClass::Fog => iso - v,
        }
    };
    let (mut mesh, cell) = surface_nets(a, b, g.voxel, &field)?;
    if mesh.face_count() == 0 {
        return Err(OpError::Invalid(format!("the volume has no surface at the iso value {iso}")));
    }
    let adaptivity = if adaptivity.is_finite() { adaptivity.clamp(0.0, 1.0) } else { 0.0 };
    if adaptivity > 0.0 {
        mesh = crate::decimate::decimate(&mesh, 1.0 - 0.9 * adaptivity)?;
    }
    Ok((mesh, cell))
}
