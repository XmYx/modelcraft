//! Slide edges and vertices along the surface, and smooth or relax vertices.
//!
//! *Slide* moves points along existing edges, so the shape of the surface stays: a selected edge
//! moves across the face beside it (its ends run along that face's neighbouring edges), and a
//! selected vertex runs along one of its own edges. UVs of the corners that share a face with the
//! rail follow the slide, so the texture does not stretch.
//!
//! *Smooth* moves each vertex towards the average of its neighbours; *relax* does the same but
//! only within the surface's tangent plane, so the spacing evens out while the shape stays.
//! The work (iterations times neighbours visited) is counted and capped by [`MAX_SMOOTH_WORK`].

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use modelcraft_mesh::NONE;
use serde::{Deserialize, Serialize};

use crate::{OpError, OpResult, PolyMesh, clean_selection};

/// Most neighbour visits one smooth may make (iterations times the selection's edges).
pub const MAX_SMOOTH_WORK: u64 = 400_000_000;
/// Most iterations of one smooth.
pub const MAX_ITERATIONS: u32 = 200;

/// Whether a slide moves edges across their faces or vertices along their own edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlideOf {
    #[default]
    Edges,
    Vertices,
}

/// One rail: a vertex runs from where it is towards `to` (a neighbour), `t` of the way.
struct Rail {
    to: u32,
    t: f32,
}

/// Slide the selection. For edges, `amount` from -1 to 1 runs the edge across the face on its
/// left (positive) or right (negative) side, as a fraction of the way to the far ends of the
/// neighbouring edges. For vertices, each vertex runs `amount` (0 to 1) along its edge number
/// `rail` (counted around the vertex, wrapping); a negative amount runs along the edge opposite
/// that one. Sides with no face are skipped.
pub fn slide(m: &PolyMesh, of: SlideOf, sel: &[u32], amount: f32, rail: u32) -> OpResult {
    let t = if amount.is_finite() { amount.clamp(-1.0, 1.0) } else { 0.0 };
    if t == 0.0 {
        return Ok(m.clone());
    }
    // Each moving vertex collects the rails it should run along; several are averaged.
    let mut rails: HashMap<u32, Vec<Rail>> = HashMap::new();
    match of {
        SlideOf::Edges => {
            for e in clean_selection(sel, m.edge_count()) {
                let h0 = m.edge_half_edge(e);
                let h = if t > 0.0 { h0 } else { m.twin(h0) };
                if m.face_of(h) == NONE {
                    continue;
                }
                // In this face: x → y; x runs to the corner before it, y to the corner after it.
                let (x, y) = (m.origin(h), m.dest(h));
                let (before, after) = (m.origin(m.prev(h)), m.dest(m.next(h)));
                if before != y {
                    rails.entry(x).or_default().push(Rail { to: before, t: t.abs() });
                }
                if after != x {
                    rails.entry(y).or_default().push(Rail { to: after, t: t.abs() });
                }
            }
        }
        SlideOf::Vertices => {
            for v in clean_selection(sel, m.vertex_count()) {
                let around: Vec<u32> = m.vertex_neighbors(v).take(modelcraft_mesh::MAX_POLYGON_CORNERS).collect();
                let n = around.len();
                if n == 0 {
                    continue;
                }
                let k = rail as usize % n;
                let k = if t > 0.0 { k } else { (k + n / 2) % n };
                if let Some(&to) = around.get(k) {
                    rails.entry(v).or_default().push(Rail { to, t: t.abs() });
                }
            }
        }
    }
    if rails.is_empty() {
        return Ok(m.clone());
    }
    let mut pos = m.positions().to_vec();
    for (&v, rs) in &rails {
        let from = m.position(v);
        let target = rs.iter().map(|r| from.lerp(m.position(r.to), r.t)).sum::<Vec3>() / rs.len().max(1) as f32;
        if let Some(p) = pos.get_mut(v as usize) {
            *p = target;
        }
    }
    let mut out = m.clone();
    out.set_positions(&pos)?;
    if m.has_uvs() {
        // A corner at a moved vertex whose face also has the rail's far end takes the UV the same
        // fraction of the way there; other corners keep theirs.
        let mut uvs = m.corner_uvs().to_vec();
        for f in 0..m.face_count() as u32 {
            let hs: Vec<u32> = m.face_half_edges(f).collect();
            for &h in &hs {
                let Some(rs) = rails.get(&m.origin(h)) else { continue };
                let mut sum = Vec2::ZERO;
                let mut count = 0;
                for r in rs {
                    if let Some(&hr) = hs.iter().find(|x| m.origin(**x) == r.to) {
                        sum += m.uv(h).lerp(m.uv(hr), r.t);
                        count += 1;
                    }
                }
                if count > 0
                    && let Some(slot) = uvs.get_mut(h as usize)
                {
                    *slot = sum / count as f32;
                }
            }
        }
        out.set_uvs(&uvs)?;
    }
    Ok(out)
}

