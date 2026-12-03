//! Bridging border loops and filling holes with a grid.
//!
//! *Bridge loops* joins two runs of border edges with rows of quads: two whole border loops
//! (two holes become a tube) or two open runs of the same length. A run of a single edge stands
//! for its whole border loop, so one click on each hole is enough. The second run is matched to
//! the first by direction and starting point so the quads twist the least.
//!
//! *Grid fill* closes a hole whose border has an even number of edges with a grid of quads: the
//! border is split into four sides (two pairs of equal length) and the inside is a Coons patch
//! (the blend of the four sides), so the grid follows a curved border.

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::edit::polys_of;
use crate::select::boundary_loop;
use crate::uvfill::{self, StripEdge};
use crate::{MAX_RESULT_FACES, OpError, OpResult, PolyMesh, Polygon, clean_selection, rebuild};

/// Most edges in one bridged run (the alignment compares every start against every other).
pub const MAX_RUN: usize = 4_096;
/// Most rows of quads across a bridge.
pub const MAX_SEGMENTS: u32 = 64;

/// One run of border edges as its vertices in order; `closed` when it is a whole loop.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    verts: Vec<u32>,
    closed: bool,
}

impl Run {
    fn edges(&self) -> usize {
        if self.closed { self.verts.len() } else { self.verts.len().saturating_sub(1) }
    }
}

