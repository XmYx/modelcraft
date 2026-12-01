//! Copying skin weights from one surface to another by closest point.
//!
//! Each point of the target takes the weights at the closest point of the source surface: the
//! closest point on the triangles around the source vertex nearest to it, with the weights of that
//! triangle's corners blended by the point's barycentric coordinates. The nearest source vertex is
//! found in a uniform grid of the source vertices; the search stops once no cell left can hold a
//! nearer one, and every query visits at most [`MAX_CELLS_PER_QUERY`] cells. Indices that do not
//! fit and non-finite positions are skipped, never a panic.

use glam::Vec3;

use crate::skin::SkinWeights;

/// Most grid cells one query visits (a far-away point gives up and takes the best so far).
pub const MAX_CELLS_PER_QUERY: usize = 4096;
/// Most cells along one side of the grid.
const MAX_DIM: usize = 256;

/// A uniform grid of points for nearest-point queries.
struct Grid {
    min: Vec3,
    cell: f32,
    dims: [usize; 3],
    /// Point indices by cell; cell `c` holds `items[starts[c]..starts[c + 1]]`.
    items: Vec<u32>,
    starts: Vec<u32>,
}

impl Grid {
    fn new(points: &[Vec3]) -> Option<Grid> {
        let mut finite = points.iter().copied().filter(|p| p.is_finite());
        let first = finite.next()?;
        let (min, max) = finite.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let size = (max - min).max(Vec3::splat(1e-6));
        // About two points per cell, at most MAX_DIM cells a side.
        let per_cell = (points.len() as f32 / 2.0).max(1.0);
        let cell = ((size.x * size.y * size.z) / per_cell).cbrt().max(size.max_element() / MAX_DIM as f32).max(1e-6);
        let dim = |s: f32| ((s / cell).ceil() as usize).clamp(1, MAX_DIM);
        let dims = [dim(size.x), dim(size.y), dim(size.z)];
        let mut grid = Grid { min, cell, dims, items: Vec::new(), starts: vec![0; dims[0] * dims[1] * dims[2] + 1] };
        let cells: Vec<Option<usize>> = points.iter().map(|p| p.is_finite().then(|| grid.cell_of(*p))).collect();
        for c in cells.iter().flatten() {
            if let Some(s) = grid.starts.get_mut(c + 1) {
                *s += 1;
            }
        }
        for i in 1..grid.starts.len() {
            let prev = grid.starts.get(i - 1).copied().unwrap_or(0);
            if let Some(s) = grid.starts.get_mut(i) {
                *s += prev;
            }
        }
        let mut fill = grid.starts.clone();
        grid.items = vec![0; cells.iter().flatten().count()];
        for (i, c) in cells.iter().enumerate() {
            let Some(slot) = c.and_then(|c| fill.get_mut(c)) else { continue };
            if let Some(item) = grid.items.get_mut(*slot as usize) {
                *item = i as u32;
            }
            *slot += 1;
        }
        Some(grid)
    }

    fn coords(&self, p: Vec3) -> [usize; 3] {
        let q = (p - self.min) / self.cell;
        let c = |v: f32, d: usize| if v.is_finite() { (v.max(0.0) as usize).min(d - 1) } else { 0 };
        [c(q.x, self.dims[0]), c(q.y, self.dims[1]), c(q.z, self.dims[2])]
    }

    fn cell_of(&self, p: Vec3) -> usize {
        let [x, y, z] = self.coords(p);
        (z * self.dims[1] + y) * self.dims[0] + x
    }

    /// The index of the point nearest to `p`, searching shells of cells outwards, and the cells
    /// it visited.
    fn nearest(&self, points: &[Vec3], p: Vec3) -> (Option<u32>, usize) {
        let [cx, cy, cz] = self.coords(p);
        let mut best: Option<(u32, f32)> = None;
        let mut visited = 0usize;
        let max_r = self.dims.iter().copied().max().unwrap_or(1);
        for r in 0..=max_r {
            // Every point in shell r is at least (r - 1) cell widths away.
            if let Some((_, d)) = best {
                let reach = (r as f32 - 1.0).max(0.0) * self.cell;
                if reach * reach > d {
                    break;
                }
            }
            let range = |c: usize, d: usize| c.saturating_sub(r)..=(c + r).min(d - 1);
            for z in range(cz, self.dims[2]) {
                for y in range(cy, self.dims[1]) {
                    for x in range(cx, self.dims[0]) {
                        if x.abs_diff(cx) != r && y.abs_diff(cy) != r && z.abs_diff(cz) != r {
                            continue;
                        }
                        visited += 1;
                        if visited > MAX_CELLS_PER_QUERY {
                            return (best.map(|(i, _)| i), visited);
                        }
                        let c = (z * self.dims[1] + y) * self.dims[0] + x;
                        let (a, b) = (self.starts.get(c).copied().unwrap_or(0), self.starts.get(c + 1).copied().unwrap_or(0));
                        for i in self.items.get(a as usize..b as usize).unwrap_or(&[]) {
                            let Some(q) = points.get(*i as usize) else { continue };
                            let d = q.distance_squared(p);
                            if best.is_none_or(|(_, bd)| d < bd) {
                                best = Some((*i, d));
                            }
                        }
                    }
                }
            }
        }
        (best.map(|(i, _)| i), visited)
    }
}

