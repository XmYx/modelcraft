//! The decimation as it was before it was made faster, kept only for the tests: the fast one in
//! [`crate::decimate`] must give the same result, bit for bit, since history steps replay it when
//! a project opens. Do not change this file; it is the reference.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::{DVec3, Vec2, Vec3};

use crate::decimate::KEEP_FACTOR;
use crate::{OpError, OpResult, PolyMesh, Polygon, rebuild};

/// How strongly a border plane counts next to a face plane.
const BORDER_WEIGHT: f64 = 1000.0;
/// A collapse may not turn a triangle further than this from where it faced (cosine).
const MIN_TURN_COS: f64 = 0.2;

/// A symmetric 4×4 quadric, upper triangle.
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(n: DVec3, d: f64, w: f64) -> Quadric {
        let (a, b, c) = (n.x, n.y, n.z);
        Quadric([a * a, a * b, a * c, a * d, b * b, b * c, b * d, c * c, c * d, d * d].map(|x| x * w))
    }
    fn add(&mut self, o: &Quadric) {
        for (x, y) in self.0.iter_mut().zip(&o.0) {
            *x += *y;
        }
    }
    fn sum(a: &Quadric, b: &Quadric) -> Quadric {
        let mut q = *a;
        q.add(b);
        q
    }
    fn error(&self, p: DVec3) -> f64 {
        let q = &self.0;
        let (x, y, z) = (p.x, p.y, p.z);
        q[0] * x * x
            + 2.0 * q[1] * x * y
            + 2.0 * q[2] * x * z
            + 2.0 * q[3] * x
            + q[4] * y * y
            + 2.0 * q[5] * y * z
            + 2.0 * q[6] * y
            + q[7] * z * z
            + 2.0 * q[8] * z
            + q[9]
    }
}

/// A candidate: move vertex `from` onto `to`, and `to` a share `t` of the way to `from`.
struct Candidate {
    cost: f64,
    from: u32,
    to: u32,
    t: f64,
    /// The versions of both vertices when the cost was computed; a stale candidate is skipped.
    stamp: (u32, u32),
}

impl PartialEq for Candidate {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Candidate {
    // The heap gives the largest first: the cheapest collapse is the largest, ties by index so
    // the order never depends on anything but the mesh.
    fn cmp(&self, o: &Self) -> Ordering {
        o.cost.total_cmp(&self.cost).then_with(|| (o.from, o.to).cmp(&(self.from, self.to)))
    }
}

struct Work {
    pos: Vec<DVec3>,
    tris: Vec<[u32; 3]>,
    uvs: Vec<[Vec2; 3]>,
    /// Corner colours of each triangle (they do not change when an edge collapses).
    colors: Vec<[[f32; 4]; 3]>,
    patch: Vec<u32>,
    alive: Vec<bool>,
    vtris: Vec<Vec<u32>>,
    quadric: Vec<Quadric>,
    version: Vec<u32>,
    has_uvs: bool,
    has_colors: bool,
    /// Keep weight per vertex, 0..1 (empty: none).
    keep: Vec<f64>,
}

fn same_uv(a: Vec2, b: Vec2) -> bool {
    a.distance_squared(b) <= 1e-12
}

impl Work {
    fn corner(&self, t: u32, v: u32) -> Option<usize> {
        self.tris.get(t as usize)?.iter().position(|x| *x == v)
    }

