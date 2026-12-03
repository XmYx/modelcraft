//! Reconstructing lower detail levels from a dense mesh: the coarse mesh whose smooth-cage
//! subdivision has exactly the dense mesh's connectivity (as many times over as it goes), and the
//! coarse positions whose subdivision comes closest to the dense ones.
//!
//! One subdivision step turns every n-sided face into n quads around a new *face point*, splits
//! every edge at an *edge point* and keeps the old vertices. In the result every edge joins an
//! edge point to an old vertex or to a face point, so the vertex graph has two colours (edge
//! points, and the rest), and in every quad the two other corners sit diagonally opposite (one
//! old vertex, one face point). Undoing a step therefore means: colour the vertex graph in two,
//! colour the diagonals of the non-edge corners in two, choose which colour is which (four
//! choices per connected part), check that every vertex fits its role (an edge point has four
//! neighbours alternating between old vertices and face points, three on an open border; a face
//! point lies inside, with as many neighbours as its coarse face has sides), read each coarse
//! face off the quads around its face point, and finally subdivide the coarse mesh again and
//! require it to line up with the dense one half-edge for half-edge. When several choices pass
//! (a regular closed grid has no corner to tell them apart), the one whose fitted subdivision
//! lands closest to the dense positions wins. Nothing is guessed: a mesh that does not line up
//! is refused with the number of quads that did not fit.
//!
//! The coarse positions are a least-squares fit (conjugate gradients on the normal equations of
//! [`Refine`]), so an exactly subdivided mesh gives its cage back.

use glam::Vec3;
use modelcraft_mesh::{NONE, PolyMesh, Polygon};

use crate::detail::{MAX_DETAIL_LEVEL, Refine};

/// Largest dense mesh (faces) reconstructing takes on.
pub const MAX_FACES: usize = 16_000_000;
/// Weight multiplications one position fit may spend; it stops earlier once it has converged.
const FIT_WORK: usize = 300_000_000;
const MAX_FIT_ITERATIONS: usize = 300;
const MIN_FIT_ITERATIONS: usize = 4;
/// Connected parts whose ambiguous colouring is settled by trying every choice; any further
/// ambiguous part takes the first choice that fits.
const MAX_SETTLED_PARTS: usize = 16;
/// Rotations tried when lining up the subdivided coarse mesh with the dense one at a vertex.
const MAX_SEED_TRIES: usize = 64;

/// One smooth-cage subdivision step (the caller's, so this crate stays free of the operations).
pub type Subdivide<'a> = &'a dyn Fn(&PolyMesh) -> Option<PolyMesh>;

/// What [`reconstruct`] found.
#[derive(Clone, Debug)]
pub struct Reconstruction {
    /// The coarsest level, with positions fitted to the dense mesh, its UVs taken from the dense
    /// corners at the coarse vertices and each face's patch from its first quad.
    pub cage: PolyMesh,
    /// Levels between the cage and the dense mesh (at least one).
    pub levels: u8,
    /// `cage` subdivided `levels` times: the dense connectivity in the subdivision's order.
    pub fine: PolyMesh,
    /// For each vertex of `fine`, the dense vertex it is.
    pub vertex_of: Vec<u32>,
    /// For each face of `fine`, the dense face it is.
    pub face_of: Vec<u32>,
}

/// Why no lower level could be reconstructed.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ReconstructError {
    #[error("the mesh has no faces")]
    Empty,
    #[error("the mesh has {0} faces, more than lower levels can be reconstructed for")]
    TooLarge(usize),
    #[error("{count} of the {total} faces are not quads: only a mesh of quads can come from subdividing")]
    NotQuads { count: usize, total: usize },
    #[error("{0} points are on no face")]
    LoosePoints(usize),
    #[error("{count} of the {total} quads do not fit a subdivided mesh, so there is no lower level to reconstruct")]
    Misfit { count: usize, total: usize },
}

