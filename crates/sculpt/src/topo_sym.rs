//! Topological symmetry: which vertex mirrors which, found from how the mesh is connected
//! rather than where its vertices are, so a mirrored stroke still lands on the right vertex
//! after the mesh has been posed or deformed on one side only.
//!
//! A mirror symmetry of a polygon mesh maps half-edges to half-edges and reverses the order of
//! every face loop. The walk starts from a seed edge and its known image and spreads over the
//! half-edge structure breadth first: if half-edge `h` maps to `g`, then `next(h)` maps to
//! `prev(g)` and `twin(h)` maps to `twin(g)`, and the vertex `h` starts at maps to the vertex
//! `g` ends at. Every half-edge is assigned once, so the walk ends after at most twice the
//! half-edge count steps and uses no recursion. Faces of different sizes, a half-edge or a
//! vertex asked to map to two different places, or a vertex the walk never reached all mean the
//! topology is not symmetric from that seed: the whole mapping fails with the number of such
//! vertices. Nothing is guessed.
//!
//! Two kinds of seed:
//! - an edge lying on the mirror plane (`across: false`): both its vertices are their own
//!   mirror and its two faces swap sides. It must have a face on both sides.
//! - an edge crossing the mirror plane (`across: true`): its two vertices swap and each of its
//!   faces is its own mirror (a mesh with no edges on the plane, like a box of one segment).

use std::collections::VecDeque;

use modelcraft_mesh::{NONE, PolyMesh};
use serde::{Deserialize, Serialize};

/// Most vertices a pairing is found for.
pub const MAX_VERTICES: usize = 20_000_000;
/// Most seed edges the automatic search tries.
pub const MAX_SEED_TRIES: usize = 16;

/// Where the walk starts: the edge between vertices `a` and `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TopoSeed {
    pub a: u32,
    pub b: u32,
    /// The edge crosses the mirror plane (`a` and `b` mirror each other) instead of lying on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub across: bool,
}

/// Why no pairing could be found.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TopoSymError {
    #[error("the mesh has no vertices")]
    Empty,
    #[error("the mesh has {0} vertices; topological symmetry works up to {max}", max = MAX_VERTICES)]
    TooLarge(usize),
    #[error("vertex {vertex} is not in the mesh ({count} vertices)")]
    OutOfRange { vertex: u32, count: usize },
    #[error("vertices {a} and {b} share no edge")]
    NoEdge { a: u32, b: u32 },
    #[error("the edge from {a} to {b} is on the border of the mesh; pick an edge with a face on both sides")]
    BoundaryEdge { a: u32, b: u32 },
    #[error("the topology is not symmetric from this edge: {unmatched} of {total} vertices have no mirror partner")]
    Asymmetric { unmatched: usize, total: usize },
    #[error("no edge on the mirror plane was found; select one")]
    NoSeed,
    #[error("the mesh could not be read: {0}")]
    Mesh(String),
}

/// The mirror partner of every vertex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopoPairs {
    seed: TopoSeed,
    pair: Vec<u32>,
    /// For each vertex, one of its edge neighbours: its tangent frame points that way, and its
    /// partner's frame points at that neighbour's partner.
    frame_ref: Vec<u32>,
    seam: usize,
}

impl TopoPairs {
    pub fn seed(&self) -> TopoSeed {
        self.seed
    }
    /// The partner of `v` (`v` itself on the seam).
    pub fn pair(&self, v: u32) -> Option<u32> {
        self.pair.get(v as usize).copied().filter(|p| *p != NONE)
    }
    /// The edge neighbour `v`'s tangent frame points at.
    pub fn frame_ref(&self, v: u32) -> Option<u32> {
        self.frame_ref.get(v as usize).copied().filter(|p| *p != NONE)
    }
    pub fn len(&self) -> usize {
        self.pair.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pair.is_empty()
    }
    /// Vertices that are their own mirror.
    pub fn seam_count(&self) -> usize {
        self.seam
    }
    pub fn heap_bytes(&self) -> usize {
        (self.pair.capacity() + self.frame_ref.capacity()) * 4
    }
}

fn mark(bad: &mut [bool], v: u32) {
    if let Some(b) = bad.get_mut(v as usize) {
        *b = true;
    }
}

