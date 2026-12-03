//! The two smooth fields a quad remesh is extracted from, solved on a hierarchy of vertex graphs.
//!
//! * The **orientation field** gives every sample a tangent direction `o`, meaningful up to
//!   quarter turns about the normal (a 4-direction "cross"). Neighbours are compared after turning
//!   one cross to the quarter turn that best matches the other, and each sample is moved to the
//!   average of its matched neighbours (Gauss–Seidel). Comparing the crosses in space, not in a
//!   flattened chart, makes the smooth field follow the bending of the surface: on a cylinder it
//!   lines up with the axis and the circumference.
//! * The **position field** gives every sample a point `p` of its tangent plane; together with
//!   `o`, `n × o` and the edge length `h` it names a square lattice of the plane. Neighbouring
//!   lattices are compared at the lattice points nearest to a point between the two samples and
//!   shifted until they agree, so the lattice lines run on across the surface.
//!
//! Both are the field-aligned formulation described by Jakob, Tarini, Panozzo and
//! Sorkine-Hornung, "Instant Field-Aligned Meshes" (SIGGRAPH Asia 2015); this is our own
//! implementation of that description. Smoothing a fine graph alone converges slowly, so both
//! fields are solved on a coarse graph first (made by pairing neighbouring vertices, level after
//! level) and carried down. Every loop runs a fixed number of times.
//!
//! Constrained samples (on a crease, a border or a guide edge) keep their direction along the
//! constraint, and their lattice has a line through the constraint; corners keep their lattice
//! point on the corner.
//!
//! Every sample has a scale (1 without a density): its lattice step is `h` times it, and two
//! neighbours are compared with the mean of their steps.

use glam::Vec3;

use super::Watch;
use crate::OpError;

const NONE: u32 = u32::MAX;
/// Gauss–Seidel sweeps on the coarsest graph and on every finer one.
const COARSE_SWEEPS: usize = 100;
const LEVEL_SWEEPS: usize = 20;
/// Fewest vertices a coarse graph may have; coarsening stops before it.
const MIN_COARSE: usize = 24;
const MAX_LEVELS: usize = 24;

/// What holds a sample in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Con {
    Free,
    /// A lattice line runs through `point` along `dir`.
    Line {
        dir: Vec3,
        point: Vec3,
    },
    /// A lattice point sits on `point`; `dir` is one of its lattice directions.
    Corner {
        dir: Vec3,
        point: Vec3,
    },
}

impl Con {
    pub(crate) fn rank(self) -> u8 {
        match self {
            Con::Free => 0,
            Con::Line { .. } => 1,
            Con::Corner { .. } => 2,
        }
    }
    fn dir(self) -> Option<Vec3> {
        match self {
            Con::Free => None,
            Con::Line { dir, .. } | Con::Corner { dir, .. } => Some(dir),
        }
    }
}

/// A vertex graph: positions, unit normals, areas, neighbours (compressed rows), constraints
/// and lattice scales.
#[derive(Clone, Debug, Default)]
pub(crate) struct Graph {
    pub x: Vec<Vec3>,
    pub n: Vec<Vec3>,
    pub area: Vec<f32>,
    start: Vec<u32>,
    adj: Vec<u32>,
    pub con: Vec<Con>,
    /// The lattice step of each vertex, in units of `h`.
    pub scale: Vec<f32>,
}

impl Graph {
    /// A graph of `x.len()` vertices joined by `edges` (any order, repeats allowed).
    pub(crate) fn new(x: Vec<Vec3>, n: Vec<Vec3>, area: Vec<f32>, con: Vec<Con>, mut scale: Vec<f32>, edges: &[(u32, u32)]) -> Graph {
        let count = x.len();
        scale.resize(count, 1.0);
        for s in &mut scale {
            if !(s.is_finite() && *s > 0.0) {
                *s = 1.0;
            }
        }
        let mut deg = vec![0u32; count + 1];
        let mut list: Vec<(u32, u32)> =
            edges.iter().filter(|(a, b)| a != b && (*a as usize) < count && (*b as usize) < count).flat_map(|(a, b)| [(*a, *b), (*b, *a)]).collect();
        list.sort_unstable();
        list.dedup();
        for (a, _) in &list {
            deg[*a as usize + 1] += 1;
        }
        for i in 0..count {
            deg[i + 1] += deg[i];
        }
        let adj = list.into_iter().map(|(_, b)| b).collect();
        Graph { x, n, area, start: deg, adj, con, scale }
    }

    pub(crate) fn len(&self) -> usize {
        self.x.len()
    }

    /// The lattice scale of vertex `i`.
    pub(crate) fn s(&self, i: usize) -> f32 {
        self.scale.get(i).copied().unwrap_or(1.0)
    }