/// Find up to `max_levels` (at most [`MAX_DETAIL_LEVEL`]) lower levels below `dense`.
pub fn reconstruct(dense: &PolyMesh, max_levels: u8, subdivide: Subdivide) -> Result<Reconstruction, ReconstructError> {
    let (nv, nf) = (dense.vertex_count(), dense.face_count());
    if nf == 0 {
        return Err(ReconstructError::Empty);
    }
    if nf > MAX_FACES {
        return Err(ReconstructError::TooLarge(nf));
    }
    let not_quads = (0..nf as u32).filter(|f| dense.face_len(*f) != 4).count();
    if not_quads > 0 {
        return Err(ReconstructError::NotQuads { count: not_quads, total: nf });
    }
    let loose = (0..nv as u32).filter(|v| dense.vertex_half_edge(*v) == NONE).count();
    if loose > 0 {
        return Err(ReconstructError::LoosePoints(loose));
    }
    let max_levels = max_levels.clamp(1, MAX_DETAIL_LEVEL) as usize;
    let misfit = |count: usize| ReconstructError::Misfit { count: count.min(nf), total: nf };
    // chain[k] maps the vertices of level k+1 below the dense mesh to those of level k.
    let mut chain: Vec<Vec<u32>> = Vec::new();
    let mut coarse: Option<PolyMesh> = None;
    while chain.len() < max_levels {
        let m = coarse.as_ref().unwrap_or(dense);
        if !chain.is_empty() && (0..m.face_count() as u32).any(|f| m.face_len(f) != 4) {
            break;
        }
        match unsubdivide(m, subdivide) {
            Ok(level) => {
                chain.push(level.v_of);
                coarse = Some(level.coarse);
            }
            Err(count) if chain.is_empty() => return Err(misfit(count)),
            Err(_) => break,
        }
    }
    let Some(cage) = coarse else { return Err(misfit(nf)) };
    let seeds: Vec<u32> = (0..cage.vertex_count() as u32).map(|c| chain.iter().rev().fold(c, |v, map| map.get(v as usize).copied().unwrap_or(NONE))).collect();
    let mut fine = cage.clone();
    for _ in 0..chain.len() {
        fine = subdivide(&fine).ok_or_else(|| misfit(nf))?;
    }
    let (vertex_of, face_of) = correspond(&fine, dense, &seeds).map_err(misfit)?;
    Ok(Reconstruction { cage, levels: chain.len() as u8, fine, vertex_of, face_of })
}

/// The role of a vertex in one subdivision step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Old,
    Edge,
    Face,
}

/// One level down: the coarse mesh (fitted positions), which fine vertex each coarse one is, and
/// how far the fitted subdivision stays from the fine positions (root mean square).
struct Level {
    coarse: PolyMesh,
    v_of: Vec<u32>,
    residual: f32,
}

fn at<T: Copy>(v: &[T], i: u32, or: T) -> T {
    v.get(i as usize).copied().unwrap_or(or)
}

fn put<T>(v: &mut [T], i: u32, value: T) {
    if let Some(s) = v.get_mut(i as usize) {
        *s = value;
    }
}

/// The corner diagonally opposite the origin of `h` in its quad.
fn opposite(m: &PolyMesh, h: u32) -> u32 {
    m.origin(m.next(m.next(h)))
}

