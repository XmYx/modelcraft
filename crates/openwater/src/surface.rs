//! The surface of a liquid from its particles: a mesh.
//!
//! A distance-like field is built on a grid from the particles as in Zhu and Bridson,
//! "Animating Sand as a Fluid" (2005): at a point `x`, with `x̄` the weighted mean of the
//! particles near it, the field is `|x − x̄| − r`, negative inside the liquid. Its zero level is
//! meshed with surface nets (Gibson, "Constrained Elastic Surface Nets", 1998): one vertex in
//! every grid cell the surface passes through, placed at the mean of the crossings on the
//! cell's edges, and one quad for every grid edge that crosses the surface.
//!
//! The grid is capped at [`MAX_SURFACE_CELLS`] before anything is allocated; a liquid too large
//! for it at the asked voxel size is meshed with larger voxels.

use glam::Vec3;

/// Most voxels of the field's grid.
pub const MAX_SURFACE_CELLS: usize = 24_000_000;
/// Most particles meshed.
pub const MAX_SURFACE_POINTS: usize = 4_000_000;

/// A triangle mesh with smooth normals pointing out of the liquid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceMesh {
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub indices: Vec<u32>,
}

impl SurfaceMesh {
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// How a surface is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceSettings {
    /// The distance between particles at rest, metres (half a cell for eight per cell).
    pub spacing: f32,
    /// The size of a voxel of the field, in particle spacings (smaller is finer and slower).
    pub voxel: f32,
    /// How far a particle is felt, in particle spacings.
    pub reach: f32,
    /// The radius of a particle, in particle spacings: how far the surface sits from the
    /// outermost particles.
    pub radius: f32,
    /// Passes that even out the field near the surface (each replaces a value by the mean of
    /// itself and its six neighbours), 0 to 8: they take the particles' bumps out of calm water.
    pub smooth: u32,
}

impl SurfaceSettings {
    /// Settings for particles `spacing` metres apart.
    pub fn for_spacing(spacing: f32) -> SurfaceSettings {
        SurfaceSettings { spacing, voxel: 0.85, reach: 2.4, radius: 0.95, smooth: 2 }
    }

    fn sanitized(self) -> Option<SurfaceSettings> {
        let ok = |v: f32, lo: f32, hi: f32| v.is_finite() && v >= lo && v <= hi;
        if !ok(self.spacing, 1e-6, 1e6) {
            return None;
        }
        let pick = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        Some(SurfaceSettings {
            spacing: self.spacing,
            voxel: pick(self.voxel, 0.25, 4.0, 0.85),
            reach: pick(self.reach, 1.0, 6.0, 2.4),
            radius: pick(self.radius, 0.25, 3.0, 0.95),
            smooth: self.smooth.min(8),
        })
    }
}

/// The field's grid: nodes at the corners of its voxels.
struct Lattice {
    lo: Vec3,
    voxel: f32,
    /// Nodes along each side.
    nodes: [usize; 3],
}

impl Lattice {
    fn node(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.nodes[1] + j) * self.nodes[0] + i
    }

    fn at(&self, i: usize, j: usize, k: usize) -> Vec3 {
        self.lo + Vec3::new(i as f32, j as f32, k as f32) * self.voxel
    }

    fn cell(&self, i: usize, j: usize, k: usize) -> usize {
        (k * (self.nodes[1] - 1) + j) * (self.nodes[0] - 1) + i
    }
}

