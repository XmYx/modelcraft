//! Strokes in UV space.
//!
//! A stroke is a list of dabs on the surface (points in the mesh's space). Each dab reaches the
//! texels whose point on the surface lies within its radius in 3D, whichever UV island they sit
//! in, so a dab across a UV seam paints both sides. Texels are reached through the triangles under
//! the dab: for each triangle the dab's sphere is mapped into the triangle's UV layout (an exact
//! bound, the affine map of the triangle), the texel centres in that box are mapped back onto the
//! triangle and weighed by the falloff of their 3D distance. Texels just outside a triangle (up to
//! [`PAD`] texels) are reached too, by extending the triangle, so filtering at an island's edge
//! does not read unpainted texels.
//!
//! The dabs of a stroke make a [`Mask`]: each texel keeps the largest weight any dab gives it, so
//! the order of the dabs does not matter and a stroke painted dab by dab (the preview) ends in
//! exactly the same texels as the whole stroke at once (the command). [`apply`] then mixes the
//! brush value into a layer by the mask.

use std::collections::{BTreeMap, HashMap};

use glam::{Vec2, Vec3};
use modelcraft_mesh::PolyMesh;

use super::{Channel, TILE, TILE_BYTES, Tiles, decode, encode};
use crate::OpError;

/// Most dabs in one stroke.
pub const MAX_DABS: usize = 100_000;
/// Most texel visits one stroke may make (a bound on the work).
pub const MAX_VISITS: u64 = 600_000_000;
/// Texels reached outside a triangle's edges.
pub const PAD: f32 = 0.75;
/// A dab skips triangles facing away from it by more than this (cosine), so a stroke does not
/// paint through a thin wall onto its back.
const FACING: f32 = -0.3;
/// Most tiles one stroke may reach (its mask takes 16 KiB per tile).
pub const MAX_MASK_TILES: usize = 4096;
/// Most triangles a paint surface holds.
pub const MAX_TRIANGLES: usize = 40_000_000;

/// One stamp of the brush.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dab {
    pub center: Vec3,
    /// The surface normal where the dab sits, when known: triangles facing away are skipped.
    pub normal: Option<Vec3>,
    pub radius: f32,
    /// Strength at the centre, 0 to 1 (strength × pressure).
    pub weight: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tri {
    pub(super) p: [Vec3; 3],
    /// Texel coordinates (x right, y down) of the corners, texel centres at whole numbers + 0.5.
    pub(super) t: [Vec2; 3],
    pub(super) normal: Vec3,
    pub(super) lo: Vec3,
    pub(super) hi: Vec3,
    /// Gradient of texel x and y over the triangle's plane: `t(p) = t0 + (gx·(p−p0), gy·(p−p0))`.
    gx: Vec3,
    gy: Vec3,
}

/// The triangles of a mesh with their UVs at one texture side, and a grid to find them by place.
pub struct Surface {
    side: u32,
    pub(super) tris: Vec<Tri>,
    cell: f32,
    grid: HashMap<(i32, i32, i32), Vec<u32>>,
    /// Triangles too large for the grid: checked against every dab.
    large: Vec<u32>,
}

/// Why a mesh cannot be painted.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SurfaceError {
    #[error("the mesh has no UVs")]
    NoUvs,
    #[error("the mesh has no faces")]
    Empty,
    #[error("the mesh has too many triangles to paint ({0})")]
    TooLarge(usize),
}

/// Grid cells one triangle may take before it counts as large.
const MAX_CELLS_PER_TRI: i64 = 64;