/// Undo one subdivision step of an all-quad mesh, or say how many quads did not fit.
fn unsubdivide(m: &PolyMesh, subdivide: Subdivide) -> Result<Level, usize> {
    let (nv, nf) = (m.vertex_count(), m.face_count());
    // Connected parts, and the two colours of the vertex graph.
    let mut part = vec![NONE; nv];
    let mut colour = vec![0u8; nv];
    let mut odd: Vec<bool> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for s in 0..nv as u32 {
        if at(&part, s, 0) != NONE {
            continue;
        }
        let p = odd.len() as u32;
        odd.push(false);
        put(&mut part, s, p);
        stack.push(s);
        while let Some(v) = stack.pop() {
            let c = at(&colour, v, 0);
            for w in m.vertex_neighbors(v) {
                match part.get(w as usize).copied() {
                    Some(NONE) => {
                        put(&mut part, w, p);
                        put(&mut colour, w, 1 - c);
                        stack.push(w);
                    }
                    Some(_) if at(&colour, w, 0) == c => put(&mut odd, p, true),
                    _ => {}
                }
            }
        }
    }
    let parts = odd.len();
    // The diagonal colours within each (part, colour); a class that splits in pieces or does not
    // two-colour cannot hold the old vertices and face points.
    let mut diag = vec![NONE; nv];
    let mut seen_class = vec![false; parts * 2];
    let mut bad_class = vec![false; parts * 2];
    for s in 0..nv as u32 {
        if at(&diag, s, 0) != NONE {
            continue;
        }
        let class = at(&part, s, 0) as usize * 2 + at(&colour, s, 0) as usize;
        if seen_class.get(class).copied().unwrap_or(true) {
            put(&mut bad_class, class as u32, true);
        }
        put(&mut seen_class, class as u32, true);
        put(&mut diag, s, 0);
        stack.push(s);
        while let Some(v) = stack.pop() {
            let c = at(&diag, v, 0);
            for h in m.vertex_out(v) {
                if m.face_of(h) == NONE {
                    continue;
                }
                let w = opposite(m, h);
                match diag.get(w as usize).copied() {
                    Some(NONE) => {
                        put(&mut diag, w, 1 - c);
                        stack.push(w);
                    }
                    Some(d) if d == c => put(&mut bad_class, class as u32, true),
                    _ => {}
                }
            }
        }
    }
    // Candidate k: edge points take colour k / 2, old vertices diagonal colour k % 2.
    let role = |v: u32, k: usize| {
        if at(&colour, v, 0) as usize == k / 2 {
            Role::Edge
        } else if at(&diag, v, 0) as usize == k % 2 {
            Role::Old
        } else {
            Role::Face
        }
    };
    let structural = |p: usize, k: usize| !odd.get(p).copied().unwrap_or(true) && !bad_class.get(p * 2 + (1 - k / 2)).copied().unwrap_or(true);
    let mut misfit = vec![[0usize; 4]; parts];
    for k in 0..4 {
        let fits: Vec<bool> = (0..nv as u32).map(|v| vertex_fits(m, v, |w| role(w, k))).collect();
        for f in 0..nf as u32 {
            let p = at(&part, m.origin(m.face_half_edge(f)), 0) as usize;
            let bad = !structural(p, k) || m.face_vertices(f).any(|v| !at(&fits, v, false));
            if bad && let Some(c) = misfit.get_mut(p).and_then(|x| x.get_mut(k)) {
                *c += 1;
            }
        }
    }
    let valid: Vec<Vec<usize>> = misfit.iter().map(|m| (0..4).filter(|k| m.get(*k) == Some(&0)).collect()).collect();
    let unfit: usize = misfit.iter().zip(&valid).filter(|(_, v)| v.is_empty()).map(|(m, _)| m.iter().copied().min().unwrap_or(0)).sum();
    if unfit > 0 || valid.iter().any(Vec::is_empty) {
        return Err(unfit.max(1));
    }
    let mut choice: Vec<usize> = valid.iter().map(|v| v.first().copied().unwrap_or(0)).collect();
    let roles = |choice: &[usize]| -> Vec<Role> { (0..nv as u32).map(|v| role(v, at(choice, at(&part, v, 0), 0))).collect() };
    let mut best = build(m, &roles(&choice), subdivide);
    for (p, options) in valid.iter().enumerate().filter(|(_, o)| o.len() > 1).take(MAX_SETTLED_PARTS) {
        for &k in options.iter().skip(1) {
            let keep = at(&choice, p as u32, 0);
            put(&mut choice, p as u32, k);
            let next = build(m, &roles(&choice), subdivide);
            let better = match (&best, &next) {
                (Err(_), Ok(_)) => true,
                (Ok(b), Ok(n)) => n.residual < b.residual,
                _ => false,
            };
            if better {
                best = next;
            } else {
                put(&mut choice, p as u32, keep);
            }
        }
    }
    best
}

/// Whether `v` can play the role `role(v)` gives it.
fn vertex_fits(m: &PolyMesh, v: u32, role: impl Fn(u32) -> Role) -> bool {
    match role(v) {
        Role::Old => true,
        Role::Face => !m.is_boundary_vertex(v) && m.vertex_out(v).count() >= 3,
        Role::Edge => {
            let around: Vec<Role> = m.vertex_neighbors(v).take(5).map(&role).collect();
            let old = around.iter().filter(|r| **r == Role::Old).count();
            if m.is_boundary_vertex(v) {
                around.len() == 3 && old == 2
            } else {
                around.len() == 4 && old == 2 && around.first() != around.get(1) && around.get(1) != around.get(2)
            }
        }
    }
}

