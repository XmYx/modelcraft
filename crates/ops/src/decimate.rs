//! Decimation: fewer triangles on the same shape, keeping UVs and patches.
//!
//! The method is the quadric error metric of Garland and Heckbert ("Surface Simplification Using
//! Quadric Error Metrics", 1997): every vertex carries the sum of the squared distances to the
//! planes of the triangles around it, and the cheapest edge is collapsed first. Borders are held
//! in place the way the paper describes, with an extra plane through each border edge at right
//! angles to its triangle; here a border is an open edge, a UV seam or the line between two
//! patches.
//!
//! Where both ends of an edge are free (inside one patch, away from seams and open edges, one UV
//! and one colour at each), the merged vertex goes to the best place on the edge: the point
//! where the summed quadric is smallest along it (a parabola through its values at the ends and
//! the middle), and its UV and colour are taken at the same place. Elsewhere an edge collapses
//! onto one of its ends, so a vertex on a seam, on a patch line or on an open edge only moves
//! along that line, and a vertex where three or more of them meet stays. An optional weight per
//! vertex ("keep") makes collapses near heavily weighted vertices dearer, so painted areas keep
//! more of their triangles. The result is triangles.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::{DVec3, Vec2, Vec3};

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

/// Keep weights as text, two hex digits (0..255) a vertex, the way a history step stores them.
pub fn encode_keep(keep: &[f32]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(keep.len() * 2);
    for k in keep {
        let v = if k.is_finite() { (k.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 } else { 0 };
        let _ = write!(s, "{v:02x}");
    }
    s
}

/// [`encode_keep`] back; None for text that is not two hex digits a vertex or is longer than
/// `MAX_ELEMENTS` vertices.
pub fn decode_keep(text: &str) -> Option<Vec<f32>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(2) || b.len() / 2 > modelcraft_mesh::MAX_ELEMENTS {
        return None;
    }
    let hex = |c: u8| -> Option<u8> { (c as char).to_digit(16).map(|d| d as u8) };
    b.as_chunks::<2>().0.iter().map(|q| Some(f32::from(hex(q[0])? << 4 | hex(q[1])?) / 255.0)).collect()
}

/// How much dearer a collapse at a vertex with full keep weight is.
pub const KEEP_FACTOR: f64 = 30.0;

/// A candidate: move vertex `from` onto `to`. Where `to` goes is worked out again when the
/// candidate's turn comes.
struct Candidate {
    cost: f64,
    from: u32,
    to: u32,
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
    /// The vertices joined to each vertex by an edge (sorted), whether it is free
    /// ([`Work::is_free`]) and whether it lies on an open edge: all depend only on the triangles
    /// around the vertex, so they are worked out again only for the vertices a collapse touches
    /// ([`Work::refresh`]).
    nbr: Vec<Vec<u32>>,
    free: Vec<bool>,
    open: Vec<bool>,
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

    /// How many live triangles lie on the edge between `a` and `b` ([`Work::edge_tris`]'s length).
    fn edge_count(&self, a: u32, b: u32) -> usize {
        let ts = self.vtris.get(a as usize).map(Vec::as_slice).unwrap_or_default();
        ts.iter().filter(|t| self.tris.get(**t as usize).is_some_and(|tri| tri.contains(&b))).count()
    }

    /// The vertices joined to `v` by an edge, sorted, into `out`.
    fn neighbours_into(&self, v: u32, out: &mut Vec<u32>) {
        out.clear();
        out.extend(self.vtris.get(v as usize).into_iter().flatten().filter_map(|t| self.tris.get(*t as usize)).flatten().copied().filter(|w| *w != v));
        out.sort_unstable();
        out.dedup();
    }