/// How [`smooth`] moves vertices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SmoothOptions {
    /// Passes, 1 to [`MAX_ITERATIONS`].
    pub iterations: u32,
    /// How far towards the neighbours' average each pass moves, 0 to 1.
    pub strength: f32,
    /// Move only along the surface (even out the spacing, keep the shape).
    #[serde(default)]
    pub relax: bool,
    /// Leave vertices on an open border where they are.
    #[serde(default = "yes")]
    pub keep_border: bool,
}

fn yes() -> bool {
    true
}

impl Default for SmoothOptions {
    fn default() -> Self {
        SmoothOptions { iterations: 5, strength: 0.5, relax: false, keep_border: true }
    }
}

/// The neighbour visits a smooth of `verts` (every vertex when empty) would make at most.
pub fn smooth_work(m: &PolyMesh, verts: &[u32], iterations: u32) -> u64 {
    let edges: u64 = if verts.is_empty() {
        m.half_edge_count() as u64
    } else {
        clean_selection(verts, m.vertex_count()).iter().map(|v| m.vertex_neighbors(*v).take(modelcraft_mesh::MAX_POLYGON_CORNERS).count() as u64).sum()
    };
    edges.saturating_mul(u64::from(iterations.clamp(1, MAX_ITERATIONS)))
}