/// The half-edge from `a` to `b`, after checking both ids.
fn seed_half_edge(mesh: &PolyMesh, seed: TopoSeed) -> Result<u32, TopoSymError> {
    let count = mesh.vertex_count();
    for v in [seed.a, seed.b] {
        if v as usize >= count {
            return Err(TopoSymError::OutOfRange { vertex: v, count });
        }
    }
    if seed.a == seed.b {
        return Err(TopoSymError::NoEdge { a: seed.a, b: seed.b });
    }
    mesh.vertex_out(seed.a).find(|h| mesh.dest(*h) == seed.b).ok_or(TopoSymError::NoEdge { a: seed.a, b: seed.b })
}

/// Pair every vertex of `mesh` with its mirror, walking from `seed`. See the module documentation.
pub fn find_pairs(mesh: &PolyMesh, seed: TopoSeed) -> Result<TopoPairs, TopoSymError> {
    let nv = mesh.vertex_count();
    if nv == 0 {
        return Err(TopoSymError::Empty);
    }
    if nv > MAX_VERTICES {
        return Err(TopoSymError::TooLarge(nv));
    }
    let h0 = seed_half_edge(mesh, seed)?;
    let g0 = if seed.across { h0 } else { mesh.twin(h0) };
    if !seed.across && (mesh.face_of(h0) == NONE || mesh.face_of(g0) == NONE) {
        return Err(TopoSymError::BoundaryEdge { a: seed.a, b: seed.b });
    }
    let nh = mesh.half_edge_count();
    let face_len: Vec<usize> = (0..mesh.face_count() as u32).map(|f| mesh.face_len(f)).collect();
    let size = |h: u32| {
        let f = mesh.face_of(h);
        if f == NONE { None } else { Some(face_len.get(f as usize).copied().unwrap_or(0)) }
    };
    let mut he_map = vec![NONE; nh];
    let mut vmap = vec![NONE; nv];
    let mut bad = vec![false; nv];
    let mut queue = VecDeque::from([(h0, g0)]);
    // Every half-edge is assigned at most once and each assignment queues two pairs.
    let mut budget = 2 * nh + 2;
    while let Some((h, g)) = queue.pop_front() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if h as usize >= nh || g as usize >= nh {
            continue;
        }
        let Some(slot) = he_map.get_mut(h as usize) else { continue };
        if *slot == g {
            continue;
        }
        if *slot != NONE {
            // Asked to map to two different half-edges: not symmetric here.
            mark(&mut bad, mesh.origin(h));
            continue;
        }
        *slot = g;
        if size(h) != size(g) {
            mark(&mut bad, mesh.origin(h));
            mark(&mut bad, mesh.dest(h));
            continue;
        }
        let (o, m) = (mesh.origin(h), mesh.dest(g));
        match vmap.get_mut(o as usize) {
            Some(x) if *x == NONE => *x = m,
            Some(x) if *x == m => {}
            _ => mark(&mut bad, o),
        }
        queue.push_back((mesh.next(h), mesh.prev(g)));
        queue.push_back((mesh.twin(h), mesh.twin(g)));
    }
    let mut unmatched = 0;
    let mut seam = 0;
    for v in 0..nv {
        let p = vmap.get(v).copied().unwrap_or(NONE);
        let back = vmap.get(p as usize).copied().unwrap_or(NONE);
        if p == NONE || back as usize != v || bad.get(v).copied().unwrap_or(true) {
            unmatched += 1;
        } else if p as usize == v {
            seam += 1;
        }
    }
    if unmatched > 0 {
        return Err(TopoSymError::Asymmetric { unmatched, total: nv });
    }
    let frame_ref = (0..nv as u32).map(|v| mesh.vertex_out(v).next().map(|h| mesh.dest(h)).unwrap_or(NONE)).collect();
    Ok(TopoPairs { seed, pair: vmap, frame_ref, seam })
}