    fn normal(&self, tri: &[u32; 3]) -> DVec3 {
        let p = |i: u32| self.pos.get(i as usize).copied().unwrap_or_default();
        (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]))
    }

    /// The live triangles on the edge between `a` and `b`.
    fn edge_tris(&self, a: u32, b: u32) -> Vec<u32> {
        let ts = self.vtris.get(a as usize).map(Vec::as_slice).unwrap_or_default();
        ts.iter().copied().filter(|t| self.tris.get(*t as usize).is_some_and(|tri| tri.contains(&b))).collect()
    }

    /// The vertices joined to `v` by an edge, sorted.
    fn neighbours(&self, v: u32) -> Vec<u32> {
        let mut out: Vec<u32> =
            self.vtris.get(v as usize).into_iter().flatten().filter_map(|t| self.tris.get(*t as usize)).flatten().copied().filter(|w| *w != v).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// A vertex inside one patch with one UV and one colour, away from open edges: it may move
    /// along an edge, carrying its UV and colour with it.
    fn free(&self, v: u32) -> bool {
        let Some(around) = self.vtris.get(v as usize) else { return false };
        let Some(first) = around.first() else { return false };
        let patch = self.patch.get(*first as usize);
        let at = |t: u32| self.corner(t, v);
        let uv0 = at(*first).and_then(|c| self.uvs.get(*first as usize).map(|u| u[c]));
        let col0 = at(*first).and_then(|c| self.colors.get(*first as usize).map(|k| k[c]));
        around.iter().all(|t| {
            self.patch.get(*t as usize) == patch
                && (!self.has_uvs || at(*t).and_then(|c| self.uvs.get(*t as usize).map(|u| u[c])).zip(uv0).is_some_and(|(a, b)| same_uv(a, b)))
                && (!self.has_colors || at(*t).and_then(|c| self.colors.get(*t as usize).map(|k| k[c])) == col0)
        }) && self.neighbours(v).iter().all(|w| self.edge_tris(v, *w).len() == 2)
    }

    /// May `from` move onto `to`, and what would it cost? `None`: not allowed. With it, how far
    /// `to` moves towards `from` (0: stays).
    fn cost(&self, from: u32, to: u32) -> Option<(f64, f64)> {
        let on_edge = self.edge_tris(from, to);
        if on_edge.is_empty() || on_edge.len() > 2 {
            return None;
        }
        let around = self.vtris.get(from as usize)?;
        // The link condition: the two ends share exactly the vertices opposite the edge, or the
        // collapse would pinch the surface.
        let (nf, nt) = (self.neighbours(from), self.neighbours(to));
        let shared = nf.iter().filter(|v| nt.binary_search(v).is_ok()).count();
        if shared != on_edge.len() {
            return None;
        }
        // An open edge keeps its outline: a vertex on one only moves along it.
        let open = |a: u32, b: u32| self.edge_tris(a, b).len() == 1;
        if on_edge.len() == 2 && nf.iter().any(|w| open(from, *w)) {
            return None;
        }
        // Patches: every patch around `from` must also lie on the edge, so the line between two
        // patches only slides along itself.
        let edge_patch = |p: u32| on_edge.iter().any(|t| self.patch.get(*t as usize).copied() == Some(p));
        if around.iter().any(|t| !edge_patch(self.patch.get(*t as usize).copied().unwrap_or(0))) {
            return None;
        }
        // UVs: every UV `from` has must be carried over by a triangle on the edge.
        if self.has_uvs {
            for t in around {
                let Some(c) = self.corner(*t, from) else { continue };
                let uv = self.uvs.get(*t as usize).map(|u| u[c])?;
                let mut target: Option<Vec2> = None;
                for e in &on_edge {
                    let (Some(cf), Some(ct)) = (self.corner(*e, from), self.corner(*e, to)) else { continue };
                    let Some(eu) = self.uvs.get(*e as usize) else { continue };
                    if same_uv(eu[cf], uv) {
                        match target {
                            Some(x) if !same_uv(x, eu[ct]) => return None,
                            _ => target = Some(eu[ct]),
                        }
                    }
                }
                target?;
            }
        }
        let sum = Quadric::sum(self.quadric.get(from as usize)?, self.quadric.get(to as usize)?);
        let (pa, pb) = (self.pos.get(from as usize).copied()?, self.pos.get(to as usize).copied()?);
        // The best place on the edge for free ends: the error along it is a parabola in t.
        let t = if self.free(from) && self.free(to) {
            let f = |t: f64| sum.error(pb + (pa - pb) * t);
            let (f0, fh, f1) = (f(0.0), f(0.5), f(1.0));
            let a = 2.0 * (f1 - 2.0 * fh + f0);
            let b = f1 - f0 - a;
            let mut best = if f1 < f0 { 1.0 } else { 0.0 };
            if a > 1e-30 {
                let tt = (-b / (2.0 * a)).clamp(0.0, 1.0);
                if f(tt) < f(best) {
                    best = tt;
                }
            }
            best
        } else {
            0.0
        };
        let q = pb + (pa - pb) * t;
        // No remaining triangle around either end may turn over.
        let around_to = self.vtris.get(to as usize)?;
        for tt in around.iter().chain(around_to) {
            if on_edge.contains(tt) {
                continue;
            }
            let tri = self.tris.get(*tt as usize)?;
            let before = self.normal(tri);
            let moved = tri.map(|v| if v == from { to } else { v });
            let p = |i: u32| if i == to { q } else { self.pos.get(i as usize).copied().unwrap_or_default() };
            let after = (p(moved[1]) - p(moved[0])).cross(p(moved[2]) - p(moved[0]));
            if after.length_squared() <= 1e-30 || before.dot(after) < MIN_TURN_COS * before.length() * after.length() {
                return None;
            }
        }
        let keep = self.keep.get(from as usize).copied().unwrap_or(0.0).max(self.keep.get(to as usize).copied().unwrap_or(0.0));
        let e = sum.error(q) * (1.0 + KEEP_FACTOR * keep.clamp(0.0, 1.0));
        // A collapse costs at least a little where keep weight asks for detail, even on a flat
        // patch whose error is zero.
        let e = e.max(0.0) + keep * 1e-12;
        e.is_finite().then_some((e, t))
    }

    fn push(&self, heap: &mut BinaryHeap<Candidate>, from: u32, to: u32) {
        if let Some((cost, t)) = self.cost(from, to) {
            let stamp = (self.version.get(from as usize).copied().unwrap_or(0), self.version.get(to as usize).copied().unwrap_or(0));
            heap.push(Candidate { cost, from, to, t, stamp });
        }
    }

    /// Move `from` onto `to`, and `to` a share `t` of the way towards where `from` was (free
    /// ends only), its UV and colour with it. Returns how many triangles went.
    fn collapse(&mut self, from: u32, to: u32, t: f64) -> usize {
        let on_edge = self.edge_tris(from, to);
        // The merged vertex's place, UV and colour, read before anything changes.
        let moved = (t > 0.0).then(|| {
            let (pa, pb) = (self.pos.get(from as usize).copied().unwrap_or_default(), self.pos.get(to as usize).copied().unwrap_or_default());
            let e = on_edge.first().copied().unwrap_or(0);
            let (cf, ct) = (self.corner(e, from).unwrap_or(0), self.corner(e, to).unwrap_or(0));
            let uv = self.uvs.get(e as usize).map(|u| u[ct].lerp(u[cf], t as f32));
            let col = self.colors.get(e as usize).map(|k| -> [f32; 4] { std::array::from_fn(|i| k[ct][i] + (k[cf][i] - k[ct][i]) * t as f32) });
            (pb + (pa - pb) * t, uv, col)
        });
        let around = self.vtris.get(from as usize).cloned().unwrap_or_default();
        // The UV each of `from`'s UVs turns into, read off the edge's triangles.
        let mut carry: Vec<(Vec2, Vec2)> = Vec::new();
        if self.has_uvs {
            for e in &on_edge {
                if let (Some(cf), Some(ct), Some(eu)) = (self.corner(*e, from), self.corner(*e, to), self.uvs.get(*e as usize)) {
                    carry.push((eu[cf], eu[ct]));
                }
            }
        }
        for t in &around {
            if on_edge.contains(t) {
                if let Some(a) = self.alive.get_mut(*t as usize) {
                    *a = false;
                }
                let tri = self.tris.get(*t as usize).copied().unwrap_or_default();
                for v in tri {
                    if let Some(l) = self.vtris.get_mut(v as usize) {
                        l.retain(|x| x != t);
                    }
                }
                continue;
            }
            let Some(c) = self.corner(*t, from) else { continue };
            if let Some(tri) = self.tris.get_mut(*t as usize) {
                tri[c] = to;
            }
            if let Some(u) = self.uvs.get_mut(*t as usize)
                && let Some((_, new)) = carry.iter().find(|(old, _)| same_uv(*old, u[c]))
            {
                u[c] = *new;
            }
            if let Some(l) = self.vtris.get_mut(to as usize) {
                l.push(*t);
            }
        }
        if let Some(l) = self.vtris.get_mut(from as usize) {
            l.clear();
        }
        let q = self.quadric.get(from as usize).copied().unwrap_or_default();
        if let Some(x) = self.quadric.get_mut(to as usize) {
            x.add(&q);
        }
        if let Some((p, uv, col)) = moved {
            if let Some(x) = self.pos.get_mut(to as usize) {
                *x = p;
            }
            for tt in self.vtris.get(to as usize).cloned().unwrap_or_default() {
                let Some(c) = self.corner(tt, to) else { continue };
                if let (Some(uv), Some(u)) = (uv, self.uvs.get_mut(tt as usize)) {
                    u[c] = uv;
                }
                if let (Some(col), Some(k)) = (col, self.colors.get_mut(tt as usize)) {
                    k[c] = col;
                }
            }
        }
        on_edge.len()
    }
}