/// Split selected border edges into runs (connected chains). Refused when an edge is not on a
/// border or the edges branch.
fn runs(m: &PolyMesh, edges: &[u32]) -> Result<Vec<Run>, OpError> {
    let sel = clean_selection(edges, m.edge_count());
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for &e in &sel {
        if !m.is_boundary_edge(e) {
            return Err(OpError::Invalid("bridging works on border edges (the edges of a hole)".into()));
        }
        let (a, b) = m.edge_vertices(e);
        next.entry(a).or_default().push(b);
        next.entry(b).or_default().push(a);
    }
    if next.values().any(|n| n.len() > 2) {
        return Err(OpError::Invalid("the selected edges branch; select runs along borders".into()));
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut out = Vec::new();
    // Open runs start at an end (one neighbour); what is left over are loops.
    let mut starts: Vec<u32> = next.iter().filter(|(_, n)| n.len() == 1).map(|(v, _)| *v).collect();
    starts.sort_unstable();
    let mut rest: Vec<u32> = next.keys().copied().collect();
    rest.sort_unstable();
    for (v0, open) in starts.into_iter().map(|v| (v, true)).chain(rest.into_iter().map(|v| (v, false))) {
        if seen.contains(&v0) {
            continue;
        }
        let mut verts = vec![v0];
        seen.insert(v0);
        let mut cur = v0;
        // Each step marks a new vertex, so the walk ends within the selection's size.
        while let Some(n) = next.get(&cur).and_then(|ns| ns.iter().copied().find(|w| !seen.contains(w))) {
            seen.insert(n);
            verts.push(n);
            cur = n;
        }
        let closed = !open && verts.len() > 2;
        // A lone edge stands for its whole border loop.
        if verts.len() == 2
            && let Some(e) = verts.first().zip(verts.get(1)).and_then(|(a, b)| m.find_edge(*a, *b))
            && let Some(lp) = boundary_loop(m, e)
        {
            out.push(Run { verts: lp, closed: true });
            continue;
        }
        out.push(Run { verts, closed });
    }
    Ok(out)
}

/// Order `b` to match `a`: the direction and (for loops) the starting point with the least total
/// distance between matched vertices.
fn align(m: &PolyMesh, a: &Run, b: &Run) -> Vec<u32> {
    let pa: Vec<Vec3> = a.verts.iter().map(|v| m.position(*v)).collect();
    let mut best = (f32::MAX, b.verts.clone());
    let len = b.verts.len().max(1);
    for reverse in [false, true] {
        let mut vb = b.verts.clone();
        if reverse {
            vb.reverse();
        }
        let offsets = if a.closed { len } else { 1 };
        for off in 0..offsets {
            let cost: f32 = pa.iter().enumerate().map(|(i, p)| p.distance(vb.get((i + off) % len).map_or(*p, |v| m.position(*v)))).sum();
            if cost < best.0 {
                let mut r = vb.clone();
                r.rotate_left(off % len);
                best = (cost, r);
            }
        }
    }
    best.1
}

/// The strip edge `x` → `y` of a border edge, with the UVs of the face beside it (zero UVs when
/// the edge is missing or has no face, which a validated run never gives).
fn border_strip(m: &PolyMesh, x: u32, y: u32) -> StripEdge {
    let face_side = m.find_edge(x, y).map(|e| {
        let h = m.edge_half_edge(e);
        if m.face_of(h) == modelcraft_mesh::NONE { m.twin(h) } else { h }
    });
    match face_side {
        Some(h) if m.face_of(h) != modelcraft_mesh::NONE => {
            let e = StripEdge::of_corner(m, h);
            // The face runs y → x along a border it shares with the hole, or x → y.
            if e.a == x { e } else { StripEdge { a: x, b: y, ua: e.ub, ub: e.ua, ..e } }
        }
        _ => StripEdge { a: x, b: y, ua: Vec2::ZERO, ub: Vec2::ZERO, inside: Vec2::ZERO, len: m.position(x).distance(m.position(y)) },
    }
}

/// Join two runs of border edges with `segments` rows of quads (see the module notes).
pub fn bridge_loops(m: &PolyMesh, edges: &[u32], segments: u32) -> OpResult {
    let rs = runs(m, edges)?;
    let [a, b] = rs.as_slice() else {
        return Err(OpError::Invalid(format!("select two border runs to bridge (found {})", rs.len())));
    };
    if a.closed != b.closed {
        return Err(OpError::Invalid("bridge a whole loop with a whole loop, or an open run with an open run".into()));
    }
    if a.edges() != b.edges() {
        return Err(OpError::Invalid(format!("the runs have {} and {} edges; bridging needs the same number", a.edges(), b.edges())));
    }
    let k = a.edges();
    if k == 0 || k > MAX_RUN {
        return Err(OpError::Invalid(format!("a bridged run has 1 to {MAX_RUN} edges")));
    }
    if a.verts.iter().any(|v| b.verts.contains(v)) {
        return Err(OpError::Invalid("the runs share a vertex".into()));
    }
    let s = segments.clamp(1, MAX_SEGMENTS);
    let total = m.face_count() + k * s as usize;
    if total > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(total));
    }
    let vb = align(m, a, b);
    let (mut pos, mut polys) = polys_of(m);
    let n = a.verts.len();
    // Row r (0 = a, s = b) of the vertices along the run.
    let mut rows: Vec<Vec<u32>> = vec![a.verts.clone()];
    for r in 1..s {
        let t = r as f32 / s as f32;
        let row: Vec<u32> = (0..n)
            .map(|i| {
                let pa = a.verts.get(i).map_or(Vec3::ZERO, |v| m.position(*v));
                let pb = vb.get(i).map_or(pa, |v| m.position(*v));
                pos.push(pa.lerp(pb, t));
                (pos.len() - 1) as u32
            })
            .collect();
        rows.push(row);
    }
    rows.push(vb);
    let patch = a.verts.first().zip(a.verts.get(1)).and_then(|(x, y)| m.find_edge(*x, *y)).map_or(0, |e| {
        let h = m.edge_half_edge(e);
        let f = if m.face_of(h) == modelcraft_mesh::NONE { m.face_of(m.twin(h)) } else { m.face_of(h) };
        m.patch(f)
    });
    // UVs: the bridge starts on the UVs of the faces along run `a` and unfolds away from them,
    // as far as it is long times the texel density.
    let uv_mode = m.has_uvs();
    let density = if uv_mode { uvfill::density_or_default(m) } else { 1.0 };
    let strips: Vec<StripEdge> = if uv_mode {
        (0..k)
            .map(|i| {
                let (x, y) = (a.verts.get(i).copied().unwrap_or(0), a.verts.get((i + 1) % n).copied().unwrap_or(0));
                border_strip(m, x, y)
            })
            .collect()
    } else {
        Vec::new()
    };
    let dirs = uvfill::strip_dirs(&strips, density);
    let reach = |i: usize, r: u32| {
        let (Some(pa), Some(pb)) = (rows.first().and_then(|row| row.get(i)), rows.last().and_then(|row| row.get(i))) else { return 0.0 };
        let l = m.position(*pa).distance(m.position(*pb)) * r as f32 / s as f32;
        if l.is_finite() { l } else { 0.0 }
    };
    for r in 0..s {
        let (Some(lo), Some(hi)) = (rows.get(r as usize), rows.get(r as usize + 1)) else { continue };
        for i in 0..k {
            let j = (i + 1) % n;
            let (Some(&a0), Some(&a1), Some(&b1), Some(&b0)) = (lo.get(i), lo.get(j), hi.get(j), hi.get(i)) else { continue };
            // The winding is settled by the build, which turns a polygon to agree with its neighbours.
            let mut p = Polygon::new(vec![a0, a1, b1, b0]);
            if let (Some(e), Some(d)) = (strips.get(i), dirs.get(i)) {
                let at0 = |r: u32| e.ua + d.0 * reach(i, r);
                let at1 = |r: u32| e.ub + d.1 * reach(j, r);
                p.uvs = Some(vec![at0(r), at1(r), at1(r + 1), at0(r + 1)]);
            }
            p.patch = patch;
            polys.push(p);
        }
    }
    rebuild(pos, polys)
}

