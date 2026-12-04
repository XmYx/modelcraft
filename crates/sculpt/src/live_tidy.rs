//! Live detail's clean-up after the splits: edges under the brush shorter than a share of the
//! detail size are collapsed, and edges are flipped where that brings the valences of their four
//! vertices closer to the regular ones (6 inside, 4 on a border). Both are textbook operations on
//! a manifold triangle mesh: the edge collapse under the link condition, and the valence-driven
//! edge flip of isotropic remeshing.
//!
//! Every triangle change goes through `set_triangle`, which records a pre-existing triangle's
//! first value for the stroke's undo record exactly as a split does, and the vertex a collapse
//! moves is recorded like a brush move. A collapse never pinches the surface into a non-manifold
//! edge (link condition), never turns a remaining triangle by more than 60 degrees, never moves
//! a vertex on a border, a patch border or a UV seam, never leaves a triangle below
//! [`MIN_QUALITY`] when it was better, and never makes an edge the next dab would split again.
//! A flip keeps to flat-enough pairs inside one patch and off UV seams. All work is done in a
//! sorted order and capped per dab, so replaying a stroke gives the same mesh.

use glam::{Vec2, Vec3};

use crate::live::is_dead;
use crate::{Adj, SculptMesh, StrokeState};

/// Edges shorter than this share of the detail size are collapsed. The splits stop at the
/// detail size, so the gap between the two keeps them from undoing each other.
pub const COLLAPSE_RATIO: f32 = 0.4;
/// Most collapses per dab (and per symmetry pass).
pub const MAX_COLLAPSES: usize = 256;
/// Most flips per dab (and per symmetry pass).
pub const MAX_FLIPS: usize = 512;
/// Triangle quality (1 equilateral, 0 degenerate) no collapse or flip goes below, unless the
/// triangles were already worse.
pub const MIN_QUALITY: f32 = 0.15;
/// Most candidate edges looked at per dab.
const MAX_CANDIDATES: usize = 1 << 16;
/// A vertex in more triangles than this is left alone.
const MAX_FAN: usize = 32;
/// Most neighbours the vertex a collapse leaves may have.
const MAX_VALENCE: usize = 12;
/// A collapse may turn each remaining triangle's normal by at most 60 degrees (cosine).
const MAX_TURN_COS: f32 = 0.5;
/// A flip needs its two triangles within 30 degrees of each other, and the new ones within
/// 30 degrees of their average (cosine), so it does not change the shape.
const FLIP_FLAT_COS: f32 = 0.866;
/// A vertex masked this much or more is never moved, nor its edges flipped.
const MASK_HOLD: f32 = 0.5;
/// Corner UVs closer than this (squared) count as the same: no seam.
const UV_SAME: f32 = 1e-12;

/// 1 for an equilateral triangle, towards 0 as it degenerates (4√3 · area over the sum of the
/// squared edge lengths).
fn quality(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let s = a.distance_squared(b) + b.distance_squared(c) + c.distance_squared(a);
    let q = 2.0 * 3f32.sqrt() * (b - a).cross(c - a).length() / s;
    if q.is_finite() { q.clamp(0.0, 1.0) } else { 0.0 }
}

impl SculptMesh {
    fn pos(&self, v: u32) -> Option<Vec3> {
        self.positions.get(v as usize).copied().filter(|p| p.is_finite())
    }

    fn mask_of(&self, v: u32) -> f32 {
        self.mask.get(v as usize).copied().filter(|m| m.is_finite()).unwrap_or(0.0)
    }

    /// The UV at vertex `v`'s corner of triangle `t` (None when the mesh has no UVs).
    fn corner_uv(&self, t: u32, v: u32) -> Option<Vec2> {
        if !self.has_uvs() {
            return None;
        }
        let c = self.tris.get(t as usize)?.iter().position(|x| *x == v)?;
        self.tri_uv.get(t as usize)?.get(c).copied()
    }

    /// True when an edge at `v` has only one triangle (or more than two).
    fn on_border(&self, v: u32) -> bool {
        let ts = self.vertex_tris(v);
        self.neighbors(v).iter().any(|w| ts.iter().filter(|t| self.tris.get(**t as usize).is_some_and(|x| x.contains(w))).count() != 2)
    }