/// The coarse mesh for one choice of roles, checked by subdividing it again and lining it up.
fn build(m: &PolyMesh, roles: &[Role], subdivide: Subdivide) -> Result<Level, usize> {
    let nf = m.face_count();
    let mut index = vec![NONE; roles.len()];
    let mut v_of = Vec::new();
    let mut positions = Vec::new();
    for (v, r) in roles.iter().enumerate() {
        if *r == Role::Old {
            put(&mut index, v as u32, v_of.len() as u32);
            v_of.push(v as u32);
            positions.push(m.position(v as u32));
        }
    }
    let uvs = m.has_uvs();
    let mut polygons = Vec::new();
    for (v, r) in roles.iter().enumerate() {
        if *r != Role::Face {
            continue;
        }
        let mut p = Polygon::new(Vec::new());
        let mut corner_uvs = Vec::new();
        for h in m.vertex_out(v as u32) {
            let f = m.face_of(h);
            let corner = m.next(m.next(h));
            let c = at(&index, m.origin(corner), NONE);
            if f == NONE || c == NONE {
                return Err(nf);
            }
            if p.verts.is_empty() {
                p.patch = m.patch(f);
            }
            p.verts.push(c);
            corner_uvs.push(m.uv(corner));
        }
        if uvs {
            p.uvs = Some(corner_uvs);
        }
        polygons.push(p);
    }
    let (coarse, report) = PolyMesh::build(positions, polygons).map_err(|_| nf)?;
    if !report.is_clean() {
        return Err(nf);
    }
    let fine = subdivide(&coarse).ok_or(nf)?;
    let (vmap, _) = correspond(&fine, m, &v_of)?;
    let target: Vec<Vec3> = vmap.iter().map(|d| m.position(*d)).collect();
    let (fitted, residual) = fit(&coarse, &target);
    let mut coarse = coarse;
    coarse.set_positions(&fitted).map_err(|_| nf)?;
    Ok(Level { coarse, v_of, residual })
}

/// Line `a` up with `b` half-edge for half-edge, vertex `i` of `a` going to `seeds[i]` for every
/// seed. Gives the vertex and face maps from `a` to `b`, or how many faces of `b` stayed unmatched.
fn correspond(a: &PolyMesh, b: &PolyMesh, seeds: &[u32]) -> Result<(Vec<u32>, Vec<u32>), usize> {
    let all = b.face_count().max(1);
    if a.vertex_count() != b.vertex_count() || a.face_count() != b.face_count() || a.half_edge_count() != b.half_edge_count() {
        return Err(all);
    }
    let mut st = Matcher::new(a.half_edge_count(), a.vertex_count(), a.face_count());
    for (s, &t) in seeds.iter().enumerate() {
        let s = s as u32;
        if at(&st.v.0, s, 0) != NONE {
            continue;
        }
        let ha = a.vertex_half_edge(s);
        if ha == NONE {
            continue;
        }
        for hb in b.vertex_out(t).take(MAX_SEED_TRIES) {
            st.log.clear();
            if st.spread(a, b, ha, hb, seeds) {
                break;
            }
            st.rollback();
        }
    }
    let unmatched = st.f.1.iter().filter(|x| **x == NONE).count();
    if unmatched > 0 || st.v.0.contains(&NONE) {
        return Err(unmatched.max(1));
    }
    Ok((st.v.0, st.f.0))
}

/// A one-to-one map both ways.
type Pairing = (Vec<u32>, Vec<u32>);

struct Matcher {
    h: Pairing,
    v: Pairing,
    f: Pairing,
    /// What the current attempt set: (which map, index in `a`, index in `b`).
    log: Vec<(u8, u32, u32)>,
}

impl Matcher {
    fn new(nh: usize, nv: usize, nf: usize) -> Matcher {
        Matcher { h: (vec![NONE; nh], vec![NONE; nh]), v: (vec![NONE; nv], vec![NONE; nv]), f: (vec![NONE; nf], vec![NONE; nf]), log: Vec::new() }
    }

    fn map(&mut self, which: u8) -> &mut Pairing {
        match which {
            0 => &mut self.h,
            1 => &mut self.v,
            _ => &mut self.f,
        }
    }

    /// Pair `x` with `y` in map `which`: true when they are now paired, false on a conflict.
    fn pair(&mut self, which: u8, x: u32, y: u32) -> bool {
        let (fwd, back) = self.map(which);
        let (fx, by) = (at(fwd, x, 0), at(back, y, 0));
        if fx != NONE || by != NONE || x as usize >= fwd.len() || y as usize >= back.len() {
            return fx == y;
        }
        put(fwd, x, y);
        put(back, y, x);
        self.log.push((which, x, y));
        true
    }

