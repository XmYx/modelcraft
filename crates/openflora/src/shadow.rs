//! The shadow-propagation light model of Palubicki et al., "Self-organizing tree models for
//! image synthesis" (SIGGRAPH 2009): space is a voxel grid of shadow values; every bud adds
//! `a × b^-q` to the voxels of layer `q` below it inside a pyramid that widens by one voxel per
//! layer; a bud's light is `Q = max(C - s + a, 0)` and its best growth direction is the negative
//! gradient of the shadow field.
//!
//! Each pyramid layer is a square of constant value, so it is added as four corner entries of a
//! two-dimensional difference table and the table is summed once per layer. That makes the cost
//! proportional to buds × depth plus the voxel count instead of buds × depth³.

use glam::Vec3;

/// Most voxels in one grid. Larger plants get coarser voxels.
pub(crate) const MAX_VOXELS: usize = 1_000_000;
const MAX_DIM: usize = 256;
/// Weight of the shadow buds cast within their own layer (competition for space between
/// neighbours). The bud's own share is added back in [`ShadowGrid::exposure`], so a bud never
/// shades itself and a lone bud in open sky gets the full light `C`.
const SAME_LAYER: f32 = 0.25;

pub(crate) struct ShadowGrid {
    origin: Vec3,
    voxel: f32,
    nx: usize,
    ny: usize,
    nz: usize,
    shadow: Vec<f32>,
}

fn cells(extent: f32, voxel: f32) -> usize {
    let c = (extent / voxel).ceil();
    if c.is_finite() && c > 0.0 { c as usize } else { 0 }
}

fn add(table: &mut [f64], i: usize, v: f64) {
    if let Some(c) = table.get_mut(i) {
        *c += v;
    }
}

impl ShadowGrid {
    /// A grid covering `points` (the buds) with the shadow they cast.
    pub(crate) fn build(points: &[Vec3], voxel: f32, depth: u32, strength: f32, decay: f32) -> ShadowGrid {
        let depth = depth.min(16) as usize;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in points.iter().filter(|p| p.is_finite()) {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        if lo.x > hi.x {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        let pad = depth + 2;
        let mut vs = if voxel.is_finite() && voxel > 1e-3 { voxel } else { 0.25 };
        let (mut nx, mut ny, mut nz) = (1, 1, 1);
        for _ in 0..96 {
            let ext = hi - lo;
            nx = cells(ext.x, vs).saturating_add(2 * pad + 1);
            nz = cells(ext.z, vs).saturating_add(2 * pad + 1);
            ny = cells(ext.y, vs).saturating_add(depth + 4);
            if nx <= MAX_DIM && ny <= MAX_DIM && nz <= MAX_DIM && nx.saturating_mul(ny).saturating_mul(nz) <= MAX_VOXELS {
                break;
            }
            vs *= 1.25;
        }
        if nx > MAX_DIM || ny > MAX_DIM || nz > MAX_DIM || nx.saturating_mul(ny).saturating_mul(nz) > MAX_VOXELS {
            nx = nx.min(64);
            ny = ny.min(64);
            nz = nz.min(64);
        }
        let origin = Vec3::new(lo.x - pad as f32 * vs, lo.y - (depth + 2) as f32 * vs, lo.z - pad as f32 * vs);
        let mut grid = ShadowGrid { origin, voxel: vs, nx, ny, nz, shadow: Vec::new() };

        let stride = nz + 1;
        let layer = (nx + 1) * stride;
        let mut table = vec![0.0f64; layer * ny];
        let mut weights = Vec::with_capacity(depth + 1);
        let mut w = f64::from(strength);
        for q in 0..=depth {
            weights.push(if q == 0 { w * f64::from(SAME_LAYER) } else { w });
            w /= f64::from(decay.max(1.0001));
        }
        for p in points {
            let (i, j, k) = grid.index(*p);
            for (q, wq) in weights.iter().enumerate() {
                if q > j {
                    break;
                }
                let base = (j - q) * layer;
                let x0 = i.saturating_sub(q);
                let x1 = (i + q + 1).min(nx);
                let z0 = k.saturating_sub(q);
                let z1 = (k + q + 1).min(nz);
                add(&mut table, base + x0 * stride + z0, *wq);
                add(&mut table, base + x1 * stride + z0, -*wq);
                add(&mut table, base + x0 * stride + z1, -*wq);
                add(&mut table, base + x1 * stride + z1, *wq);
            }
        }
        let mut shadow = vec![0.0f32; nx * ny * nz];
        for y in 0..ny {
            let base = y * layer;
            for x in 0..=nx {
                for z in 0..=nz {
                    let at = |xx: usize, zz: usize| table.get(base + xx * stride + zz).copied().unwrap_or(0.0);
                    let mut s = at(x, z);
                    if x > 0 {
                        s += at(x - 1, z);
                    }
                    if z > 0 {
                        s += at(x, z - 1);
                    }
                    if x > 0 && z > 0 {
                        s -= at(x - 1, z - 1);
                    }
                    if let Some(c) = table.get_mut(base + x * stride + z) {
                        *c = s;
                    }
                    if x < nx
                        && z < nz
                        && let Some(c) = shadow.get_mut((y * nx + x) * nz + z)
                    {
                        *c = s.max(0.0) as f32;
                    }
                }
            }
        }
        grid.shadow = shadow;
        grid
    }

    fn index(&self, p: Vec3) -> (usize, usize, usize) {
        let f = (p - self.origin) / self.voxel;
        let one = |v: f32, n: usize| if v.is_finite() && v > 0.0 { (v as usize).min(n.saturating_sub(1)) } else { 0 };
        (one(f.x, self.nx), one(f.y, self.ny), one(f.z, self.nz))
    }

    fn at(&self, i: usize, j: usize, k: usize) -> f32 {
        self.shadow.get((j * self.nx + i) * self.nz + k).copied().unwrap_or(0.0)
    }

    /// Light at `p`: `max(C - s + a', 0)`, where `a'` is the shadow a bud casts on its own voxel.
    pub(crate) fn exposure(&self, p: Vec3, full_light: f32, strength: f32) -> f32 {
        let (i, j, k) = self.index(p);
        (full_light - self.at(i, j, k) + strength * SAME_LAYER).max(0.0)
    }

    /// The direction of most light at `p`: the sky above, tilted toward where the shadow falls
    /// off sideways (the negative horizontal gradient of the shadow field). The vertical
    /// gradient is not used: shadow only ever spreads downward, so below another bud it would
    /// point at the ground.
    pub(crate) fn optimal_direction(&self, p: Vec3) -> Option<Vec3> {
        let (i, j, k) = self.index(p);
        let up = |v: usize, n: usize| (v + 1).min(n.saturating_sub(1));
        let gx = self.at(up(i, self.nx), j, k) - self.at(i.saturating_sub(1), j, k);
        let gz = self.at(i, j, up(k, self.nz)) - self.at(i, j, k.saturating_sub(1));
        let h = -Vec3::new(gx, 0.0, gz);
        let l = h.length();
        if !l.is_finite() {
            return None;
        }
        // A strong sideways gradient leans the light direction up to about 60° from vertical.
        let lean = (l / (l + 0.25)).min(1.0) * 1.7;
        let side = if l > 1e-6 { h / l } else { Vec3::ZERO };
        let d = Vec3::Y + side * lean;
        Some(d / d.length())
    }
}