/// [`decimate`] with a keep weight per vertex (0..1): collapses near heavily weighted vertices
/// cost more, so those areas keep more triangles. A list that does not match the vertex count is
/// ignored.
pub fn decimate_keeping(m: &PolyMesh, ratio: f32, keep: &[f32]) -> OpResult {
    if !ratio.is_finite() {
        return Err(OpError::Invalid("the ratio is not a number".into()));
    }
    let ratio = f64::from(ratio.clamp(0.0, 1.0));
    let has_uvs = m.has_uvs();
    let n = m.vertex_count();
    let mut w = Work {
        pos: m.positions().iter().map(|p| p.as_dvec3()).collect(),
        tris: Vec::with_capacity(m.triangle_count()),
        uvs: Vec::new(),
        colors: Vec::new(),
        patch: Vec::with_capacity(m.triangle_count()),
        alive: Vec::new(),
        vtris: vec![Vec::new(); n],
        quadric: vec![Quadric::default(); n],
        version: vec![0; n],
        has_uvs,
        has_colors: m.has_colors(),
        keep: if keep.len() == n { keep.iter().map(|k| if k.is_finite() { f64::from(k.clamp(0.0, 1.0)) } else { 0.0 }).collect() } else { Vec::new() },
    };
    for f in 0..m.face_count() as u32 {
        let hs: Vec<u32> = m.face_half_edges(f).collect();
        for k in 1..hs.len().saturating_sub(1) {
            let (Some(a), Some(b), Some(c)) = (hs.first(), hs.get(k), hs.get(k + 1)) else { continue };
            w.tris.push([m.origin(*a), m.origin(*b), m.origin(*c)]);
            if has_uvs {
                w.uvs.push([m.uv(*a), m.uv(*b), m.uv(*c)]);
            }
            if m.has_colors() {
                w.colors.push([m.color(*a), m.color(*b), m.color(*c)]);
            }
            w.patch.push(m.patch(f));
        }
    }
    w.alive = vec![true; w.tris.len()];
    for (t, tri) in w.tris.iter().enumerate() {
        for v in tri {
            if let Some(l) = w.vtris.get_mut(*v as usize) {
                l.push(t as u32);
            }
        }
    }
    let target = ((w.tris.len() as f64 * ratio).round() as usize).max(4);
    // Face planes, weighted by area.
    for t in 0..w.tris.len() {
        let Some(tri) = w.tris.get(t).copied() else { continue };
        let nrm = w.normal(&tri);
        let area = nrm.length() * 0.5;
        let Some(unit) = nrm.try_normalize() else { continue };
        let p0 = w.pos.get(tri[0] as usize).copied().unwrap_or_default();
        let q = Quadric::plane(unit, -unit.dot(p0), area);
        for v in tri {
            if let Some(x) = w.quadric.get_mut(v as usize) {
                x.add(&q);
            }
        }
        // Border planes: through the edge, at right angles to the triangle.
        for c in 0..3 {
            let (a, b) = (tri[c], tri[(c + 1) % 3]);
            let others: Vec<u32> = w.edge_tris(a, b).into_iter().filter(|x| *x as usize != t).collect();
            let border = match others.first() {
                None => true,
                Some(o) => {
                    let seam = has_uvs && {
                        let uv = |tt: u32, v: u32| w.corner(tt, v).and_then(|k| w.uvs.get(tt as usize).map(|u| u[k])).unwrap_or_default();
                        !(same_uv(uv(t as u32, a), uv(*o, a)) && same_uv(uv(t as u32, b), uv(*o, b)))
                    };
                    seam || w.patch.get(t) != w.patch.get(*o as usize)
                }
            };
            if !border {
                continue;
            }
            let (pa, pb) = (w.pos.get(a as usize).copied().unwrap_or_default(), w.pos.get(b as usize).copied().unwrap_or_default());
            let Some(side) = (pb - pa).cross(unit).try_normalize() else { continue };
            let q = Quadric::plane(side, -side.dot(pa), (pb - pa).length_squared() * BORDER_WEIGHT);
            for v in [a, b] {
                if let Some(x) = w.quadric.get_mut(v as usize) {
                    x.add(&q);
                }
            }
        }
    }
    let mut heap = BinaryHeap::new();
    for v in 0..n as u32 {
        for to in w.neighbours(v) {
            w.push(&mut heap, v, to);
        }
    }
    let mut live = w.tris.len();
    while live > target {
        let Some(c) = heap.pop() else { break };
        let now = (w.version.get(c.from as usize).copied().unwrap_or(0), w.version.get(c.to as usize).copied().unwrap_or(0));
        if now != c.stamp || w.vtris.get(c.from as usize).is_none_or(Vec::is_empty) {
            continue;
        }
        // The neighbourhood may have changed without either end moving: check again.
        if w.cost(c.from, c.to).is_none() {
            continue;
        }
        // The best place may have changed with the neighbourhood: take the fresh one.
        let t = w.cost(c.from, c.to).map_or(c.t, |(_, t)| t);
        live -= w.collapse(c.from, c.to, t);
        // Only the merged vertex has a new quadric: its edges get new costs, both ways. Other
        // candidates keep theirs and are checked again when their turn comes.
        for v in [c.from, c.to] {
            if let Some(x) = w.version.get_mut(v as usize) {
                *x = x.wrapping_add(1);
            }
        }
        for other in w.neighbours(c.to) {
            w.push(&mut heap, c.to, other);
            w.push(&mut heap, other, c.to);
        }
    }
    // Pack what is left.
    let mut remap = vec![u32::MAX; n];
    let mut positions: Vec<Vec3> = Vec::new();
    let mut polys = Vec::with_capacity(live);
    for (t, tri) in w.tris.iter().enumerate() {
        if !w.alive.get(t).copied().unwrap_or(false) {
            continue;
        }
        let mut verts = Vec::with_capacity(3);
        for v in tri {
            let Some(slot) = remap.get_mut(*v as usize) else { continue };
            if *slot == u32::MAX {
                *slot = positions.len() as u32;
                positions.push(w.pos.get(*v as usize).map_or_else(|| m.position(*v), |p| p.as_vec3()));
            }
            verts.push(*slot);
        }
        let mut p = Polygon::new(verts);
        p.uvs = has_uvs.then(|| w.uvs.get(t).map(|u| u.to_vec()).unwrap_or_default());
        p.colors = m.has_colors().then(|| w.colors.get(t).map(|c| c.to_vec()).unwrap_or_default());
        p.patch = w.patch.get(t).copied().unwrap_or(0);
        polys.push(p);
    }
    rebuild(positions, polys)
}