impl Surface {
    /// The paintable triangles of `mesh` at a texture `side` texels square. `cell` is the grid's
    /// cell size (the brush radius is a good one).
    pub fn new(mesh: &PolyMesh, side: u32, cell: f32) -> Result<Surface, SurfaceError> {
        if !mesh.has_uvs() {
            return Err(SurfaceError::NoUvs);
        }
        if mesh.face_count() == 0 {
            return Err(SurfaceError::Empty);
        }
        let count = mesh.triangle_count();
        if count > MAX_TRIANGLES {
            return Err(SurfaceError::TooLarge(count));
        }
        let s = side as f32;
        let mut tris = Vec::with_capacity(count);
        for f in 0..mesh.face_count() as u32 {
            let corners: Vec<u32> = mesh.face_half_edges(f).collect();
            let Some(&h0) = corners.first() else { continue };
            for w in corners.windows(2).skip(1) {
                let hs = [h0, w[0], w[1]];
                let p = hs.map(|h| mesh.position(mesh.origin(h)));
                let t = hs.map(|h| {
                    let uv = mesh.uv(h);
                    Vec2::new(uv.x * s, (1.0 - uv.y) * s)
                });
                if let Some(tri) = make_tri(p, t) {
                    tris.push(tri);
                }
            }
        }
        let cell = if cell.is_finite() && cell > 0.0 { cell } else { 1.0 };
        let mut out = Surface { side, tris, cell, grid: HashMap::new(), large: Vec::new() };
        for (i, tri) in out.tris.iter().enumerate() {
            let (a, b) = (cell_of(tri.lo, cell), cell_of(tri.hi, cell));
            let n = (i64::from(b.0) - i64::from(a.0) + 1) * (i64::from(b.1) - i64::from(a.1) + 1) * (i64::from(b.2) - i64::from(a.2) + 1);
            if !(1..=MAX_CELLS_PER_TRI).contains(&n) {
                out.large.push(i as u32);
                continue;
            }
            for x in a.0..=b.0 {
                for y in a.1..=b.1 {
                    for z in a.2..=b.2 {
                        out.grid.entry((x, y, z)).or_default().push(i as u32);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    pub fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    /// Triangles whose box meets the box `lo..hi`, each once, in order.
    fn near(&self, lo: Vec3, hi: Vec3) -> Vec<u32> {
        let (a, b) = (cell_of(lo, self.cell), cell_of(hi, self.cell));
        let n = (i64::from(b.0) - i64::from(a.0) + 1) * (i64::from(b.1) - i64::from(a.1) + 1) * (i64::from(b.2) - i64::from(a.2) + 1);
        let mut out: Vec<u32> = Vec::new();
        if n > self.grid.len() as i64 || n <= 0 {
            out.extend(self.grid.values().flatten().copied());
        } else {
            for x in a.0..=b.0 {
                for y in a.1..=b.1 {
                    for z in a.2..=b.2 {
                        if let Some(l) = self.grid.get(&(x, y, z)) {
                            out.extend_from_slice(l);
                        }
                    }
                }
            }
        }
        out.extend_from_slice(&self.large);
        out.sort_unstable();
        out.dedup();
        out.retain(|i| self.tris.get(*i as usize).is_some_and(|t| t.lo.cmple(hi).all() && t.hi.cmpge(lo).all()));
        out
    }
}

fn cell_of(p: Vec3, cell: f32) -> (i32, i32, i32) {
    let c = |v: f32| (v / cell).floor().clamp(-1.0e9, 1.0e9) as i32;
    (c(p.x), c(p.y), c(p.z))
}

fn make_tri(p: [Vec3; 3], t: [Vec2; 3]) -> Option<Tri> {
    if !p.iter().all(|v| v.is_finite()) || !t.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (e1, e2) = (p[1] - p[0], p[2] - p[0]);
    let n = e1.cross(e2);
    let area2 = n.length();
    let (t1, t2) = (t[1] - t[0], t[2] - t[0]);
    let uv_area = t1.perp_dot(t2);
    if area2 <= 1e-20 || uv_area.abs() <= 1e-12 {
        return None;
    }
    // Barycentric coordinates of a point d = p − p0 in the plane: G b = (e1·d, e2·d).
    let (a, b, c) = (e1.dot(e1), e1.dot(e2), e2.dot(e2));
    let det = a * c - b * b;
    if det.abs() <= 1e-30 {
        return None;
    }
    // b = G⁻¹ (e1·d, e2·d); t(d) = b1 t1 + b2 t2, so each texel axis is a combination of e1, e2.
    let inv = [c / det, -b / det, -b / det, a / det];
    let row = |k1: f32, k2: f32| {
        let (b1, b2) = (inv[0] * k1 + inv[1] * k2, inv[2] * k1 + inv[3] * k2);
        e1 * b1 + e2 * b2
    };
    let gx = row(t1.x, t2.x);
    let gy = row(t1.y, t2.y);
    if !gx.is_finite() || !gy.is_finite() {
        return None;
    }
    Some(Tri { p, t, normal: n / area2, lo: p[0].min(p[1]).min(p[2]), hi: p[0].max(p[1]).max(p[2]), gx, gy })
}

/// The largest weight each texel got from a stroke's dabs, by tile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mask {
    side: u32,
    tiles: BTreeMap<u32, Vec<f32>>,
    visits: u64,
    dabs: usize,
}

impl Mask {
    pub fn new(side: u32) -> Mask {
        Mask { side, ..Mask::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Tiles the stroke reached.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// The texture side the mask is for.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// Whether the stroke reached tile `t` (row-major tiles, as [`Tiles`] counts them).
    pub fn reaches(&self, t: u32) -> bool {
        self.tiles.contains_key(&t)
    }

    /// The weight at texel `(x, y)`.
    pub fn get(&self, x: u32, y: u32) -> f32 {
        let across = self.side.div_ceil(TILE);
        let t = y / TILE * across + x / TILE;
        let o = ((y % TILE) * TILE + x % TILE) as usize;
        self.tiles.get(&t).and_then(|m| m.get(o)).copied().unwrap_or(0.0)
    }

    /// Stamp `dabs` with `falloff` (distance as a share of the radius, 0 to 1, to a weight).
    pub fn add(&mut self, surface: &Surface, dabs: &[Dab], falloff: &dyn Fn(f32) -> f32) -> Result<(), OpError> {
        if surface.side != self.side {
            return Err(OpError::Invalid("the surface and the mask differ in size".into()));
        }
        if self.dabs.saturating_add(dabs.len()) > MAX_DABS {
            return Err(OpError::Invalid(format!("a stroke has at most {MAX_DABS} dabs")));
        }
        self.dabs += dabs.len();
        let side = self.side as i64;
        let across = self.side.div_ceil(TILE);
        for d in dabs {
            if !(d.center.is_finite() && d.radius.is_finite() && d.radius > 0.0 && d.weight.is_finite()) {
                return Err(OpError::Invalid("a dab is not a finite point with a radius".into()));
            }
            let weight = d.weight.clamp(0.0, 1.0);
            if weight == 0.0 {
                continue;
            }
            let normal = d.normal.filter(|n| n.is_finite()).map(Vec3::normalize_or_zero).filter(|n| *n != Vec3::ZERO);
            let r = d.radius;
            let reach = Vec3::splat(r);
            for i in surface.near(d.center - reach, d.center + reach) {
                let Some(tri) = surface.tris.get(i as usize) else { continue };
                if normal.is_some_and(|n| n.dot(tri.normal) < FACING) {
                    continue;
                }
                // Where the dab's sphere meets the triangle's plane, in texels: around the
                // projected centre, at most r × |gradient| away on each axis.
                let off = d.center - tri.p[0];
                let dist_plane = off.dot(tri.normal);
                if dist_plane.abs() > r {
                    continue;
                }
                let on = off - tri.normal * dist_plane;
                let c = tri.t[0] + Vec2::new(tri.gx.dot(on), tri.gy.dot(on));
                let (rx, ry) = (r * tri.gx.length() + 1.0, r * tri.gy.length() + 1.0);
                let tlo = tri.t[0].min(tri.t[1]).min(tri.t[2]) - Vec2::splat(PAD + 0.5);
                let thi = tri.t[0].max(tri.t[1]).max(tri.t[2]) + Vec2::splat(PAD + 0.5);
                let lo = (c - Vec2::new(rx, ry)).max(tlo);
                let hi = (c + Vec2::new(rx, ry)).min(thi);
                if !(lo.is_finite() && hi.is_finite()) || lo.x > hi.x || lo.y > hi.y {
                    continue;
                }
                // Texel centres are at whole numbers + 0.5; no more than one wrap of the texture.
                let x0 = (lo.x - 0.5).ceil() as i64;
                let x1 = ((hi.x - 0.5).floor() as i64).min(x0 + side + 1);
                let y0 = (lo.y - 0.5).ceil() as i64;
                let y1 = ((hi.y - 0.5).floor() as i64).min(y0 + side + 1);
                if x1 < x0 || y1 < y0 {
                    continue;
                }
                let n = ((x1 - x0 + 1) * (y1 - y0 + 1)) as u64;
                self.visits = self.visits.saturating_add(n);
                if self.visits > MAX_VISITS {
                    return Err(OpError::Invalid("the stroke reaches too many texels; use a smaller radius or a smaller texture".into()));
                }
                let edges = Edges::new(&tri.t);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                        let Some(b) = edges.weights(q) else { continue };
                        // Padding stays on this side of the texture's edge (it would land on
                        // another island); a triangle laid out past the edge wraps (tiled UVs).
                        if (x < 0 || y < 0 || x >= side || y >= side) && b.iter().any(|v| *v < 0.0) {
                            continue;
                        }
                        let pos = tri.p[0] * b[0] + tri.p[1] * b[1] + tri.p[2] * b[2];
                        let dist = pos.distance(d.center);
                        if dist >= r {
                            continue;
                        }
                        let w = (falloff(dist / r) * weight).clamp(0.0, 1.0);
                        if w.is_nan() || w <= 0.0 {
                            continue;
                        }
                        let (tx, ty) = (x.rem_euclid(side) as u32, y.rem_euclid(side) as u32);
                        let t = ty / TILE * across + tx / TILE;
                        let o = ((ty % TILE) * TILE + tx % TILE) as usize;
                        if !self.tiles.contains_key(&t) && self.tiles.len() >= MAX_MASK_TILES {
                            return Err(OpError::Invalid("the stroke covers too much of the texture at once; use a smaller radius".into()));
                        }
                        let tile = self.tiles.entry(t).or_insert_with(|| vec![0.0; (TILE * TILE) as usize]);
                        if let Some(m) = tile.get_mut(o)
                            && w > *m
                        {
                            *m = w;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// A triangle's edges in texel space, for barycentric weights of texel centres up to [`PAD`]
/// texels outside it.
pub(super) struct Edges {
    t: [Vec2; 3],
    area: f32,
    /// Length of each edge (opposite corner i), to turn edge functions into distances.
    len: [f32; 3],
}

impl Edges {
    pub(super) fn new(t: &[Vec2; 3]) -> Edges {
        let area = (t[1] - t[0]).perp_dot(t[2] - t[0]);
        Edges { t: *t, area, len: [(t[2] - t[1]).length(), (t[0] - t[2]).length(), (t[1] - t[0]).length()] }
    }

    /// Barycentric weights of `q`, or `None` when it lies more than [`PAD`] texels outside.
    pub(super) fn weights(&self, q: Vec2) -> Option<[f32; 3]> {
        let t = &self.t;
        let e = [(t[2] - t[1]).perp_dot(q - t[1]), (t[0] - t[2]).perp_dot(q - t[2]), (t[1] - t[0]).perp_dot(q - t[0])];
        let s = self.area.signum();
        for i in 0..3 {
            // Signed distance inside the edge, in texels.
            if e[i] * s < -PAD * self.len[i] {
                return None;
            }
        }
        let b = [e[0] / self.area, e[1] / self.area, e[2] / self.area];
        b.iter().all(|v| v.is_finite()).then_some(b)
    }
}

/// `before` with the brush mixed in by `mask`: `value` (linear; colour channels as RGB, the
/// others in the first number) laid over the texels, or, with `erase`, their coverage taken away.
/// Tiles the mask does not reach stay shared with `before`.
pub fn apply(before: &Tiles, mask: &Mask, channel: Channel, value: [f32; 3], erase: bool) -> Result<Tiles, OpError> {
    if before.side() != mask.side {
        return Err(OpError::Invalid("the layer and the stroke differ in size".into()));
    }
    let value = value.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    let mut out = before.clone();
    for (t, m) in &mask.tiles {
        let Some(slot) = out.slot_mut(*t as usize) else { continue };
        let mut bytes = match slot.as_ref() {
            Some(b) => (**b).clone(),
            None if erase => continue,
            None => vec![0u8; TILE_BYTES],
        };
        for (px, w) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(m) {
            let w = *w;
            if w <= 0.0 {
                continue;
            }
            mix(px, channel, w, value, erase);
        }
        *slot = if bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 0) { None } else { Some(std::sync::Arc::new(bytes)) };
    }
    Ok(out)
}

/// Mix `value` (linear, 0 to 1) into one texel with weight `w` (0 to 1), or, with `erase`, take
/// that much of its coverage away.
pub(super) fn mix(px: &mut [u8; 4], channel: Channel, w: f32, value: [f32; 3], erase: bool) {
    let d = decode(channel, *px);
    let mixed = if erase {
        [d[0], d[1], d[2], d[3] * (1.0 - w)]
    } else {
        let a = w + d[3] * (1.0 - w);
        let c = |k: usize| if a > 0.0 { (value[k] * w + d[k] * d[3] * (1.0 - w)) / a } else { value[k] };
        [c(0), c(1), c(2), a]
    };
    *px = encode(channel, mixed);
}

/// The dabs of a stroke: `points` with the pen `pressure` at each (1 past its end), and the
/// surface `normals` where known.
pub fn dabs(points: &[Vec3], normals: &[Vec3], pressure: &[f32], radius: f32, strength: f32) -> Vec<Dab> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let pr = pressure.get(i).copied().map_or(1.0, |v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 });
            Dab { center: *p, normal: normals.get(i).copied(), radius, weight: strength * pr }
        })
        .collect()
}