/// Smooth (or relax) the selected vertices, every vertex when `verts` is empty. Returns the mesh
/// and the neighbour visits it made. Refused, before any work, when the visits could pass
/// [`MAX_SMOOTH_WORK`].
pub fn smooth(m: &PolyMesh, verts: &[u32], o: &SmoothOptions) -> Result<(PolyMesh, u64), OpError> {
    let iterations = o.iterations.clamp(1, MAX_ITERATIONS);
    let s = if o.strength.is_finite() { o.strength.clamp(0.0, 1.0) } else { 0.5 };
    let planned = smooth_work(m, verts, iterations);
    if planned > MAX_SMOOTH_WORK {
        return Err(OpError::Invalid(format!(
            "smoothing would take {planned} steps, more than the limit of {MAX_SMOOTH_WORK}: use fewer iterations or a smaller selection"
        )));
    }
    let sel: Vec<u32> = if verts.is_empty() { (0..m.vertex_count() as u32).collect() } else { clean_selection(verts, m.vertex_count()) };
    let sel: Vec<u32> = sel.into_iter().filter(|v| !(o.keep_border && m.is_boundary_vertex(*v))).collect();
    if sel.is_empty() || s == 0.0 {
        return Ok((m.clone(), 0));
    }
    let mut pos = m.positions().to_vec();
    let mut work = 0u64;
    let neighbours: Vec<Vec<u32>> = sel.iter().map(|v| m.vertex_neighbors(*v).take(modelcraft_mesh::MAX_POLYGON_CORNERS).collect()).collect();
    let normals = if o.relax { m.vertex_normals() } else { Vec::new() };
    let mut next = Vec::with_capacity(sel.len());
    for _ in 0..iterations {
        next.clear();
        for (v, ns) in sel.iter().zip(&neighbours) {
            let p = pos.get(*v as usize).copied().unwrap_or_default();
            if ns.is_empty() {
                next.push(p);
                continue;
            }
            let avg = ns.iter().map(|n| pos.get(*n as usize).copied().unwrap_or_default()).sum::<Vec3>() / ns.len() as f32;
            work += ns.len() as u64;
            let mut d = (avg - p) * s;
            if let Some(n) = normals.get(*v as usize) {
                d -= *n * d.dot(*n);
            }
            next.push(p + d);
        }
        for (v, p) in sel.iter().zip(&next) {
            if let Some(slot) = pos.get_mut(*v as usize) {
                *slot = *p;
            }
        }
    }
    let mut out = m.clone();
    out.set_positions(&pos)?;
    Ok((out, work))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn cube(segments: u32) -> PolyMesh {
        Primitive::Cube { size: Vec3::ONE, segments }.build().unwrap()
    }

    fn plane() -> PolyMesh {
        Primitive::default_of("plane").unwrap().build().unwrap()
    }

    /// An edge inside one flat side.
    fn flat_edge(m: &PolyMesh) -> u32 {
        (0..m.edge_count() as u32)
            .find(|e| {
                let h = m.edge_half_edge(*e);
                let (f1, f2) = (m.face_of(h), m.face_of(m.twin(h)));
                f1 != NONE && f2 != NONE && m.face_normal(f1).dot(m.face_normal(f2)) > 0.99
            })
            .unwrap()
    }

    #[test]
    fn an_edge_slides_across_its_face_and_back() {
        let m = cube(2);
        let e = flat_edge(&m);
        let (a, b) = m.edge_vertices(e);
        let h = m.edge_half_edge(e);
        assert_eq!(m.origin(h), a);
        let (to_a, to_b) = (m.origin(m.prev(h)), m.dest(m.next(h)));
        let out = slide(&m, SlideOf::Edges, &[e], 0.5, 0).unwrap();
        out.validate().unwrap();
        assert!((out.position(a) - m.position(a).lerp(m.position(to_a), 0.5)).length() < 1e-5);
        assert!((out.position(b) - m.position(b).lerp(m.position(to_b), 0.5)).length() < 1e-5);
        let back = slide(&m, SlideOf::Edges, &[e], -0.5, 0).unwrap();
        assert!(back.position(a).distance(out.position(a)) > 1e-3, "the other way crosses the other face");
        assert_eq!(out.face_count(), m.face_count());
        assert_eq!(slide(&m, SlideOf::Edges, &[e], 0.0, 0).unwrap(), m);
        assert_eq!(slide(&m, SlideOf::Edges, &[e], f32::NAN, 0).unwrap(), m);
    }

    #[test]
    fn a_vertex_runs_along_the_chosen_edge_and_its_uvs_follow() {
        let m = plane();
        assert!(m.has_uvs());
        let v = (0..m.vertex_count() as u32).find(|v| !m.is_boundary_vertex(*v)).unwrap();
        let around: Vec<u32> = m.vertex_neighbors(v).collect();
        let out = slide(&m, SlideOf::Vertices, &[v], 1.0, 1).unwrap();
        assert!(out.position(v).distance(m.position(around[1])) < 1e-5, "all the way to neighbour 1");
        let f = m.vertex_faces(v).find(|f| m.face_vertices(*f).any(|x| x == around[1])).unwrap();
        let uv_at = |mesh: &PolyMesh, x: u32| mesh.face_half_edges(f).find(|h| mesh.origin(*h) == x).map(|h| mesh.uv(h)).unwrap();
        assert!(uv_at(&out, v).distance(uv_at(&m, around[1])) < 1e-5, "the UV followed");
        let wrapped = slide(&m, SlideOf::Vertices, &[v], 1.0, 1 + around.len() as u32).unwrap();
        assert_eq!(wrapped, out, "a rail number past the count wraps");
    }

    #[test]
    fn a_slid_ring_on_a_cube_stays_on_its_sides() {
        let m = cube(3);
        let ring = crate::edit::edge_ring(&m, flat_edge(&m));
        assert!(ring.len() > 2);
        let out = slide(&m, SlideOf::Edges, &ring, 0.3, 0).unwrap();
        out.validate().unwrap();
        assert_ne!(out, m);
        for p in out.positions() {
            assert!(p.abs().max_element() > 0.5 - 1e-4, "{p} left the cube's surface");
        }
    }

    #[test]
    fn smoothing_a_cube_shrinks_it_and_relaxing_keeps_its_size() {
        let m = cube(4);
        let (smoothed, work) = smooth(&m, &[], &SmoothOptions { iterations: 3, strength: 0.5, relax: false, keep_border: true }).unwrap();
        smoothed.validate().unwrap();
        let (lo, hi) = smoothed.bounds();
        assert!((hi - lo).max_element() < 1.0 - 1e-3, "it shrinks");
        assert_eq!(work, smooth_work(&m, &[], 3), "the work counted is the work planned");
        assert_eq!(work, 3 * m.half_edge_count() as u64);
        // An even grid is already relaxed: push one vertex along its side first.
        let normals = m.vertex_normals();
        let v = (0..m.vertex_count()).find(|v| normals[*v].x.abs() > 0.999).unwrap();
        let mut pos = m.positions().to_vec();
        pos[v].y += 0.05;
        let mut uneven = m.clone();
        uneven.set_positions(&pos).unwrap();
        let (relaxed, _) = smooth(&uneven, &[], &SmoothOptions { iterations: 3, relax: true, ..SmoothOptions::default() }).unwrap();
        let (rlo, rhi) = relaxed.bounds();
        assert!(relaxed.position(v as u32).distance(pos[v]) > 1e-3, "relaxing evens the pushed vertex out");
        assert!((relaxed.position(v as u32).x - pos[v].x).abs() < 1e-5, "along its side, not off it");
        assert!((rhi - rlo).max_element() > (hi - lo).max_element(), "but shrinks less than smoothing");
    }

    #[test]
    fn borders_stay_and_only_the_selection_moves() {
        let m = plane();
        let (out, _) = smooth(&m, &[], &SmoothOptions::default()).unwrap();
        for v in 0..m.vertex_count() as u32 {
            if m.is_boundary_vertex(v) {
                assert_eq!(out.position(v), m.position(v));
            }
        }
        let one = (0..m.vertex_count() as u32).find(|v| !m.is_boundary_vertex(*v)).unwrap();
        let (out, work) = smooth(&m, &[one], &SmoothOptions { iterations: 2, ..SmoothOptions::default() }).unwrap();
        assert_eq!(work, 2 * m.vertex_neighbors(one).count() as u64);
        assert!((0..m.vertex_count() as u32).filter(|v| out.position(*v) != m.position(*v)).all(|v| v == one));
    }

    #[test]
    fn work_over_the_limit_is_refused_before_it_starts() {
        let m = cube(2);
        assert_eq!(smooth_work(&m, &[], 10_000), smooth_work(&m, &[], MAX_ITERATIONS), "iterations are clamped");
        // A cube stops at 256 segments, too few for the limit; a plane goes to 1024.
        let big = Primitive::Plane { width: 1.0, depth: 1.0, segments: 1024 }.build().unwrap();
        assert!(smooth_work(&big, &[], MAX_ITERATIONS) > MAX_SMOOTH_WORK);
        let err = smooth(&big, &[], &SmoothOptions { iterations: MAX_ITERATIONS, ..SmoothOptions::default() });
        assert!(matches!(err, Err(OpError::Invalid(_))));
    }
}