    /// True for a vertex on a border, between patches or on a UV seam: collapses leave it where
    /// it is, so outlines, patch borders and seams keep their shape.
    fn on_feature(&self, v: u32) -> bool {
        let ts = self.vertex_tris(v);
        let Some(first) = ts.first().copied() else { return true };
        let patch = self.tri_patch.get(first as usize).copied();
        let uv = self.corner_uv(first, v);
        for t in ts {
            if self.tri_patch.get(*t as usize).copied() != patch {
                return true;
            }
            if let (Some(u), Some(w)) = (uv, self.corner_uv(*t, v))
                && u.distance_squared(w) > UV_SAME
            {
                return true;
            }
        }
        self.on_border(v)
    }

    /// Give triangle slot `t` new corners (and corner UVs), keeping the adjacency, the undo
    /// record and the dirty ranges up to date. A dead `new` leaves the slot out of the adjacency.
    fn set_triangle(&mut self, st: &mut StrokeState, t: u32, new: [u32; 3], uv: Option<[Vec2; 3]>) {
        let Some(old) = self.tris.get(t as usize).copied() else { return };
        let old_uv = self.tri_uv.get(t as usize).copied().unwrap_or_default();
        if let Some(start) = &mut st.topo
            && (t as usize) < start.tris
        {
            start.changed.entry(t).or_insert((old, old_uv));
        }
        if let Adj::Lists { vtri, .. } = &mut self.adj {
            for v in old {
                if let Some(l) = vtri.get_mut(v as usize) {
                    l.retain(|x| *x != t);
                }
            }
            if !is_dead(&new) {
                for v in new {
                    if let Some(l) = vtri.get_mut(v as usize)
                        && !l.contains(&t)
                    {
                        l.push(t);
                    }
                }
            }
        }
        if let Some(slot) = self.tris.get_mut(t as usize) {
            *slot = new;
        }
        if let (Some(u), Some(slot)) = (uv, self.tri_uv.get_mut(t as usize)) {
            *slot = u.map(|x| if x.is_finite() { x } else { Vec2::ZERO });
        }
        match (is_dead(&old), is_dead(&new)) {
            (false, true) => self.dead_tris += 1,
            (true, false) => self.dead_tris = self.dead_tris.saturating_sub(1),
            _ => {}
        }
        self.mark_tri_dirty(t);
    }

    /// Recount the neighbours of `verts` from their triangles.
    fn renew_neighbours(&mut self, verts: &[u32]) {
        if let Adj::Lists { nbr, vtri } = &mut self.adj {
            for v in verts {
                if let (Some(l), Some(ts)) = (nbr.get_mut(*v as usize), vtri.get(*v as usize)) {
                    crate::live::neighbours_of(*v, ts, &self.tris, l);
                }
            }
        }
    }