/// Pair the vertices from the edge from `a` to `b`, whichever way it meets the mirror plane:
/// lying on it is tried first, then crossing it.
pub fn find_pairs_from_edge(mesh: &PolyMesh, a: u32, b: u32) -> Result<TopoPairs, TopoSymError> {
    match find_pairs(mesh, TopoSeed { a, b, across: false }) {
        Ok(p) => Ok(p),
        Err(first @ (TopoSymError::OutOfRange { .. } | TopoSymError::NoEdge { .. } | TopoSymError::Empty | TopoSymError::TooLarge(_))) => Err(first),
        // Both failed: the count from lying on the plane says more, unless that edge could not
        // lie on it at all.
        Err(first) => {
            find_pairs(mesh, TopoSeed { a, b, across: true }).map_err(|second| if matches!(first, TopoSymError::BoundaryEdge { .. }) { second } else { first })
        }
    }
}

/// Find a seed on the plane through the origin across `axis` (0 X, 1 Y, 2 Z) from the vertex
/// positions `positions` (one per vertex of `mesh`): edges lying on the plane first, then edges
/// crossing it between mirror-image vertices, nearest the plane first, at most
/// [`MAX_SEED_TRIES`] of them.
pub fn find_pairs_on_plane(mesh: &PolyMesh, positions: &[glam::Vec3], axis: usize) -> Result<TopoPairs, TopoSymError> {
    let nv = mesh.vertex_count();
    if nv == 0 {
        return Err(TopoSymError::Empty);
    }
    if positions.len() != nv {
        return Err(TopoSymError::Mesh("the positions do not fit the mesh".into()));
    }
    let axis = axis.min(2);
    let (lo, hi) =
        positions.iter().filter(|p| p.is_finite()).fold((glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
    let extent = (hi - lo).max_element();
    let tol = if extent.is_finite() && extent > 0.0 { extent * 1e-3 } else { 1e-6 };
    let mut on: Vec<(f32, u32)> = Vec::new();
    let mut across: Vec<(f32, u32)> = Vec::new();
    for e in 0..mesh.edge_count() as u32 {
        let (a, b) = mesh.edge_vertices(e);
        let (Some(pa), Some(pb)) = (positions.get(a as usize), positions.get(b as usize)) else { continue };
        let (xa, xb) = (pa[axis], pb[axis]);
        if !(xa.is_finite() && xb.is_finite()) {
            continue;
        }
        if xa.abs() <= tol && xb.abs() <= tol && !mesh.is_boundary_edge(e) {
            on.push((xa.abs() + xb.abs(), e));
        } else if xa * xb < 0.0 {
            let mut mirrored = *pb;
            mirrored[axis] = -mirrored[axis];
            let d = pa.distance(mirrored);
            if d <= tol {
                across.push((d, e));
            }
        }
    }
    on.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    across.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let tries = on.iter().map(|c| (c.1, false)).chain(across.iter().map(|c| (c.1, true))).take(MAX_SEED_TRIES);
    let mut last = TopoSymError::NoSeed;
    for (e, cross) in tries {
        let (a, b) = mesh.edge_vertices(e);
        match find_pairs(mesh, TopoSeed { a, b, across: cross }) {
            Ok(p) => return Ok(p),
            Err(err) => last = err,
        }
    }
    Err(last)
}

/// Mirror the displacement `d` of a vertex into its partner's frame. The frames are
/// `(normal, tangent)` pairs; the tangent points along an edge towards a vertex whose partner
/// the other tangent points at. A mirror keeps the normal and the tangent and flips the third
/// axis.
pub fn mirror_displacement(d: glam::Vec3, from: (glam::Vec3, glam::Vec3), to: (glam::Vec3, glam::Vec3)) -> glam::Vec3 {
    let Some((n, t, b)) = frame(from) else { return glam::Vec3::ZERO };
    let Some((n2, t2, b2)) = frame(to) else { return glam::Vec3::ZERO };
    n2 * d.dot(n) + t2 * d.dot(t) - b2 * d.dot(b)
}

/// An orthonormal frame from a normal and a direction along the surface.
fn frame((n, dir): (glam::Vec3, glam::Vec3)) -> Option<(glam::Vec3, glam::Vec3, glam::Vec3)> {
    let n = n.try_normalize()?;
    let t = (dir - n * dir.dot(n)).try_normalize()?;
    Some((n, t, n.cross(t)))
}

#[cfg(test)]
#[path = "topo_sym_tests.rs"]
mod tests;