    pub(crate) fn neighbors(&self, i: usize) -> &[u32] {
        let (a, b) = (self.start.get(i).copied().unwrap_or(0), self.start.get(i + 1).copied().unwrap_or(0));
        self.adj.get(a as usize..b as usize).unwrap_or(&[])
    }

    /// Pair neighbouring vertices into a coarser graph (leftovers join a pair); returns it and each vertex's coarse vertex.
    fn coarsen(&self) -> (Graph, Vec<u32>) {
        let count = self.len();
        let mut pairs: Vec<(f32, u32, u32)> = Vec::new();
        for i in 0..count {
            for j in self.neighbors(i) {
                let j = *j as usize;
                if i < j {
                    let (a, b) = (self.area[i], self.area[j]);
                    let ratio = if a.max(b) > 0.0 { a.min(b) / a.max(b) } else { 1.0 };
                    pairs.push((self.n[i].dot(self.n[j]) * ratio, i as u32, j as u32));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut parent = vec![NONE; count];
        let mut next = 0u32;
        for (_, i, j) in pairs {
            if parent[i as usize] == NONE && parent[j as usize] == NONE {
                parent[i as usize] = next;
                parent[j as usize] = next;
                next += 1;
            }
        }
        // A vertex left over joins its best-matching neighbour's pair (groups of at most three),
        // so each level has about half the vertices of the one below.
        let mut size = vec![2u8; next as usize];
        for i in 0..count {
            if parent[i] != NONE {
                continue;
            }
            let best = self
                .neighbors(i)
                .iter()
                .map(|j| *j as usize)
                .filter(|j| parent[*j] != NONE && size.get(parent[*j] as usize).is_some_and(|s| *s < 3))
                .max_by(|a, b| self.n[i].dot(self.n[*a]).total_cmp(&self.n[i].dot(self.n[*b])).then(b.cmp(a)));
            match best {
                Some(j) => {
                    parent[i] = parent[j];
                    if let Some(s) = size.get_mut(parent[j] as usize) {
                        *s += 1;
                    }
                }
                None => {
                    parent[i] = next;
                    size.push(1);
                    next += 1;
                }
            }
        }
        let c = next as usize;
        let (mut x, mut n, mut area, mut con) = (vec![Vec3::ZERO; c], vec![Vec3::ZERO; c], vec![0.0f32; c], vec![Con::Free; c]);
        let mut weight = vec![0.0f32; c];
        let mut scale = vec![0.0f32; c];
        for i in 0..count {
            let p = parent[i] as usize;
            let w = self.area[i].max(1e-30);
            x[p] += self.x[i] * w;
            weight[p] += w;
            scale[p] += self.s(i) * w;
            n[p] += self.n[i] * w;
            area[p] += self.area[i];
            if self.con[i].rank() > con[p].rank() {
                con[p] = self.con[i];
            }
        }
        for p in 0..c {
            x[p] /= weight[p].max(1e-30);
            scale[p] /= weight[p].max(1e-30);
            n[p] = n[p].normalize_or(Vec3::Z);
        }
        let mut edges = Vec::new();
        for i in 0..count {
            for j in self.neighbors(i) {
                let (a, b) = (parent[i], parent[*j as usize]);
                if a < b {
                    edges.push((a, b));
                }
            }
        }
        (Graph::new(x, n, area, con, scale, &edges), parent)
    }
}

/// The levels of a graph, finest first, with each level's map to the next coarser one.
pub(crate) struct Hierarchy {
    pub levels: Vec<Graph>,
    parents: Vec<Vec<u32>>,
}

impl Hierarchy {
    pub(crate) fn new(fine: Graph) -> Hierarchy {
        let mut levels = vec![fine];
        let mut parents = Vec::new();
        while levels.len() < MAX_LEVELS {
            let Some(last) = levels.last() else { break };
            if last.len() <= MIN_COARSE {
                break;
            }
            let (coarse, parent) = last.coarsen();
            if coarse.len() as f32 > last.len() as f32 * 0.9 {
                break;
            }
            levels.push(coarse);
            parents.push(parent);
        }
        Hierarchy { levels, parents }
    }
}

/// A tangent direction of the plane with normal `n`, the same for the same `n`.
pub(crate) fn any_tangent(n: Vec3) -> Vec3 {
    let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    (a - n * n.dot(a)).normalize_or(Vec3::Y)
}

/// `v` moved into the plane with normal `n` and made unit (or `fallback`).
fn in_plane(v: Vec3, n: Vec3, fallback: Vec3) -> Vec3 {
    (v - n * n.dot(v)).normalize_or(fallback)
}

/// Of the four quarter turns of `o` about `n`, the one nearest to `target`.
pub(crate) fn match_dir(target: Vec3, o: Vec3, n: Vec3) -> Vec3 {
    let t = n.cross(o);
    let (a, b) = (target.dot(o), target.dot(t));
    if a.abs() >= b.abs() {
        if a >= 0.0 { o } else { -o }
    } else if b >= 0.0 {
        t
    } else {
        -t
    }
}

/// The direction a constrained sample keeps, in its own tangent plane.
fn fixed_dir(con: Con, n: Vec3) -> Option<Vec3> {
    con.dir().map(|d| in_plane(d, n, any_tangent(n)))
}

/// Counts smoothing sweeps for the progress callback.
pub(crate) struct Sweeps<'w, 'a> {
    watch: &'w mut Watch<'a>,
    done: usize,
    total: usize,
}

impl Sweeps<'_, '_> {
    fn tick(&mut self) -> Result<(), OpError> {
        self.done += 1;
        self.watch.at(self.done as f32 / self.total.max(1) as f32)
    }
}

fn smooth_orientation(g: &Graph, o: &mut [Vec3], sweeps: usize, count: &mut Sweeps) -> Result<(), OpError> {
    for _ in 0..sweeps {
        count.tick()?;
        for i in 0..g.len() {
            let ni = g.n[i];
            if let Some(d) = fixed_dir(g.con[i], ni) {
                o[i] = d;
                continue;
            }
            let mut acc = o[i];
            let mut w = 0.0f32;
            for j in g.neighbors(i) {
                let j = *j as usize;
                let oj = match_dir(acc, o[j], g.n[j]);
                acc = in_plane(acc * w + oj, ni, acc);
                w += 1.0;
            }
            o[i] = acc;
        }
    }
    Ok(())
}

/// The orientation field of the finest level.
pub(crate) fn orientation(h: &Hierarchy, watch: &mut Watch) -> Result<Vec<Vec3>, OpError> {
    let Some(coarsest) = h.levels.last() else { return Ok(Vec::new()) };
    let total = COARSE_SWEEPS + LEVEL_SWEEPS * h.levels.len().saturating_sub(1);
    let mut count = Sweeps { watch, done: 0, total };
    let mut o: Vec<Vec3> = (0..coarsest.len()).map(|i| fixed_dir(coarsest.con[i], coarsest.n[i]).unwrap_or_else(|| any_tangent(coarsest.n[i]))).collect();
    smooth_orientation(coarsest, &mut o, COARSE_SWEEPS, &mut count)?;
    for l in (0..h.levels.len().saturating_sub(1)).rev() {
        let (g, parent) = (&h.levels[l], &h.parents[l]);
        let mut fine: Vec<Vec3> = (0..g.len()).map(|i| in_plane(o.get(parent[i] as usize).copied().unwrap_or(Vec3::X), g.n[i], any_tangent(g.n[i]))).collect();
        smooth_orientation(g, &mut fine, LEVEL_SWEEPS, &mut count)?;
        o = fine;
    }
    Ok(o)
}

/// The lattice point of `(p, o, t, h)` nearest to `target`.
pub(crate) fn round_to(p: Vec3, o: Vec3, t: Vec3, target: Vec3, h: f32) -> Vec3 {
    let d = target - p;
    p + o * ((d.dot(o) / h).round() * h) + t * ((d.dot(t) / h).round() * h)
}

/// A point near the middle of `xi`–`xj` that lies on both tangent planes (on their average
/// plane when the two are parallel).
fn middle(xi: Vec3, ni: Vec3, xj: Vec3, nj: Vec3) -> Vec3 {
    let mid = (xi + xj) * 0.5;
    let c = ni.dot(nj);
    let (di, dj) = (ni.dot(xi - mid), nj.dot(xj - mid));
    let det = 1.0 - c * c;
    if det < 1e-4 {
        return mid + (ni + nj).normalize_or(ni) * ((di + dj) * 0.5);
    }
    let l = (di - c * dj) / det;
    let m = (dj - c * di) / det;
    mid + ni * l + nj * m
}

/// One sample of the position field: position, normal, lattice direction and lattice origin.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub x: Vec3,
    pub n: Vec3,
    pub o: Vec3,
    pub p: Vec3,
}

/// The lattice points of two samples that come nearest to each other around their middle point
/// (`b.o` already matched to `a.o`).
pub(crate) fn nearest_pair(a: Sample, b: Sample, h: f32) -> (Vec3, Vec3) {
    let m = middle(a.x, a.n, b.x, b.n);
    let corners = |s: Sample| {
        let t = s.n.cross(s.o);
        let d = m - s.p;
        let base = s.p + s.o * ((d.dot(s.o) / h).floor() * h) + t * ((d.dot(t) / h).floor() * h);
        [base, base + s.o * h, base + t * h, base + (s.o + t) * h]
    };
    let (ca, cb) = (corners(a), corners(b));
    let mut best = (f32::MAX, a.p, b.p);
    for pa in ca {
        for pb in cb {
            let d = (pa - pb).length_squared();
            if d < best.0 {
                best = (d, pa, pb);
            }
        }
    }
    (best.1, best.2)
}

/// Apply a sample's constraint to its lattice origin.
fn hold(con: Con, n: Vec3, o: Vec3, p: Vec3) -> Vec3 {
    match con {
        Con::Free => p,
        Con::Line { point, .. } => {
            let t = n.cross(o);
            p - t * (p - point).dot(t)
        }
        Con::Corner { point, .. } => point,
    }
}

fn smooth_position(g: &Graph, o: &[Vec3], p: &mut [Vec3], h: f32, sweeps: usize, count: &mut Sweeps) -> Result<(), OpError> {
    for _ in 0..sweeps {
        count.tick()?;
        for i in 0..g.len() {
            let (xi, ni, oi) = (g.x[i], g.n[i], o[i]);
            let si = g.s(i);
            if let Con::Corner { point, .. } = g.con[i] {
                p[i] = point;
                continue;
            }
            let ti = ni.cross(oi);
            let mut acc = p[i];
            let mut w = 0.0f32;
            for j in g.neighbors(i) {
                let j = *j as usize;
                let oj = match_dir(oi, o[j], g.n[j]);
                let hij = h * (0.5 * (si + g.s(j)));
                let (li, lj) = nearest_pair(Sample { x: xi, n: ni, o: oi, p: acc }, Sample { x: g.x[j], n: g.n[j], o: oj, p: p[j] }, hij);
                acc += (lj - li) / (w + 1.0);
                w += 1.0;
                acc -= ni * ni.dot(acc - xi);
            }
            let r = round_to(acc, oi, ti, xi, h * si);
            p[i] = hold(g.con[i], ni, oi, r);
        }
    }
    Ok(())
}

/// The position field of the finest level for lattice size `h` (times each sample's scale),
/// given its orientation field.
pub(crate) fn position(hier: &Hierarchy, o_fine: &[Vec3], h: f32, watch: &mut Watch) -> Result<Vec<Vec3>, OpError> {
    // Orientation of every level: the finest one carried up (averaged, matched) level by level.
    let mut orients: Vec<Vec<Vec3>> = vec![o_fine.to_vec()];
    for l in 0..hier.levels.len().saturating_sub(1) {
        let (fine, coarse, parent) = (&hier.levels[l], &hier.levels[l + 1], &hier.parents[l]);
        let prev = &orients[l];
        let mut acc: Vec<Option<Vec3>> = vec![None; coarse.len()];
        for i in 0..fine.len() {
            let c = parent[i] as usize;
            let v = prev.get(i).copied().unwrap_or(Vec3::X);
            acc[c] = Some(match acc[c] {
                None => in_plane(v, coarse.n[c], any_tangent(coarse.n[c])),
                Some(a) => in_plane(a + match_dir(a, v, fine.n[i]), coarse.n[c], a),
            });
        }
        orients.push(acc.into_iter().enumerate().map(|(c, v)| v.unwrap_or_else(|| any_tangent(coarse.n[c]))).collect());
    }
    // Start on the coarsest level whose samples are still closer than half a lattice step.
    // Start on the coarsest level, even where its samples are further apart than a lattice step:
    // a coarse start settles one lattice phase for the whole surface, where a start on a finer
    // level leaves regions that settled apart joined along lines of misfit.
    let start = hier.levels.len().saturating_sub(1);
    let Some(g) = hier.levels.get(start) else { return Ok(Vec::new()) };
    let total = COARSE_SWEEPS + LEVEL_SWEEPS * start;
    let mut count = Sweeps { watch, done: 0, total };
    let mut p: Vec<Vec3> = (0..g.len()).map(|i| hold(g.con[i], g.n[i], orients[start][i], g.x[i])).collect();
    smooth_position(g, &orients[start], &mut p, h, COARSE_SWEEPS, &mut count)?;
    for l in (0..start).rev() {
        let (g, parent, o) = (&hier.levels[l], &hier.parents[l], &orients[l]);
        let mut fine: Vec<Vec3> = (0..g.len())
            .map(|i| {
                let q = p.get(parent[i] as usize).copied().unwrap_or(g.x[i]);
                let q = q - g.n[i] * g.n[i].dot(q - g.x[i]);
                let r = round_to(q, o[i], g.n[i].cross(o[i]), g.x[i], h * g.s(i));
                hold(g.con[i], g.n[i], o[i], r)
            })
            .collect();
        smooth_position(g, o, &mut fine, h, LEVEL_SWEEPS, &mut count)?;
        p = fine;
    }
    Ok(p)
}