/// Close the hole bordered by the selected edges (one edge is enough) with a grid of quads. The
/// border needs an even number of edges, at least four; `offset` turns where the grid's first
/// corner sits along the border.
pub fn grid_fill(m: &PolyMesh, edges: &[u32], offset: u32) -> OpResult {
    let rs = runs(m, edges)?;
    let [run] = rs.as_slice() else {
        return Err(OpError::Invalid("select the edges of one hole (one edge is enough)".into()));
    };
    if !run.closed {
        return Err(OpError::Invalid("the selected edges do not go all the way round a hole".into()));
    }
    let n = run.verts.len();
    if n < 4 || n % 2 != 0 {
        return Err(OpError::Invalid(format!("grid fill needs a border with an even number of edges, at least four (this one has {n})")));
    }
    // Two sides of `a` edges and two of `b`.
    let a = (n / 4).max(1);
    let b = n / 2 - a;
    let total = m.face_count() + a * b;
    if total > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(total));
    }
    let mut lp = run.verts.clone();
    lp.rotate_left(offset as usize % n);
    let at = |i: usize| lp.get(i % n).copied().unwrap_or(0);
    let p = |i: usize| m.position(at(i));
    let (p00, p10, p11, p01) = (p(0), p(a), p(a + b), p(2 * a + b));
    let (mut pos, mut polys) = polys_of(m);
    let mut grid = vec![0u32; (a + 1) * (b + 1)];
    for j in 0..=b {
        for i in 0..=a {
            let id = if j == 0 {
                at(i)
            } else if i == a {
                at(a + j)
            } else if j == b {
                at(2 * a + b - i)
            } else if i == 0 {
                at(n - j)
            } else {
                // Coons patch: the blend of the four sides less the blend of the four corners.
                let (u, v) = (i as f32 / a as f32, j as f32 / b as f32);
                let (bottom, top, left, right) = (p(i), p(2 * a + b - i), p((n - j) % n), p(a + j));
                let q = bottom * (1.0 - v) + top * v + left * (1.0 - u) + right * u
                    - (p00 * (1.0 - u) * (1.0 - v) + p10 * u * (1.0 - v) + p01 * (1.0 - u) * v + p11 * u * v);
                pos.push(q);
                (pos.len() - 1) as u32
            };
            if let Some(g) = grid.get_mut(j * (a + 1) + i) {
                *g = id;
            }
        }
    }
    let g = |i: usize, j: usize| grid.get(j * (a + 1) + i).copied().unwrap_or(0);
    // UVs: the grid projected onto the hole's best-fit plane at the mesh's texel density, as a
    // new island beside the existing UVs.
    let grid_uv: Vec<Vec2> = if m.has_uvs() {
        // The plane faces the way the first quad will once built (the grid turns as one).
        let first = uvfill::Directed::of(&polys).final_order(&[g(0, 0), g(1, 0), g(1, 1), g(0, 1)]);
        let outline: Vec<Vec3> = first.iter().map(|v| pos.get(*v as usize).copied().unwrap_or_default()).collect();
        let points: Vec<Vec3> = grid.iter().map(|v| pos.get(*v as usize).copied().unwrap_or_default()).collect();
        let mut uvs = uvfill::planar(&outline, &points, uvfill::density_or_default(m));
        uvfill::Placer::beside(m).place(&mut uvs);
        uvs
    } else {
        Vec::new()
    };
    let uv = |i: usize, j: usize| grid_uv.get(j * (a + 1) + i).copied().unwrap_or_default();
    for j in 0..b {
        for i in 0..a {
            let mut q = Polygon::new(vec![g(i, j), g(i + 1, j), g(i + 1, j + 1), g(i, j + 1)]);
            if m.has_uvs() {
                q.uvs = Some(vec![uv(i, j), uv(i + 1, j), uv(i + 1, j + 1), uv(i, j + 1)]);
            }
            polys.push(q);
        }
    }
    rebuild(pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};

    /// A cylinder without caps: two border loops of `sides` edges.
    fn tube(sides: u32) -> PolyMesh {
        Primitive::Cylinder { radius: 1.0, height: 2.0, sides, rings: 1, caps: false }.build().unwrap()
    }

    fn border_edges(m: &PolyMesh) -> Vec<u32> {
        (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).collect()
    }

    fn rim(m: &PolyMesh, top: bool) -> u32 {
        border_edges(m).into_iter().find(|e| (m.position(m.edge_vertices(*e).0).y > 0.5) == top).unwrap()
    }

    /// Two tubes one above the other, the gap between them from y = 1 to y = 3.
    fn two_tubes() -> PolyMesh {
        let t = tube(8);
        crate::connect::connect(&[(&t, glam::Mat4::IDENTITY), (&t, glam::Mat4::from_translation(Vec3::Y * 4.0))], 0.0).unwrap()
    }

    fn rim_at(m: &PolyMesh, y: f32) -> Vec<u32> {
        border_edges(m).into_iter().filter(|e| (m.position(m.edge_vertices(*e).0).y - y).abs() < 1e-4).collect()
    }

    #[test]
    fn bridging_and_filling_keep_the_tags_of_the_borders_they_join() {
        use crate::testutil::{tag_all, tags_kept};
        let m = tag_all(two_tubes());
        let mut sel = rim_at(&m, 1.0);
        sel.extend(rim_at(&m, 3.0));
        let out = bridge_loops(&m, &sel, 2).unwrap();
        assert_eq!(tags_kept(&m, &out), (m.edge_count(), m.edge_count(), 0), "bridge: old edges keep their tags, new ones are plain");
        let t = tag_all(tube(8));
        let filled = grid_fill(&t, &[rim(&t, true)], 0).unwrap();
        assert_eq!(tags_kept(&t, &filled), (t.edge_count(), t.edge_count(), 0), "grid fill");
    }

    #[test]
    fn bridging_two_facing_rims_joins_the_tubes() {
        let m = two_tubes();
        assert_eq!(border_edges(&m).len(), 32);
        let mut sel = rim_at(&m, 1.0);
        sel.extend(rim_at(&m, 3.0));
        assert_eq!(sel.len(), 16);
        let out = bridge_loops(&m, &sel, 1).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), m.face_count() + 8);
        assert_eq!(border_edges(&out).len(), 16, "only the far rims stay open");
        assert_eq!(out.vertex_count(), m.vertex_count(), "nothing was split off");
        assert_eq!(euler(&out), 0, "one long open tube");
        // One edge on each rim is enough; three rows make three times the quads.
        let quick = bridge_loops(&m, &[rim_at(&m, 1.0)[0], rim_at(&m, 3.0)[0]], 3).unwrap();
        quick.validate().unwrap();
        assert_eq!(quick.face_count(), m.face_count() + 24);
        assert_eq!(border_edges(&quick).len(), 16);
        assert!(quick.has_uvs());
        // The middle rows sit between the rims.
        assert!(quick.positions().iter().any(|p| (p.y - (1.0 + 2.0 / 3.0)).abs() < 1e-4));
        assert!(!closed(&quick), "the far rims are still open");
    }

    #[test]
    fn bridging_refuses_what_it_cannot_join() {
        let m = tube(8);
        let inner = (0..m.edge_count() as u32).find(|e| !m.is_boundary_edge(*e)).unwrap();
        assert!(bridge_loops(&m, &[inner], 1).is_err(), "not a border");
        assert!(bridge_loops(&m, &[rim(&m, true)], 1).is_err(), "one run");
        let other = tube(6);
        let both = crate::connect::connect(&[(&m, glam::Mat4::IDENTITY), (&other, glam::Mat4::from_translation(Vec3::X * 5.0))], 0.0).unwrap();
        let a = border_edges(&both).into_iter().find(|e| both.position(both.edge_vertices(*e).0).x < 2.0).unwrap();
        let b = border_edges(&both).into_iter().find(|e| both.position(both.edge_vertices(*e).0).x > 2.0).unwrap();
        assert!(bridge_loops(&both, &[a, b], 1).is_err(), "8 and 6 edges");
    }

    #[test]
    fn grid_fill_closes_a_hole_with_quads() {
        let m = tube(8);
        let out = grid_fill(&m, &[rim(&m, true)], 0).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), m.face_count() + 4, "a 2 × 2 grid");
        assert_eq!(out.vertex_count(), m.vertex_count() + 1, "one inner point");
        assert!((0..out.face_count() as u32).all(|f| out.face_len(f) == 4));
        let inner = out.positions().last().copied().unwrap();
        assert!((inner.y - 1.0).abs() < 1e-5 && inner.x.abs() < 0.2 && inner.z.abs() < 0.2, "the inner point lies in the rim: {inner}");
        assert_eq!(border_edges(&out).len(), 8, "the other rim is still open");
        assert_eq!(grid_fill(&m, &[rim(&m, true)], 3).unwrap().face_count(), out.face_count());
        // A bigger hole gets a bigger grid: 16 edges is 4 × 4.
        let big = tube(16);
        assert_eq!(grid_fill(&big, &[rim(&big, true)], 0).unwrap().face_count(), big.face_count() + 16);
        let odd = tube(7);
        assert!(grid_fill(&odd, &[rim(&odd, true)], 0).is_err(), "an odd border");
    }

    #[test]
    fn bridges_and_grid_fills_get_uvs_at_the_texel_density() {
        // Two separate tubes, bridged across the gap: the bridge has the tubes' texel density.
        let t = tube(8);
        let want = crate::uvfill::texel_density(&t).unwrap().powi(2);
        let m = bridge_loops(&t, &[rim(&t, true), rim(&t, false)], 2).unwrap();
        assert!(crate::testutil::uvs_usable(&m));
        // The tube's UVs are stretched along its rim; the bridge takes the rim's own UV density
        // across too (square cells), so it lands within that stretch of the mean density.
        for f in t.face_count() as u32..m.face_count() as u32 {
            let r = crate::testutil::uv_ratio(&m, f);
            assert!(r > want * 0.6 && r < want * 1.6, "face {f}: {r} against {want}");
        }
        let g = grid_fill(&t, &[rim(&t, true)], 0).unwrap();
        assert!(crate::testutil::uvs_usable(&g));
        for f in t.face_count() as u32..g.face_count() as u32 {
            let r = crate::testutil::uv_ratio(&g, f);
            assert!((r / want - 1.0).abs() < 0.05, "grid face {f}: {r} against {want}");
        }
        // The fill is a new island: it does not lie over the tube's UVs.
        let (_, hi) = crate::uvfill::uv_bounds(&t).unwrap();
        for f in t.face_count() as u32..g.face_count() as u32 {
            assert!(g.face_half_edges(f).all(|h| g.uv(h).x > hi.x));
        }
    }

    #[test]
    fn bridging_with_degenerate_uvs_stays_finite() {
        let mut t = tube(6);
        let n = t.corner_count();
        t.set_uvs(&vec![Vec2::ZERO; n]).unwrap();
        let m = bridge_loops(&t, &[rim(&t, true), rim(&t, false)], 3).unwrap();
        assert!(m.has_uvs() && m.corner_uvs().iter().all(|u| u.is_finite()));
        let g = grid_fill(&t, &[rim(&t, true)], 1).unwrap();
        assert!(g.corner_uvs().iter().all(|u| u.is_finite()));
    }

    #[test]
    fn bridges_and_grid_fills_read_the_right_way_round() {
        let t = tube(8);
        for (a, b) in [(true, false), (false, true)] {
            let m = bridge_loops(&t, &[rim(&t, a), rim(&t, b)], 2).unwrap();
            let bad = crate::testutil::mirrored(&m, 0..m.face_count() as u32);
            assert!(bad.is_empty(), "bridge: mirrored {bad:?}");
        }
        for top in [true, false] {
            for offset in 0..3 {
                let g = grid_fill(&t, &[rim(&t, top)], offset).unwrap();
                let bad = crate::testutil::mirrored(&g, 0..g.face_count() as u32);
                assert!(bad.is_empty(), "grid fill top {top} offset {offset}: mirrored {bad:?}");
            }
        }
    }
}