    fn rollback(&mut self) {
        for (which, x, y) in std::mem::take(&mut self.log) {
            let (fwd, back) = self.map(which);
            put(fwd, x, NONE);
            put(back, y, NONE);
        }
    }

    fn spread(&mut self, a: &PolyMesh, b: &PolyMesh, ha: u32, hb: u32, seeds: &[u32]) -> bool {
        let mut stack = vec![(ha, hb)];
        while let Some((x, y)) = stack.pop() {
            if (x == NONE) != (y == NONE) {
                return false;
            }
            if x == NONE {
                continue;
            }
            let known = at(&self.h.0, x, NONE);
            if known != NONE {
                if known != y {
                    return false;
                }
                continue;
            }
            if !self.pair(0, x, y) {
                return false;
            }
            let (ox, oy) = (a.origin(x), b.origin(y));
            if seeds.get(ox as usize).is_some_and(|s| *s != oy) || !self.pair(1, ox, oy) {
                return false;
            }
            let (fx, fy) = (a.face_of(x), b.face_of(y));
            if (fx == NONE) != (fy == NONE) {
                return false;
            }
            if fx != NONE {
                if !self.pair(2, fx, fy) {
                    return false;
                }
                stack.push((a.next(x), b.next(y)));
            }
            stack.push((a.twin(x), b.twin(y)));
        }
        true
    }
}

fn dot(a: &[Vec3], b: &[Vec3]) -> [f64; 3] {
    a.iter().zip(b).fold([0.0; 3], |s, (x, y)| [s[0] + f64::from(x.x * y.x), s[1] + f64::from(x.y * y.y), s[2] + f64::from(x.z * y.z)])
}

fn ratio(n: [f64; 3], d: [f64; 3]) -> Vec3 {
    let r = |n: f64, d: f64| if d > 1e-300 && n.is_finite() { (n / d) as f32 } else { 0.0 };
    Vec3::new(r(n[0], d[0]), r(n[1], d[1]), r(n[2], d[2]))
}

/// Iterations a fit may take for a map with `weights` weights.
fn fit_iterations(weights: usize) -> usize {
    (FIT_WORK / weights.max(1)).clamp(MIN_FIT_ITERATIONS, MAX_FIT_ITERATIONS)
}

/// Coarse positions whose subdivision comes closest to `target` (fine positions in the
/// subdivision's order), starting from the coarse mesh's own, and the root mean square misfit.
fn fit(coarse: &PolyMesh, target: &[Vec3]) -> (Vec<Vec3>, f32) {
    let r = Refine::new(coarse);
    let start = coarse.positions().to_vec();
    if r.fine_count() != target.len() || target.is_empty() {
        return (start, f32::INFINITY);
    }
    let mut x = start.clone();
    let mut res: Vec<Vec3> = target.iter().zip(r.apply(&x)).map(|(t, s)| *t - s).collect();
    let mut g = r.apply_transpose(&res);
    let mut p = g.clone();
    let mut gg = dot(&g, &g);
    let g0 = gg;
    for _ in 0..fit_iterations(r.weight_count()) {
        if (0..3).all(|i| gg[i] <= g0[i] * 1e-12 + 1e-30) {
            break;
        }
        let q = r.apply(&p);
        let alpha = ratio(gg, dot(&q, &q));
        for (xi, pi) in x.iter_mut().zip(&p) {
            *xi += *pi * alpha;
        }
        for (ri, qi) in res.iter_mut().zip(&q) {
            *ri -= *qi * alpha;
        }
        g = r.apply_transpose(&res);
        let next = dot(&g, &g);
        let beta = ratio(next, gg);
        for (pi, gi) in p.iter_mut().zip(&g) {
            *pi = *gi + *pi * beta;
        }
        gg = next;
    }
    if !x.iter().all(|v| v.is_finite()) {
        return (start, f32::INFINITY);
    }
    let misfit: Vec<Vec3> = target.iter().zip(r.apply(&x)).map(|(t, s)| *t - s).collect();
    let sum: f64 = misfit.iter().map(|d| f64::from(d.length_squared())).sum();
    (x, (sum / target.len() as f64).sqrt() as f32)
}

#[cfg(test)]
#[path = "reconstruct_tests.rs"]
mod tests;