    /// The vertices joined to `v` by an edge, sorted, as last worked out.
    fn neighbours(&self, v: u32) -> &[u32] {
        self.nbr.get(v as usize).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether `v` was free when it last changed (see [`Work::is_free`]).
    fn free(&self, v: u32) -> bool {
        self.free.get(v as usize).copied().unwrap_or(false)
    }

    /// Work out the neighbours of each vertex in `vs`, then whether each is free.
    fn refresh(&mut self, vs: &[u32]) {
        for v in vs {
            let mut out = self.nbr.get_mut(*v as usize).map(std::mem::take).unwrap_or_default();
            self.neighbours_into(*v, &mut out);
            if let Some(x) = self.nbr.get_mut(*v as usize) {
                *x = out;
            }
        }
        for v in vs {
            let f = self.is_free(*v);
            if let Some(x) = self.free.get_mut(*v as usize) {
                *x = f;
            }
            let o = self.neighbours(*v).iter().any(|w| self.edge_count(*v, *w) == 1);
            if let Some(x) = self.open.get_mut(*v as usize) {
                *x = o;
            }
        }
    }

    /// A vertex inside one patch with one UV and one colour, away from open edges: it may move
    /// along an edge, carrying its UV and colour with it. Needs its neighbours worked out.
    fn is_free(&self, v: u32) -> bool {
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
        }) && self.neighbours(v).iter().all(|w| self.edge_count(v, *w) == 2)
    }

    /// May `from` move onto `to`, and what would it cost? `None`: not allowed. With it, how far
    /// `to` moves towards `from` (0: stays).
    fn cost(&self, from: u32, to: u32) -> Option<(f64, f64)> {
        let around = self.vtris.get(from as usize)?;
        // The triangles on the edge, in the order `from` lists them; more than two: not allowed.
        let mut edge = [0u32; 2];
        let mut count = 0;
        for t in around {
            if self.tris.get(*t as usize).is_some_and(|tri| tri.contains(&to)) {
                *edge.get_mut(count)? = *t;
                count += 1;
            }
        }
        let on_edge = edge.get(..count)?;
        if on_edge.is_empty() {
            return None;
        }
        // The link condition: the two ends share exactly the vertices opposite the edge, or the
        // collapse would pinch the surface.
        let (nf, nt) = (self.neighbours(from), self.neighbours(to));
        let shared = nf.iter().filter(|v| nt.binary_search(v).is_ok()).count();
        if shared != on_edge.len() {
            return None;
        }
        // An open edge keeps its outline: a vertex on one only moves along it.
        if on_edge.len() == 2 && self.open.get(from as usize).copied().unwrap_or(false) {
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
                for e in on_edge {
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
        if let Some((cost, _)) = self.cost(from, to) {
            let stamp = (self.version.get(from as usize).copied().unwrap_or(0), self.version.get(to as usize).copied().unwrap_or(0));
            heap.push(Candidate { cost, from, to, stamp });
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

/// Reduce `m` to about `ratio` of its triangles (0..1). The result is triangles with the UVs
/// and patches of the input; a ratio of 1 or more only triangulates. Collapses that would fold
/// the surface, break a UV seam, move a patch line or change an open edge are left out, so a
/// mesh can stop above the count asked for.
pub fn decimate(m: &PolyMesh, ratio: f32) -> OpResult {
    decimate_keeping(m, ratio, &[])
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
        nbr: vec![Vec::new(); n],
        free: vec![false; n],
        open: vec![false; n],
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
            // The first other triangle on the edge, in the order `a` lists them.
            let other =
                w.vtris.get(a as usize).into_iter().flatten().find(|x| **x as usize != t && w.tris.get(**x as usize).is_some_and(|tri| tri.contains(&b)));
            let border = match other {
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
    let all: Vec<u32> = (0..n as u32).collect();
    w.refresh(&all);
    let mut heap = BinaryHeap::new();
    for v in 0..n as u32 {
        for to in w.neighbours(v) {
            w.push(&mut heap, v, *to);
        }
    }
    // Candidates go stale when either end changes and are skipped when their turn comes; most
    // of them do, so the heap is cleared of them whenever it has grown to twice its size after
    // the last clearing. Which candidates are taken, and in what order, stays the same.
    let mut clean_at = heap.len().saturating_mul(2).max(256);
    let mut touched = Vec::new();
    let mut live = w.tris.len();
    while live > target {
        if heap.len() >= clean_at {
            heap.retain(|c| (w.version.get(c.from as usize).copied().unwrap_or(0), w.version.get(c.to as usize).copied().unwrap_or(0)) == c.stamp);
            clean_at = heap.len().saturating_mul(2).max(256);
        }
        let Some(c) = heap.pop() else { break };
        let now = (w.version.get(c.from as usize).copied().unwrap_or(0), w.version.get(c.to as usize).copied().unwrap_or(0));
        if now != c.stamp || w.vtris.get(c.from as usize).is_none_or(Vec::is_empty) {
            continue;
        }
        // The neighbourhood may have changed without either end moving: check again, and take
        // the fresh best place, which may have changed with it.
        let Some((_, t)) = w.cost(c.from, c.to) else { continue };
        // The collapse changes only the triangles around `from` (and the corners of `to`):
        // their vertices are the ones whose neighbours and freedom can change.
        touched.clear();
        touched.extend_from_slice(w.neighbours(c.from));
        touched.push(c.from);
        live -= w.collapse(c.from, c.to, t);
        // Only the merged vertex has a new quadric: its edges get new costs, both ways. Other
        // candidates keep theirs and are checked again when their turn comes.
        for v in [c.from, c.to] {
            if let Some(x) = w.version.get_mut(v as usize) {
                *x = x.wrapping_add(1);
            }
        }
        w.refresh(&touched);
        for other in w.neighbours(c.to) {
            w.push(&mut heap, c.to, *other);
            w.push(&mut heap, *other, c.to);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};
    use proptest::prelude::*;

    fn ball(seg: u32) -> PolyMesh {
        Primitive::RoundCube { radius: 1.0, segments: seg }.build().unwrap()
    }

    fn patches(m: &PolyMesh) -> Vec<u32> {
        let mut p: Vec<u32> = (0..m.face_count() as u32).map(|f| m.patch(f)).collect();
        p.sort_unstable();
        p.dedup();
        p
    }

    #[test]
    fn a_ball_keeps_its_shape_with_a_tenth_of_the_triangles() {
        let m = ball(24);
        let out = decimate(&m, 0.1).unwrap();
        out.validate().unwrap();
        assert!(closed(&out));
        assert_eq!(euler(&out), 2);
        let want = m.triangle_count() / 10;
        assert!(out.face_count() <= want + want / 5, "{} of {}", out.face_count(), m.triangle_count());
        // Vertices are the input's or best-fit places on collapsed edges: all near the sphere.
        assert!(out.positions().iter().all(|p| (p.length() - 1.0).abs() < 0.03));
        assert!((0..out.face_count() as u32).all(|f| out.face_center(f).length() > 0.93));
        assert_eq!(patches(&out), patches(&m), "no patch lost");
        assert_eq!(out.has_uvs(), m.has_uvs());
        // The volume of the inscribed shape is a little smaller, never larger.
        let vol = |m: &PolyMesh| m.triangulate().0.iter().map(|t| m.position(t[0]).dot(m.position(t[1]).cross(m.position(t[2]))) / 6.0).sum::<f32>();
        let (a, b) = (vol(&m), vol(&out));
        assert!(b <= a + 1e-4 && b > a * 0.93, "{b} of {a}");
    }

    #[test]
    fn a_flat_sheet_keeps_its_outline_and_its_uvs() {
        // A plane's UVs are its positions scaled: any corner whose UV no longer matches its
        // position would show a broken UV.
        let m = Primitive::Plane { width: 2.0, depth: 2.0, segments: 16 }.build().unwrap();
        assert!(m.has_uvs());
        let uv_of = |m: &PolyMesh, f: u32| -> Vec<(Vec3, Vec2)> { m.face_half_edges(f).map(|h| (m.position(m.origin(h)), m.uv(h))).collect() };
        let known: Vec<(Vec3, Vec2)> = (0..m.face_count() as u32).flat_map(|f| uv_of(&m, f)).collect();
        let out = decimate(&m, 0.05).unwrap();
        out.validate().unwrap();
        assert!(out.face_count() <= 2 * 16 * 16 / 10, "{}", out.face_count());
        let (lo, hi) = out.bounds();
        assert!((hi - lo - Vec3::new(2.0, 0.0, 2.0)).length() < 1e-5, "the outline stayed");
        let border = |m: &PolyMesh| {
            (0..m.edge_count() as u32)
                .filter(|e| m.is_boundary_edge(*e))
                .map(|e| m.edge_vertices(e))
                .map(|(a, b)| m.position(a).distance(m.position(b)))
                .sum::<f32>()
        };
        assert!((border(&out) - 8.0).abs() < 1e-4);
        for f in 0..out.face_count() as u32 {
            for (p, uv) in uv_of(&out, f) {
                assert!(known.iter().any(|(q, u)| p.distance(*q) < 1e-6 && uv.distance(*u) < 1e-6), "a corner got a UV the input did not have there");
            }
        }
        let area: f32 =
            out.triangulate().0.iter().map(|t| (out.position(t[1]) - out.position(t[0])).cross(out.position(t[2]) - out.position(t[0])).length() * 0.5).sum();
        assert!((area - 4.0).abs() < 1e-4, "nothing folded: {area}");
    }

    #[test]
    fn patch_lines_and_seams_stay_where_they_are() {
        // A cube with many segments: six patches, hard edges between them.
        let m = Primitive::Cube { size: Vec3::splat(2.0), segments: 8 }.build().unwrap();
        let out = decimate(&m, 0.02).unwrap();
        out.validate().unwrap();
        assert!(closed(&out));
        assert_eq!(patches(&out), patches(&m));
        // Flat sides with straight borders reduce to almost nothing, and the cube is still a cube.
        assert!(out.face_count() <= 40, "{}", out.face_count());
        let (lo, hi) = out.bounds();
        assert_eq!((lo, hi), (Vec3::splat(-1.0), Vec3::splat(1.0)));
        for f in 0..out.face_count() as u32 {
            let n = out.face_normal(f);
            assert!(n.abs().max_element() > 0.999, "a face left its side: {n}");
        }
    }

    #[test]
    fn ratios_at_the_ends_and_bad_numbers() {
        let m = ball(6);
        let all = decimate(&m, 1.0).unwrap();
        assert_eq!(all.face_count(), m.triangle_count(), "only triangulated");
        assert_eq!(decimate(&m, 7.0).unwrap().face_count(), m.triangle_count());
        let least = decimate(&m, 0.0).unwrap();
        least.validate().unwrap();
        assert!(least.face_count() >= 4 && closed(&least));
        assert!(decimate(&m, f32::NAN).is_err());
        let empty = PolyMesh::build(vec![], vec![]).unwrap().0;
        assert_eq!(decimate(&empty, 0.5).unwrap().face_count(), 0);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]
        #[test]
        fn any_ratio_gives_a_valid_closed_mesh(ratio in 0.0f32..1.0, seg in 2u32..9, kind in 0usize..3) {
            let m = match kind {
                0 => ball(seg),
                1 => Primitive::Torus { radius: 1.0, tube: 0.3, segments: seg * 3, sides: seg + 2 }.build().unwrap(),
                _ => Primitive::Cube { size: Vec3::ONE, segments: seg }.build().unwrap(),
            };
            let out = decimate(&m, ratio).unwrap();
            prop_assert!(out.validate().is_ok());
            prop_assert!(closed(&out));
            prop_assert_eq!(euler(&out), euler(&m));
            prop_assert!(out.face_count() <= m.triangle_count());
            prop_assert_eq!(patches(&out), patches(&m));
        }
    }

    #[test]
    fn free_vertices_move_to_the_best_place_on_the_edge() {
        // A plain sphere (one patch; its UVs have a seam, so take them off): collapsed vertices
        // land off the input vertices but stay on the surface.
        let mut m = Primitive::Sphere { radius: 1.0, segments: 32, rings: 16 }.build().unwrap();
        m.clear_uvs();
        let out = decimate(&m, 0.2).unwrap();
        out.validate().unwrap();
        let input: Vec<Vec3> = m.positions().to_vec();
        let moved = out.positions().iter().filter(|p| !input.iter().any(|q| q.distance(**p) < 1e-6)).count();
        assert!(moved > 0, "some vertices took a best-fit place");
        let worst = out.positions().iter().map(|p| (p.length() - 1.0).abs()).fold(0.0f32, f32::max);
        assert!(worst < 0.03, "every vertex stays near the sphere: {worst}");
    }

    #[test]
    fn keep_weights_leave_more_triangles_where_they_are_painted() {
        let mut m = Primitive::Sphere { radius: 1.0, segments: 32, rings: 16 }.build().unwrap();
        m.clear_uvs();
        // Keep the top half.
        let keep: Vec<f32> = m.positions().iter().map(|p| if p.y > 0.0 { 1.0 } else { 0.0 }).collect();
        let out = decimate_keeping(&m, 0.3, &keep).unwrap();
        out.validate().unwrap();
        let (tris, _) = out.triangulate();
        let up = tris.iter().filter(|t| (out.position(t[0]) + out.position(t[1]) + out.position(t[2])).y > 0.0).count();
        let down = tris.len() - up;
        assert!(up > down * 2, "the painted half keeps more: {up} above, {down} below");
        // A list of the wrong length is ignored.
        assert_eq!(decimate_keeping(&m, 0.3, &[1.0; 3]).unwrap(), decimate(&m, 0.3).unwrap());
    }

    #[test]
    fn keep_weights_round_trip_as_text() {
        let k = [0.0f32, 0.5, 1.0, f32::NAN, 2.0];
        let back = decode_keep(&encode_keep(&k)).unwrap();
        assert_eq!(back.len(), 5);
        assert!((back[1] - 0.502).abs() < 0.01 && back[2] == 1.0 && back[3] == 0.0 && back[4] == 1.0);
        assert!(decode_keep("abc").is_none() && decode_keep("zz").is_none());
        assert_eq!(decode_keep(""), Some(Vec::new()));
    }

    /// A small integer hash in 0..1, so test meshes are the same on every machine.
    fn noise(i: u32, salt: u32) -> f32 {
        let mut x = i.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
        x ^= x >> 15;
        x = x.wrapping_mul(0x2c1b_3c6d);
        x ^= x >> 12;
        (x & 0xffff) as f32 / 65535.0
    }

    /// Move every vertex along its direction from the centre by up to `amount`.
    fn bumpy(mut m: PolyMesh, amount: f32, salt: u32) -> PolyMesh {
        let p: Vec<Vec3> = m.positions().iter().enumerate().map(|(i, p)| *p * (1.0 + amount * (noise(i as u32, salt) - 0.5))).collect();
        m.set_positions(&p).unwrap();
        m
    }

    /// A segmented cube pushed out to a ball with bumps: six patches with UV seams between them,
    /// like a sculpted cube.
    fn sculpted_cube(segments: u32) -> PolyMesh {
        let mut m = Primitive::Cube { size: Vec3::splat(2.0), segments }.build().unwrap();
        let p: Vec<Vec3> = m
            .positions()
            .iter()
            .enumerate()
            .map(|(i, p)| p.normalize_or_zero() * (1.0 + 0.02 * noise(i as u32, 7) + 0.05 * (p.x * 3.0).sin() * (p.y * 2.0).cos()))
            .collect();
        m.set_positions(&p).unwrap();
        m
    }

    /// The same mesh, bit for bit: topology, positions, UVs, colours and patches.
    fn assert_same(new: &PolyMesh, old: &PolyMesh, what: &str) {
        let bits = |v: &[Vec3]| v.iter().flat_map(|p| p.to_array().map(f32::to_bits)).collect::<Vec<u32>>();
        assert_eq!(bits(new.positions()), bits(old.positions()), "{what}: positions");
        let uv = |m: &PolyMesh| m.corner_uvs().iter().flat_map(|u| u.to_array().map(f32::to_bits)).collect::<Vec<u32>>();
        assert_eq!(uv(new), uv(old), "{what}: UVs");
        let col = |m: &PolyMesh| m.corner_colors().iter().flat_map(|c| c.map(f32::to_bits)).collect::<Vec<u32>>();
        assert_eq!(col(new), col(old), "{what}: colours");
        assert!(new == old, "{what}: topology or patches");
    }

    fn check(m: &PolyMesh, ratios: &[f32], keep: &[f32], what: &str) {
        for r in ratios {
            let new = decimate_keeping(m, *r, keep).unwrap();
            let old = crate::decimate_reference::decimate_keeping(m, *r, keep).unwrap();
            assert_same(&new, &old, &format!("{what} at {r}"));
        }
    }

    #[test]
    fn the_result_is_the_same_as_before_bit_for_bit() {
        // A UV sphere: one patch, a UV seam and poles.
        let sphere = Primitive::Sphere { radius: 1.0, segments: 40, rings: 20 }.build().unwrap();
        check(&sphere, &[0.0, 0.05, 0.3, 0.8], &[], "sphere");
        let mut plain = bumpy(sphere.clone(), 0.05, 3);
        plain.clear_uvs();
        check(&plain, &[0.04, 0.2], &[], "bumpy sphere without UVs");
        // A noisy grid with UVs and vertex colours: open edges, smooth colours over most of it and
        // a colour seam (a different colour per face) over one corner.
        let mut grid = Primitive::Plane { width: 2.0, depth: 2.0, segments: 30 }.build().unwrap();
        let p: Vec<Vec3> = grid.positions().iter().enumerate().map(|(i, p)| *p + Vec3::Y * 0.1 * noise(i as u32, 11)).collect();
        grid.set_positions(&p).unwrap();
        let mut colors = Vec::new();
        for f in 0..grid.face_count() as u32 {
            for h in grid.face_half_edges(f) {
                let v = grid.origin(h);
                let at = grid.position(v);
                colors.push(if at.x > 0.5 && at.z > 0.5 { [noise(f, 5), 0.2, 0.3, 1.0] } else { [noise(v, 1), noise(v, 2), 0.5, 1.0] });
            }
        }
        grid.set_colors(&colors).unwrap();
        check(&grid, &[0.03, 0.1, 0.5], &[], "noisy grid with colours");
        // Patches and seams, with and without keep weights (a painted area).
        let cube = sculpted_cube(14);
        check(&cube, &[0.04, 0.06, 0.25], &[], "sculpted cube");
        let keep: Vec<f32> = cube.positions().iter().enumerate().map(|(i, p)| if p.y > 0.3 { 1.0 } else { 0.3 * noise(i as u32, 9) }).collect();
        check(&cube, &[0.04, 0.1], &keep, "sculpted cube with keep weights");
        // A torus whose UVs wrap both ways.
        let torus = bumpy(Primitive::Torus { radius: 1.0, tube: 0.3, segments: 36, sides: 14 }.build().unwrap(), 0.04, 13);
        check(&torus, &[0.05, 0.4], &[], "torus");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
        fn any_mesh_and_ratio_gives_what_it_gave_before(ratio in 0.0f32..1.0, seg in 2u32..10, kind in 0usize..4, salt in 0u32..1000) {
            let m = match kind {
                0 => bumpy(ball(seg), 0.1, salt),
                1 => bumpy(Primitive::Torus { radius: 1.0, tube: 0.3, segments: seg * 3, sides: seg + 2 }.build().unwrap(), 0.1, salt),
                2 => bumpy(Primitive::Cube { size: Vec3::ONE, segments: seg }.build().unwrap(), 0.2, salt),
                _ => bumpy(Primitive::Plane { width: 1.0, depth: 1.0, segments: seg * 2 }.build().unwrap(), 0.3, salt),
            };
            let keep: Vec<f32> = (0..m.vertex_count() as u32).map(|i| noise(i, salt + 1)).collect();
            let keep = if salt % 2 == 0 { keep } else { Vec::new() };
            check(&m, &[ratio], &keep, "random mesh");
        }
    }

    /// Times the reference and this version on a sculpted cube and checks they agree. Set
    /// `MODELCRAFT_DECIMATE_BENCH=1` for the 96,776-vertex size the measurements use (release:
    /// `cargo test --release -p modelcraft-ops decimate_timings -- --nocapture`).
    #[test]
    fn decimate_timings() {
        let segments = if std::env::var_os("MODELCRAFT_DECIMATE_BENCH").is_some() { 127 } else { 20 };
        let m = sculpted_cube(segments);
        for ratio in [0.04f32, 0.06] {
            let start = std::time::Instant::now();
            let old = crate::decimate_reference::decimate_keeping(&m, ratio, &[]).unwrap();
            let t_old = start.elapsed();
            let start = std::time::Instant::now();
            let new = decimate(&m, ratio).unwrap();
            let t_new = start.elapsed();
            eprintln!(
                "{} vertices, {} triangles, ratio {ratio}: before {t_old:?}, now {t_new:?} ({} vertices left)",
                m.vertex_count(),
                m.triangle_count(),
                new.vertex_count()
            );
            assert_same(&new, &old, "timing mesh");
        }
    }
}