    /// Grow the picking boxes over triangle `t` to its corners, where they are and where they
    /// were when the stroke first moved them (the drift brushes add is measured from there).
    fn grow_box(&mut self, st: &StrokeState, t: u32) {
        let Some(tri) = self.tris.get(t as usize).copied() else { return };
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for v in tri {
            for p in [self.pos(v), st.original.get(&v).map(|o| o.0)].into_iter().flatten() {
                if p.is_finite() {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
        }
        if lo.cmple(hi).all() {
            self.bvh.grow(t, lo, hi);
        }
    }

    /// Collapse the short edges under the brush, then flip edges towards even valences.
    /// `edge` is the detail size the splits use. Returns how many collapses and flips were made.
    pub(crate) fn tidy_sphere(&mut self, st: &mut StrokeState, center: Vec3, radius: f32, edge: f32) -> usize {
        if !(center.is_finite() && radius.is_finite() && radius > 0.0 && edge.is_finite() && edge > 0.0) {
            return 0;
        }
        // The same floor the splits use, so both agree on the detail size.
        let edge = edge.max(radius / crate::live::FINEST_PER_RADIUS).max(1e-6);
        let low = (edge * COLLAPSE_RATIO).min(radius);
        self.begin_topology(st);
        let collapsed = self.collapse_sphere(st, center, radius, low, edge);
        collapsed + self.flip_sphere(st, center, radius, edge)
    }

    /// Every edge of a triangle near the brush whose midpoint lies within `radius` of
    /// `center`, once, as `(low index, high index)`, sorted.
    fn edges_in_sphere(&self, center: Vec3, radius: f32) -> Vec<(u32, u32)> {
        let r2 = radius * radius;
        let mut cand: Vec<u32> = Vec::new();
        self.bvh.visit_sphere(center, radius + self.drift, |t| cand.push(t));
        cand.sort_unstable();
        cand.dedup();
        let mut out: Vec<(u32, u32)> = Vec::new();
        for t in cand {
            if out.len() >= MAX_CANDIDATES * 3 {
                break;
            }
            let Some(tri) = self.tris.get(t as usize).copied() else { continue };
            if is_dead(&tri) {
                continue;
            }
            for c in 0..3 {
                let (a, b) = (tri[c], tri[(c + 1) % 3]);
                let (Some(pa), Some(pb)) = (self.pos(a), self.pos(b)) else { continue };
                if ((pa + pb) * 0.5).distance_squared(center) <= r2 {
                    out.push((a.min(b), a.max(b)));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out.truncate(MAX_CANDIDATES);
        out
    }

    /// Collapse edges shorter than `low` under the brush, shortest first.
    pub(crate) fn collapse_sphere(&mut self, st: &mut StrokeState, center: Vec3, radius: f32, low: f32, high: f32) -> usize {
        if !(low.is_finite() && low > 0.0 && high.is_finite() && high > 0.0) {
            return 0;
        }
        let low2 = low * low;
        let mut short: Vec<(f32, u32, u32)> = self
            .edges_in_sphere(center, radius)
            .into_iter()
            .filter_map(|(a, b)| {
                let d = self.pos(a)?.distance_squared(self.pos(b)?);
                (d < low2).then_some((d, a, b))
            })
            .collect();
        // Shortest first; ties by vertex index, so a replay takes the same order.
        short.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut done = 0;
        for (_, a, b) in short {
            if done >= MAX_COLLAPSES {
                break;
            }
            // An earlier collapse may have moved or removed this edge.
            let (Some(pa), Some(pb)) = (self.pos(a), self.pos(b)) else { continue };
            if pa.distance_squared(pb) >= low2 || self.neighbors(a).binary_search(&b).is_err() {
                continue;
            }
            if self.collapse_edge(st, a, b, high * high) {
                done += 1;
            }
        }
        done
    }

    /// Merge `b` into `a` at the middle of the edge between them, when every check passes.
    fn collapse_edge(&mut self, st: &mut StrokeState, a: u32, b: u32, high2: f32) -> bool {
        if a == b || self.mask_of(a).max(self.mask_of(b)) >= MASK_HOLD {
            return false;
        }
        let (Some(pa), Some(pb)) = (self.pos(a), self.pos(b)) else { return false };
        let ta = self.vertex_tris(a).to_vec();
        let tb = self.vertex_tris(b).to_vec();
        if ta.len() > MAX_FAN || tb.len() > MAX_FAN {
            return false;
        }
        let shared: Vec<u32> = tb.iter().copied().filter(|t| self.tris.get(*t as usize).is_some_and(|x| x.contains(&a))).collect();
        // Inside edges only: a border keeps its outline.
        if shared.len() != 2 {
            return false;
        }
        let opp: Vec<u32> = shared.iter().filter_map(|t| self.tris.get(*t as usize)?.iter().copied().find(|v| *v != a && *v != b)).collect();
        let (o1, o2) = match opp.as_slice() {
            [x, y] if x != y => (*x, *y),
            _ => return false,
        };
        // Link condition: the only vertices next to both ends are the two opposite corners;
        // anything else would pinch the surface into an edge with three or more triangles.
        let (na, nb) = (self.neighbors(a), self.neighbors(b));
        if na.iter().filter(|v| nb.binary_search(v).is_ok()).count() != 2 {
            return false;
        }
        let valence = (na.len() + nb.len()).saturating_sub(4);
        if !(3..=MAX_VALENCE).contains(&valence) || self.neighbors(o1).len() <= 3 || self.neighbors(o2).len() <= 3 {
            return false;
        }
        if self.on_feature(a) || self.on_feature(b) {
            return false;
        }
        let mid = (pa + pb) * 0.5;
        if !mid.is_finite() {
            return false;
        }
        let mut around: Vec<u32> = ta.iter().chain(&tb).copied().filter(|t| !shared.contains(t)).collect();
        around.sort_unstable();
        around.dedup();
        {
            let at = |v: u32| if v == a || v == b { Some(mid) } else { self.pos(v) };
            for t in &around {
                let Some(tri) = self.tris.get(*t as usize).copied() else { return false };
                let (Some(p0), Some(p1), Some(p2)) = (self.pos(tri[0]), self.pos(tri[1]), self.pos(tri[2])) else { return false };
                let (Some(q0), Some(q1), Some(q2)) = (at(tri[0]), at(tri[1]), at(tri[2])) else { return false };
                let (n0, n1) = ((p1 - p0).cross(p2 - p0), (q1 - q0).cross(q2 - q0));
                if n0.normalize_or_zero().dot(n1.normalize_or_zero()) < MAX_TURN_COS {
                    return false;
                }
                let (g0, g1) = (quality(p0, p1, p2), quality(q0, q1, q2));
                if g1 < MIN_QUALITY && g1 < g0 {
                    return false;
                }
                // No edge the next dab would split again.
                if [q0, q1, q2].iter().any(|q| q.distance_squared(mid) > high2) {
                    return false;
                }
            }
        }
        // Every check passed: move `a` to the middle and hand it `b`'s triangles.
        let uv_mid = match shared.first().map(|t| (self.corner_uv(*t, a), self.corner_uv(*t, b))) {
            Some((Some(u), Some(w))) => Some((u + w) * 0.5),
            _ => None,
        };
        let mut touched: Vec<u32> = self.neighbors(a).iter().chain(self.neighbors(b)).copied().collect();
        touched.extend([a, b]);
        touched.sort_unstable();
        touched.dedup();
        crate::brush::record(st, self, a);
        let mm = (self.mask_of(a) + self.mask_of(b)) * 0.5;
        if let Some(p) = self.positions.get_mut(a as usize) {
            *p = mid;
        }
        if let Some(m) = self.mask.get_mut(a as usize) {
            *m = mm.clamp(0.0, 1.0);
        }
        let orig = st.original.get(&a).map_or(mid, |o| o.0);
        self.drift = self.drift.max(orig.distance(mid));
        for t in &shared {
            self.set_triangle(st, *t, [a; 3], None);
        }
        for t in &around {
            let Some(tri) = self.tris.get(*t as usize).copied() else { continue };
            let new = tri.map(|v| if v == b { a } else { v });
            let uv = uv_mid.and_then(|m| {
                let mut u = self.tri_uv.get(*t as usize).copied()?;
                for (k, v) in new.iter().enumerate() {
                    if *v == a
                        && let Some(x) = u.get_mut(k)
                    {
                        *x = m;
                    }
                }
                Some(u)
            });
            if new != tri || uv.is_some() {
                self.set_triangle(st, *t, new, uv);
            }
        }
        self.renew_neighbours(&touched);
        self.update_normals(&touched);
        for t in &around {
            self.grow_box(st, *t);
        }
        true
    }

    /// Flip the edges under the brush whose flip evens out the valences, in index order.
    pub(crate) fn flip_sphere(&mut self, st: &mut StrokeState, center: Vec3, radius: f32, edge: f32) -> usize {
        if !(edge.is_finite() && edge > 0.0) {
            return 0;
        }
        let mut done = 0;
        for (a, b) in self.edges_in_sphere(center, radius) {
            if done >= MAX_FLIPS {
                break;
            }
            if self.flip_edge(st, a, b, edge * edge) {
                done += 1;
            }
        }
        done
    }

    /// Replace the edge a–b by the one between the opposite corners, when every check passes.
    fn flip_edge(&mut self, st: &mut StrokeState, a: u32, b: u32, high2: f32) -> bool {
        if a == b || self.mask_of(a).max(self.mask_of(b)) >= MASK_HOLD {
            return false;
        }
        let ta = self.vertex_tris(a);
        if ta.len() > MAX_FAN {
            return false;
        }
        // The triangle running a → b (opposite corner c) and the one running b → a (corner d).
        let (mut first, mut second, mut count) = (None, None, 0usize);
        for t in ta {
            let Some(tri) = self.tris.get(*t as usize) else { continue };
            let Some(i) = tri.iter().position(|v| *v == a) else { continue };
            if tri[(i + 1) % 3] == b {
                first = Some((*t, tri[(i + 2) % 3]));
                count += 1;
            } else if tri[(i + 2) % 3] == b {
                second = Some((*t, tri[(i + 1) % 3]));
                count += 1;
            }
        }
        let (2, Some((t1, c)), Some((t2, d))) = (count, first, second) else { return false };
        if c == d || self.neighbors(c).binary_search(&d).is_ok() {
            return false;
        }
        // One patch, and no UV seam along the edge.
        if self.tri_patch.get(t1 as usize) != self.tri_patch.get(t2 as usize) {
            return false;
        }
        for v in [a, b] {
            if let (Some(x), Some(y)) = (self.corner_uv(t1, v), self.corner_uv(t2, v))
                && x.distance_squared(y) > UV_SAME
            {
                return false;
            }
        }
        // Valences: 6 inside, 4 on a border. Flip only when the four get closer to them.
        let val = |v: u32| self.neighbors(v).len() as i64;
        let target = |v: u32| if self.on_border(v) { 4i64 } else { 6 };
        let dev = |x: i64, t: i64| (x - t) * (x - t);
        let (va, vb, vc, vd) = (val(a), val(b), val(c), val(d));
        if va <= 3 || vb <= 3 {
            return false;
        }
        let (ga, gb, gc, gd) = (target(a), target(b), target(c), target(d));
        let before = dev(va, ga) + dev(vb, gb) + dev(vc, gc) + dev(vd, gd);
        let after = dev(va - 1, ga) + dev(vb - 1, gb) + dev(vc + 1, gc) + dev(vd + 1, gd);
        if after >= before {
            return false;
        }
        let (Some(pa), Some(pb), Some(pc), Some(pd)) = (self.pos(a), self.pos(b), self.pos(c), self.pos(d)) else { return false };
        let (n1, n2) = ((pb - pa).cross(pc - pa).normalize_or_zero(), (pa - pb).cross(pd - pb).normalize_or_zero());
        if n1.dot(n2) < FLIP_FLAT_COS {
            return false;
        }
        let avg = (n1 + n2).normalize_or_zero();
        let (m1, m2) = ((pd - pa).cross(pc - pa).normalize_or_zero(), (pb - pd).cross(pc - pd).normalize_or_zero());
        if m1.dot(avg) < FLIP_FLAT_COS || m2.dot(avg) < FLIP_FLAT_COS {
            return false;
        }
        let old_q = quality(pa, pb, pc).min(quality(pb, pa, pd));
        let new_q = quality(pa, pd, pc).min(quality(pd, pb, pc));
        if new_q < MIN_QUALITY && new_q < old_q {
            return false;
        }
        if pc.distance_squared(pd) > high2.max(pa.distance_squared(pb)) {
            return false;
        }
        let uvs = match (self.corner_uv(t1, a), self.corner_uv(t1, b), self.corner_uv(t1, c), self.corner_uv(t2, d)) {
            (Some(ua), Some(ub), Some(uc), Some(ud)) => Some(([ua, ud, uc], [ud, ub, uc])),
            _ => None,
        };
        self.set_triangle(st, t1, [a, d, c], uvs.map(|u| u.0));
        self.set_triangle(st, t2, [d, b, c], uvs.map(|u| u.1));
        let quad = [a, b, c, d];
        self.renew_neighbours(&quad);
        self.update_normals(&quad);
        self.grow_box(st, t1);
        self.grow_box(st, t2);
        true
    }
}

#[cfg(test)]
#[path = "live_tidy_tests.rs"]
mod tests;