/// The surface of the liquid whose particles are at `points`. Points that are not finite are
/// left out; no points give an empty mesh.
pub fn surface(points: &[Vec3], settings: SurfaceSettings) -> SurfaceMesh {
    let Some(s) = settings.sanitized() else { return SurfaceMesh::default() };
    let points: Vec<Vec3> = points.iter().copied().filter(|p| p.is_finite()).take(MAX_SURFACE_POINTS).collect();
    if points.is_empty() {
        return SurfaceMesh::default();
    }
    let reach = s.reach * s.spacing;
    let radius = s.radius * s.spacing;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &points {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let pad = reach + s.spacing;
    let (lo, hi) = (lo - Vec3::splat(pad), hi + Vec3::splat(pad));
    // Voxels grow until the grid fits.
    let mut voxel = s.voxel * s.spacing;
    let nodes = loop {
        let n = ((hi - lo) / voxel).ceil() + Vec3::splat(2.0);
        if n.is_finite() && f64::from(n.x) * f64::from(n.y) * f64::from(n.z) <= MAX_SURFACE_CELLS as f64 {
            break [n.x as usize, n.y as usize, n.z as usize];
        }
        voxel *= 1.26;
        if !voxel.is_finite() {
            return SurfaceMesh::default();
        }
    };
    let grid = Lattice { lo, voxel, nodes };
    let total = nodes[0] * nodes[1] * nodes[2];

    // The weighted mean of the particles near each node: sums of weight and of weighted place.
    let mut weight = vec![0.0f32; total];
    let mut mean = vec![Vec3::ZERO; total];
    let span = (reach / voxel).ceil() as i64;
    for p in &points {
        let g = (*p - lo) / voxel;
        let (ci, cj, ck) = (g.x.floor() as i64, g.y.floor() as i64, g.z.floor() as i64);
        for k in (ck - span).max(0)..=(ck + span + 1).min(nodes[2] as i64 - 1) {
            for j in (cj - span).max(0)..=(cj + span + 1).min(nodes[1] as i64 - 1) {
                for i in (ci - span).max(0)..=(ci + span + 1).min(nodes[0] as i64 - 1) {
                    let (i, j, k) = (i as usize, j as usize, k as usize);
                    let q = (grid.at(i, j, k) - *p).length_squared() / (reach * reach);
                    if q >= 1.0 {
                        continue;
                    }
                    let w = (1.0 - q) * (1.0 - q) * (1.0 - q);
                    let at = grid.node(i, j, k);
                    if let (Some(sum), Some(place)) = (weight.get_mut(at), mean.get_mut(at)) {
                        *sum += w;
                        *place += *p * w;
                    }
                }
            }
        }
    }
    // The field: negative inside. A node no particle reaches is outside.
    let mut field = vec![reach; total];
    for k in 0..nodes[2] {
        for j in 0..nodes[1] {
            for i in 0..nodes[0] {
                let at = grid.node(i, j, k);
                let (Some(w), Some(m), Some(f)) = (weight.get(at), mean.get(at), field.get_mut(at)) else { continue };
                if *w > 1e-6 {
                    *f = (grid.at(i, j, k) - *m / *w).length() - radius;
                }
            }
        }
    }
    drop(weight);
    drop(mean);
    // Even the field out near the surface: the mean of a node and its six neighbours, each
    // held within a band around the surface so a far-outside value does not pull it inward.
    let band = 3.0 * voxel;
    for _ in 0..s.smooth {
        let before = field.clone();
        let read = |i: usize, j: usize, k: usize| before.get(grid.node(i, j, k)).copied().unwrap_or(reach).clamp(-band, band);
        for k in 1..nodes[2].saturating_sub(1) {
            for j in 1..nodes[1].saturating_sub(1) {
                for i in 1..nodes[0].saturating_sub(1) {
                    let here = read(i, j, k);
                    if here.abs() >= band {
                        continue;
                    }
                    let around = read(i - 1, j, k) + read(i + 1, j, k) + read(i, j - 1, k) + read(i, j + 1, k) + read(i, j, k - 1) + read(i, j, k + 1);
                    if let Some(f) = field.get_mut(grid.node(i, j, k)) {
                        *f = (here + around) / 7.0;
                    }
                }
            }
        }
    }
    let value = |i: usize, j: usize, k: usize| field.get(grid.node(i, j, k)).copied().unwrap_or(reach);

    // One vertex per voxel the surface passes through.
    let (cx, cy, cz) = (nodes[0] - 1, nodes[1] - 1, nodes[2] - 1);
    let mut vertex_of = vec![u32::MAX; cx * cy * cz];
    let mut mesh = SurfaceMesh::default();
    const EDGES: [([usize; 3], [usize; 3]); 12] = [
        ([0, 0, 0], [1, 0, 0]),
        ([0, 1, 0], [1, 1, 0]),
        ([0, 0, 1], [1, 0, 1]),
        ([0, 1, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 1, 0]),
        ([1, 0, 0], [1, 1, 0]),
        ([0, 0, 1], [0, 1, 1]),
        ([1, 0, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 0, 1]),
        ([1, 0, 0], [1, 0, 1]),
        ([0, 1, 0], [0, 1, 1]),
        ([1, 1, 0], [1, 1, 1]),
    ];
    for k in 0..cz {
        for j in 0..cy {
            for i in 0..cx {
                let (mut sum, mut crossings) = (Vec3::ZERO, 0u32);
                for (a, b) in EDGES {
                    let (fa, fb) = (value(i + a[0], j + a[1], k + a[2]), value(i + b[0], j + b[1], k + b[2]));
                    if (fa < 0.0) == (fb < 0.0) {
                        continue;
                    }
                    let t = (fa / (fa - fb)).clamp(0.0, 1.0);
                    sum += grid.at(i + a[0], j + a[1], k + a[2]).lerp(grid.at(i + b[0], j + b[1], k + b[2]), t);
                    crossings += 1;
                }
                if crossings > 0
                    && let Some(slot) = vertex_of.get_mut(grid.cell(i, j, k))
                {
                    *slot = mesh.positions.len() as u32;
                    mesh.positions.push(sum / crossings as f32);
                }
            }
        }
    }

    // One quad per grid edge that crosses the surface, joining the four voxels around it.
    let mut normals = vec![Vec3::ZERO; mesh.positions.len()];
    let mut quad = |cells: [[usize; 3]; 4], outward: Vec3| {
        let mut v = [0u32; 4];
        for (slot, c) in v.iter_mut().zip(cells) {
            let Some(index) = vertex_of.get(grid.cell(c[0], c[1], c[2])).copied().filter(|n| *n != u32::MAX) else { return };
            *slot = index;
        }
        let p = v.map(|n| mesh.positions.get(n as usize).copied().unwrap_or(Vec3::ZERO));
        let mut normal = (p[2] - p[0]).cross(p[3] - p[1]);
        if normal.dot(outward) < 0.0 {
            v.swap(1, 3);
            normal = -normal;
        }
        for n in v {
            if let Some(sum) = normals.get_mut(n as usize) {
                *sum += normal;
            }
        }
        mesh.indices.extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
    };
    for k in 1..cz {
        for j in 1..cy {
            for i in 1..cx {
                let here = value(i, j, k);
                // The edge to the next node along each axis, and the four voxels that share it.
                let along_x = value(i + 1, j, k);
                if (here < 0.0) != (along_x < 0.0) {
                    quad([[i, j - 1, k - 1], [i, j, k - 1], [i, j, k], [i, j - 1, k]], Vec3::X * (along_x - here).signum());
                }
                let along_y = value(i, j + 1, k);
                if (here < 0.0) != (along_y < 0.0) {
                    quad([[i - 1, j, k - 1], [i, j, k - 1], [i, j, k], [i - 1, j, k]], Vec3::Y * (along_y - here).signum());
                }
                let along_z = value(i, j, k + 1);
                if (here < 0.0) != (along_z < 0.0) {
                    quad([[i - 1, j - 1, k], [i, j - 1, k], [i, j, k], [i - 1, j, k]], Vec3::Z * (along_z - here).signum());
                }
            }
        }
    }
    mesh.normals = normals.into_iter().map(|n| n.try_normalize().unwrap_or(Vec3::Y)).collect();
    mesh
}