/// The closest point to `p` on segment `ab`, as the share of `b`.
fn segment_share(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-30 { 0.0 } else { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) }
}

/// The closest point to `p` on triangle `abc`, as barycentric weights of `a`, `b` and `c`: the
/// projection onto the triangle's plane when it falls inside, else the closest point of the
/// nearest edge. A triangle without area is treated as its longest edge.
pub fn closest_barycentric(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> [f32; 3] {
    let n = (b - a).cross(c - a);
    let area2 = n.length_squared();
    if area2 > 1e-30 {
        // Barycentric coordinates of the projection, from the signed areas of the sub-triangles.
        let q = p - n * ((p - a).dot(n) / area2);
        let u = (c - b).cross(q - b).dot(n) / area2;
        let v = (a - c).cross(q - c).dot(n) / area2;
        let w = 1.0 - u - v;
        if u >= 0.0 && v >= 0.0 && w >= 0.0 && u.is_finite() && v.is_finite() {
            return [u, v, w];
        }
    }
    // Outside (or flat): the nearest of the three edges.
    let edges = [(0usize, 1usize, a, b), (1, 2, b, c), (2, 0, c, a)];
    let mut best = ([1.0, 0.0, 0.0], f32::INFINITY);
    for (i, j, x, y) in edges {
        let t = segment_share(p, x, y);
        let d = (x + (y - x) * t).distance_squared(p);
        if d < best.1 {
            let mut bary = [0.0; 3];
            bary[i] = 1.0 - t;
            bary[j] = t;
            best = (bary, d);
        }
    }
    best.0
}

/// What [`transfer_weights`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransferStats {
    /// Target points that got weights.
    pub matched: usize,
    /// Grid cells visited over all queries.
    pub cells: usize,
}

/// Weights for `target` points from a `source` surface (`points`, `triangles`, `weights`).
/// `joint_map` turns a source joint index into a target joint index (`None` drops that joint).
/// Without triangles around the nearest source point, its own weights are taken.
pub fn transfer_weights(
    source: &[Vec3],
    triangles: &[[u32; 3]],
    weights: &SkinWeights,
    joint_map: &[Option<u16>],
    target: &[Vec3],
    influences: usize,
) -> (SkinWeights, TransferStats) {
    let mut out = SkinWeights::new(target.len(), influences);
    let mut stats = TransferStats::default();
    let Some(grid) = Grid::new(source) else { return (out, stats) };
    // Triangles around each source vertex.
    let mut around: Vec<Vec<u32>> = vec![Vec::new(); source.len()];
    for (t, tri) in triangles.iter().enumerate() {
        if tri.iter().any(|v| *v as usize >= source.len()) {
            continue;
        }
        for v in tri {
            if let Some(list) = around.get_mut(*v as usize) {
                list.push(t as u32);
            }
        }
    }
    let mapped = |v: u32, share: f32, entries: &mut Vec<(u16, f32)>| {
        for (j, w) in weights.of(v as usize) {
            if let Some(Some(tj)) = joint_map.get(j as usize) {
                entries.push((*tj, w * share));
            }
        }
    };
    let mut entries: Vec<(u16, f32)> = Vec::new();
    for (i, p) in target.iter().enumerate() {
        if !p.is_finite() {
            continue;
        }
        let (near, cells) = grid.nearest(source, *p);
        stats.cells += cells;
        let Some(near) = near else { continue };
        entries.clear();
        let mut best: Option<(f32, [u32; 3], [f32; 3])> = None;
        for t in around.get(near as usize).map(Vec::as_slice).unwrap_or(&[]) {
            let Some(tri) = triangles.get(*t as usize) else { continue };
            let (Some(a), Some(b), Some(c)) = (source.get(tri[0] as usize), source.get(tri[1] as usize), source.get(tri[2] as usize)) else { continue };
            let bary = closest_barycentric(*p, *a, *b, *c);
            let q = *a * bary[0] + *b * bary[1] + *c * bary[2];
            let d = q.distance_squared(*p);
            if d.is_finite() && best.is_none_or(|(bd, ..)| d < bd) {
                best = Some((d, *tri, bary));
            }
        }
        match best {
            Some((_, tri, bary)) => {
                for (v, share) in tri.into_iter().zip(bary) {
                    mapped(v, share, &mut entries);
                }
            }
            None => mapped(near, 1.0, &mut entries),
        }
        out.set(i, &entries);
        stats.matched += 1;
    }
    (out, stats)
}
