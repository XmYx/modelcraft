//! Polygon edits: extrude, inset, bevel, loop cut, merge, weld, delete, move, flip and
//! triangulate. Selections are element indices into the input mesh; invalid ones are ignored.

use std::collections::{HashMap, HashSet};

use glam::{Quat, Vec2, Vec3};
use modelcraft_mesh::NONE;

use crate::{OpError, OpResult, PolyMesh, Polygon, clean_selection, rebuild};

pub(crate) fn polys_of(m: &PolyMesh) -> (Vec<Vec3>, Vec<Polygon>) {
    (m.positions().to_vec(), m.to_polygons())
}

pub(crate) fn push(pos: &mut Vec<Vec3>, p: Vec3) -> u32 {
    pos.push(p);
    (pos.len() - 1) as u32
}

/// Extrude a region of faces along the averaged normals by `distance`, adding side walls along
/// the region's border. Faces that share edges move together. See [`crate::extrude`] for the
/// options (offset, rows, variation, caps, one by one).
pub fn extrude_faces(m: &PolyMesh, faces: &[u32], distance: f32) -> OpResult {
    crate::extrude::extrude_faces_with(m, faces, &crate::extrude::ExtrudeOptions { distance, ..Default::default() })
}

/// Inset each selected face on its own: the face shrinks towards its centre by `amount`
/// (0..1, fraction of the way to the centre) and a ring of quads fills the gap.
pub fn inset_faces(m: &PolyMesh, faces: &[u32], amount: f32) -> OpResult {
    let sel = clean_selection(faces, m.face_count());
    let t = if amount.is_finite() { amount.clamp(0.0, 0.99) } else { 0.0 };
    if sel.is_empty() || t == 0.0 {
        return Ok(m.clone());
    }
    let (mut pos, mut polys) = polys_of(m);
    let uv_mode = m.has_uvs();
    for &f in &sel {
        let c = m.face_center(f);
        let hs: Vec<u32> = m.face_half_edges(f).collect();
        let outer: Vec<u32> = hs.iter().map(|h| m.origin(*h)).collect();
        let inner: Vec<u32> = outer.iter().map(|v| push(&mut pos, m.position(*v).lerp(c, t))).collect();
        let uv_out: Vec<Vec2> = hs.iter().map(|h| m.uv(*h)).collect();
        let uv_c = uv_out.iter().copied().sum::<Vec2>() / uv_out.len().max(1) as f32;
        let uv_in: Vec<Vec2> = uv_out.iter().map(|u| u.lerp(uv_c, t)).collect();
        let n = outer.len();
        let patch = m.patch(f);
        if let Some(poly) = polys.get_mut(f as usize) {
            poly.verts = inner.clone();
            poly.uvs = uv_mode.then(|| uv_in.clone());
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let (Some(&a), Some(&b), Some(&bi), Some(&ai)) = (outer.get(i), outer.get(j), inner.get(j), inner.get(i)) else { continue };
            let mut p = Polygon::new(vec![a, b, bi, ai]);
            if uv_mode {
                let g = |v: &Vec<Vec2>, k: usize| v.get(k).copied().unwrap_or_default();
                p.uvs = Some(vec![g(&uv_out, i), g(&uv_out, j), g(&uv_in, j), g(&uv_in, i)]);
            }
            p.patch = patch;
            polys.push(p);
        }
    }
    rebuild(pos, polys)
}

/// Chamfer the selected edges with a flat strip of the given width. Boundary edges are skipped.
/// Corners where beveled edges meet are closed with new polygons. See [`crate::bevel`] for
/// segments and profiles.
pub fn bevel_edges(m: &PolyMesh, edges: &[u32], width: f32) -> OpResult {
    crate::bevel::bevel_edges_with(m, edges, &crate::bevel::BevelOptions { width, ..Default::default() })
}

/// The ring of edges across quads that starts at `edge`: each step crosses a quad to its
/// opposite edge. Stops at a non-quad, a boundary or when the ring closes.
pub fn edge_ring(m: &PolyMesh, edge: u32) -> Vec<u32> {
    if edge as usize >= m.edge_count() {
        return Vec::new();
    }
    let start = m.edge_half_edge(edge);
    let mut ring = vec![edge];
    let mut seen: HashSet<u32> = HashSet::from([edge]);
    for first in [start, m.twin(start)] {
        let mut h = first;
        for _ in 0..m.edge_count() {
            let f = m.face_of(h);
            if f == NONE || m.face_len(f) != 4 {
                break;
            }
            let opp = m.next(m.next(h));
            let e = m.edge_of(opp);
            if !seen.insert(e) {
                break;
            }
            if first == start {
                ring.push(e);
            } else {
                ring.insert(0, e);
            }
            h = m.twin(opp);
        }
    }
    ring
}

/// Insert `cuts` evenly spaced edge loops across the ring of quads through `edge`. See
/// [`crate::loopcut`] for sliding and profiles.
pub fn loop_cut(m: &PolyMesh, edge: u32, cuts: u32) -> OpResult {
    crate::loopcut::loop_cut_with(m, edge, &crate::loopcut::LoopCutOptions { cuts, ..Default::default() })
}

/// Merge the selected vertices into one at their centre.
pub fn merge_vertices(m: &PolyMesh, verts: &[u32]) -> OpResult {
    let sel = clean_selection(verts, m.vertex_count());
    let Some(&keep) = sel.first() else { return Ok(m.clone()) };
    if sel.len() < 2 {
        return Ok(m.clone());
    }
    let centre = sel.iter().map(|v| m.position(*v)).sum::<Vec3>() / sel.len() as f32;
    let set: HashSet<u32> = sel.iter().copied().collect();
    let (mut pos, mut polys) = polys_of(m);
    if let Some(p) = pos.get_mut(keep as usize) {
        *p = centre;
    }
    for p in &mut polys {
        for v in &mut p.verts {
            if set.contains(v) {
                *v = keep;
            }
        }
    }
    compact(pos, polys)
}

/// Weld vertices closer than `distance` (for imported triangle soups).
pub fn weld(m: &PolyMesh, distance: f32) -> OpResult {
    let d = if distance.is_finite() { distance.max(1e-7) } else { 1e-5 };
    let cell = |p: Vec3| ((p.x / d).floor() as i64, (p.y / d).floor() as i64, (p.z / d).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    let mut remap: Vec<u32> = (0..m.vertex_count() as u32).collect();
    for v in 0..m.vertex_count() as u32 {
        let p = m.position(v);
        let (cx, cy, cz) = cell(p);
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &w in grid.get(&(cx + dx, cy + dy, cz + dz)).into_iter().flatten() {
                        if m.position(w).distance(p) <= d {
                            found = Some(w);
                            break 'search;
                        }
                    }
                }
            }
        }
        match found {
            Some(w) => {
                if let Some(r) = remap.get_mut(v as usize) {
                    *r = w;
                }
            }
            None => grid.entry((cx, cy, cz)).or_default().push(v),
        }
    }
    let (pos, mut polys) = polys_of(m);
    for p in &mut polys {
        for v in &mut p.verts {
            *v = remap.get(*v as usize).copied().unwrap_or(*v);
        }
    }
    compact(pos, polys)
}

/// Drop unused vertices and renumber.
pub(crate) fn compact(pos: Vec<Vec3>, mut polys: Vec<Polygon>) -> OpResult {
    let mut used = vec![NONE; pos.len()];
    let mut out = Vec::new();
    for p in &mut polys {
        for v in &mut p.verts {
            let Some(slot) = used.get_mut(*v as usize) else { continue };
            if *slot == NONE {
                *slot = out.len() as u32;
                out.push(pos.get(*v as usize).copied().unwrap_or_default());
            }
            *v = *slot;
        }
    }
    rebuild(out, polys)
}

pub fn delete_faces(m: &PolyMesh, faces: &[u32]) -> OpResult {
    let sel: HashSet<u32> = clean_selection(faces, m.face_count()).into_iter().collect();
    let (pos, polys) = polys_of(m);
    let keep = polys.into_iter().enumerate().filter(|(i, _)| !sel.contains(&(*i as u32))).map(|(_, p)| p).collect();
    compact(pos, keep)
}

pub fn delete_vertices(m: &PolyMesh, verts: &[u32]) -> OpResult {
    let sel: HashSet<u32> = clean_selection(verts, m.vertex_count()).into_iter().collect();
    let (pos, polys) = polys_of(m);
    compact(pos, polys.into_iter().filter(|p| !p.verts.iter().any(|v| sel.contains(v))).collect())
}

/// Delete edges by deleting the faces on both sides.
pub fn delete_edges(m: &PolyMesh, edges: &[u32]) -> OpResult {
    let faces: Vec<u32> = clean_selection(edges, m.edge_count())
        .into_iter()
        .flat_map(|e| {
            let h = m.edge_half_edge(e);
            [m.face_of(h), m.face_of(m.twin(h))]
        })
        .filter(|f| *f != NONE)
        .collect();
    delete_faces(m, &faces)
}

/// Transform the selected vertices about their centre: scale, then rotate, then translate.
pub fn transform_vertices(m: &PolyMesh, verts: &[u32], translate: Vec3, rotate: Quat, scale: Vec3) -> OpResult {
    let sel = clean_selection(verts, m.vertex_count());
    if sel.is_empty() {
        return Ok(m.clone());
    }
    let pivot = sel.iter().map(|v| m.position(*v)).sum::<Vec3>() / sel.len() as f32;
    let set: HashSet<u32> = sel.into_iter().collect();
    let rot = if rotate.is_finite() && rotate.length() > 1e-6 { rotate.normalize() } else { Quat::IDENTITY };
    let mut out = m.clone();
    out.map_positions(|i, p| if set.contains(&i) { pivot + rot * ((p - pivot) * scale) + translate } else { p });
    Ok(out)
}

/// Turn the selected faces around (all faces when the selection is empty).
pub fn flip_faces(m: &PolyMesh, faces: &[u32]) -> OpResult {
    let sel: HashSet<u32> = clean_selection(faces, m.face_count()).into_iter().collect();
    let (pos, mut polys) = polys_of(m);
    for (i, p) in polys.iter_mut().enumerate() {
        if sel.is_empty() || sel.contains(&(i as u32)) {
            p.reverse();
        }
    }
    rebuild(pos, polys)
}

pub fn triangulate(m: &PolyMesh) -> OpResult {
    let (pos, polys) = polys_of(m);
    let mut out = Vec::new();
    for p in polys {
        let n = p.verts.len();
        for i in 1..n.saturating_sub(1) {
            let pick = |k: usize| p.verts.get(k).copied().unwrap_or(0);
            let mut t = Polygon::new(vec![pick(0), pick(i), pick(i + 1)]);
            t.uvs = p.uvs.as_ref().map(|u| [0, i, i + 1].iter().map(|k| u.get(*k).copied().unwrap_or_default()).collect());
            t.patch = p.patch;
            t.material = p.material;
            // The fan's sides that were the polygon's own edges keep their tags; diagonals are plain.
            t.edges = p.edges.as_ref().map(|e| {
                let tag = |k: usize| e.get(k).copied().unwrap_or_default();
                let plain = modelcraft_mesh::EdgeTag::default();
                vec![if i == 1 { tag(0) } else { plain }, tag(i), if i + 2 == n { tag(n - 1) } else { plain }]
            });
            out.push(t);
        }
    }
    rebuild(pos, out)
}

/// Assign the selected faces to a patch.
pub fn set_patch(m: &PolyMesh, faces: &[u32], patch: u32) -> OpResult {
    let sel: HashSet<u32> = clean_selection(faces, m.face_count()).into_iter().collect();
    let (pos, mut polys) = polys_of(m);
    for (i, p) in polys.iter_mut().enumerate() {
        if sel.contains(&(i as u32)) {
            p.patch = patch;
        }
    }
    rebuild(pos, polys)
}

/// Connect two faces with a tube: both are removed and their borders joined by quads. The faces
/// need the same number of corners; the pairing that keeps the tube least twisted is chosen.
pub fn bridge_faces(m: &PolyMesh, a: u32, b: u32) -> OpResult {
    let n = m.face_count() as u32;
    if a >= n || b >= n || a == b {
        return Err(OpError::Invalid("pick two different faces".into()));
    }
    let va: Vec<u32> = m.face_vertices(a).collect();
    let mut vb: Vec<u32> = m.face_vertices(b).collect();
    if va.len() != vb.len() {
        return Err(OpError::Invalid(format!("the faces have {} and {} corners", va.len(), vb.len())));
    }
    if va.iter().any(|v| vb.contains(v)) {
        return Err(OpError::Invalid("the faces share a vertex".into()));
    }
    // Facing faces run in opposite directions: walk b backwards and find the best start.
    vb.reverse();
    let k = va.len();
    let cost = |off: usize| -> f32 { (0..k).map(|i| m.position(va[i]).distance(m.position(vb[(i + off) % k]))).sum() };
    let off = (0..k).min_by(|x, y| cost(*x).total_cmp(&cost(*y))).unwrap_or(0);
    let (pos, polys) = polys_of(m);
    let mut out: Vec<Polygon> = polys.into_iter().enumerate().filter(|(i, _)| *i as u32 != a && *i as u32 != b).map(|(_, p)| p).collect();
    let uv_mode = m.has_uvs();
    // UVs: the tube starts on face `a`'s UVs (the face goes, so its UV area is free) and runs into
    // it, as far as the tube is long times the texel density.
    let density = crate::uvfill::density_or_default(m);
    let strips: Vec<crate::uvfill::StripEdge> = if uv_mode {
        m.face_half_edges(a)
            .map(|h| {
                let e = crate::uvfill::StripEdge::of_corner(m, h);
                // Grow towards the inside of face a: mirror its centre across the edge.
                crate::uvfill::StripEdge { inside: e.ua + e.ub - e.inside, ..e }
            })
            .collect()
    } else {
        Vec::new()
    };
    let dirs = crate::uvfill::strip_dirs(&strips, density);
    let reach = |x: u32, y: u32| {
        let l = m.position(x).distance(m.position(y));
        if l.is_finite() { l } else { 0.0 }
    };
    for i in 0..k {
        let j = (i + 1) % k;
        let (a0, a1) = (va[i], va[j]);
        let (b0, b1) = (vb[(i + off) % k], vb[(j + off) % k]);
        let mut p = Polygon::new(vec![a0, a1, b1, b0]);
        if let (Some(e), Some(d)) = (strips.get(i), dirs.get(i)) {
            p.uvs = Some(vec![e.ua, e.ub, e.ub + d.1 * reach(a1, b1), e.ua + d.0 * reach(a0, b0)]);
        }
        p.patch = m.patch(a);
        out.push(p);
    }
    rebuild(pos, out)
}

/// Close the hole whose border contains `edge` with one polygon.
pub fn fill_hole(m: &PolyMesh, edge: u32) -> OpResult {
    let Some(mut lp) = crate::select::boundary_loop(m, edge) else {
        return Err(OpError::Invalid("pick an edge on the border of a hole".into()));
    };
    if lp.len() < 3 || lp.len() > modelcraft_mesh::MAX_POLYGON_CORNERS {
        return Err(OpError::Invalid(format!("a hole with {} corners cannot be filled", lp.len())));
    }
    // The boundary half-edges run against the faces; the new face runs with them.
    lp.reverse();
    lp.rotate_right(1);
    let (pos, mut polys) = polys_of(m);
    let mut p = Polygon::new(lp.clone());
    if m.has_uvs() {
        // A new island: the hole projected onto its plane at the mesh's texel density.
        let pts: Vec<Vec3> = lp.iter().map(|v| m.position(*v)).collect();
        let turned = crate::uvfill::Directed::of(&polys).turned(&lp);
        p.uvs = Some(crate::uvfill::planar_island(&pts, crate::uvfill::density_or_default(m), turned, &mut crate::uvfill::Placer::beside(m)));
    }
    polys.push(p);
    rebuild(pos, polys)
}

/// Mirror the mesh across a plane through the origin (axis 0 = X, 1 = Y, 2 = Z) and join the
/// halves: vertices within `weld` of the plane are shared, faces lying on it are dropped.
pub fn mirror(m: &PolyMesh, axis: usize, weld: f32) -> OpResult {
    let axis = axis.min(2);
    let eps = if weld.is_finite() { weld.abs().max(1e-7) } else { 1e-4 };
    let n = m.vertex_count();
    if n.saturating_mul(2) > modelcraft_mesh::MAX_ELEMENTS || m.face_count().saturating_mul(2) > crate::MAX_RESULT_FACES {
        return Err(OpError::TooLarge(m.face_count().saturating_mul(2)));
    }
    let (mut pos, polys) = polys_of(m);
    let on_plane: Vec<bool> = pos.iter().map(|p| p[axis].abs() <= eps).collect();
    // Snap on-plane vertices exactly onto the plane.
    for (p, on) in pos.iter_mut().zip(&on_plane) {
        if *on {
            p[axis] = 0.0;
        }
    }
    let mut twin = vec![0u32; n];
    for i in 0..n {
        if on_plane.get(i).copied().unwrap_or(false) {
            twin[i] = i as u32;
        } else {
            let mut q = pos.get(i).copied().unwrap_or_default();
            q[axis] = -q[axis];
            twin[i] = push(&mut pos, q);
        }
    }
    let mut out = Vec::with_capacity(polys.len() * 2);
    for p in polys {
        if p.verts.iter().all(|v| on_plane.get(*v as usize).copied().unwrap_or(false)) {
            continue;
        }
        let mut q = p.clone();
        q.reverse();
        // Reversing turned the custom normals round; the mirror image reflects them instead.
        for nrm in q.normals.iter_mut().flatten() {
            *nrm = -*nrm;
            nrm[axis] = -nrm[axis];
        }
        for v in &mut q.verts {
            *v = twin.get(*v as usize).copied().unwrap_or(*v);
        }
        out.push(p);
        out.push(q);
    }
    compact(pos, out)
}

/// Check a selection fits the mesh (used by history steps to report stale selections).
pub fn check_selection(sel: &[u32], len: usize, what: &str) -> Result<(), OpError> {
    match sel.iter().find(|i| **i as usize >= len) {
        Some(i) => Err(OpError::Invalid(format!("{what} {i} no longer exists (the mesh has {len})"))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::*;
    use proptest::prelude::*;

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
    }

    #[test]
    fn extrude_one_face_of_a_cube() {
        let m = extrude_faces(&cube(), &[0], 1.0).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (12, 10));
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
    }

    #[test]
    fn extrude_region_keeps_inner_edges() {
        let g = Primitive::Plane { width: 2.0, depth: 2.0, segments: 2 }.build().unwrap();
        let m = extrude_faces(&g, &[0, 1, 2, 3], 0.5).unwrap();
        // 4 moved faces + 8 walls; the walls replace the open border.
        assert_eq!(m.face_count(), 12);
        assert_eq!(m.vertex_count(), 18);
    }

    #[test]
    fn inset_cube_face() {
        let m = inset_faces(&cube(), &[2], 0.3).unwrap();
        assert_eq!(m.face_count(), 10);
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
    }

    #[test]
    fn bevel_one_cube_edge() {
        let c = cube();
        let m = bevel_edges(&c, &[0], 0.2).unwrap();
        assert!(closed(&m), "bevel left a hole");
        assert_eq!(euler(&m), 2);
        assert_eq!((m.vertex_count(), m.face_count(), m.edge_count()), (10, 7, 15));
    }

    #[test]
    fn bevel_all_cube_edges_stays_closed() {
        let c = cube();
        let all: Vec<u32> = (0..12).collect();
        let m = bevel_edges(&c, &all, 0.2).unwrap();
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
        assert_eq!(m.face_count(), 6 + 12 + 8);
    }

    #[test]
    fn bevel_on_a_grid_fills_corner_holes() {
        let g = Primitive::Plane { width: 3.0, depth: 3.0, segments: 3 }.build().unwrap();
        // An interior edge of the grid.
        let e = (0..g.edge_count() as u32)
            .find(|e| {
                let (a, b) = g.edge_vertices(*e);
                !g.is_boundary_vertex(a) && !g.is_boundary_vertex(b)
            })
            .unwrap();
        let m = bevel_edges(&g, &[e], 0.1).unwrap();
        let boundary = (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count();
        assert_eq!(boundary, 12, "only the outer border stays open");
    }

    #[test]
    fn loop_cut_around_a_cube() {
        let c = cube();
        let ring = edge_ring(&c, 0);
        assert_eq!(ring.len(), 4, "a cube ring has four parallel edges");
        let m = loop_cut(&c, 0, 2).unwrap();
        assert_eq!(m.face_count(), 6 + 4 * 2);
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
    }

    #[test]
    fn loop_cut_stops_at_triangles_and_stays_conforming() {
        let s = Primitive::Sphere { radius: 1.0, segments: 8, rings: 6 }.build().unwrap();
        // A vertical edge in the quad band.
        let e = (0..s.edge_count() as u32)
            .find(|e| {
                let (a, b) = s.edge_vertices(*e);
                (s.position(a).y - s.position(b).y).abs() > 0.1 && s.position(a).y.abs() < 0.6 && s.position(b).y.abs() < 0.6
            })
            .unwrap();
        let m = loop_cut(&s, e, 1).unwrap();
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
        assert_eq!(m.face_count(), s.face_count() + 8);
    }

    #[test]
    fn merge_collapses_a_face() {
        let m = merge_vertices(&cube(), &[0, 1, 2, 3]).unwrap();
        m.validate().unwrap();
        assert!(m.vertex_count() < 8);
    }

    #[test]
    fn delete_and_weld() {
        let c = cube();
        let open = delete_faces(&c, &[0]).unwrap();
        assert_eq!(open.face_count(), 5);
        assert!(!closed(&open));
        let fewer = delete_vertices(&c, &[0]).unwrap();
        assert_eq!(fewer.face_count(), 3);
        assert_eq!(fewer.vertex_count(), 7);
        let tri = triangulate(&c).unwrap();
        assert_eq!(tri.face_count(), 12);
        let w = weld(&tri, 1e-4).unwrap();
        assert_eq!(w.vertex_count(), 8);
    }

    #[test]
    fn transform_and_flip() {
        let c = cube();
        let m = transform_vertices(&c, &[0, 1], Vec3::Y, Quat::IDENTITY, Vec3::ONE).unwrap();
        assert_eq!(m.position(0), c.position(0) + Vec3::Y);
        let f = flip_faces(&c, &[]).unwrap();
        assert!(f.face_normal(0).dot(f.face_center(0)) < 0.0);
    }

    #[test]
    fn bridge_fill_and_mirror() {
        let c = cube();
        // Bridging two opposite faces drills a tunnel: a closed surface of genus one.
        let holes = inset_faces(&c, &[0, 1], 0.5).unwrap();
        let t = bridge_faces(&holes, 0, 1).unwrap();
        assert!(closed(&t));
        assert_eq!(euler(&t), 0);
        assert!(bridge_faces(&c, 0, 0).is_err());
        let open = delete_faces(&c, &[3]).unwrap();
        let e = (0..open.edge_count() as u32).find(|e| open.is_boundary_edge(*e)).unwrap();
        let filled = fill_hole(&open, e).unwrap();
        assert!(closed(&filled));
        assert_eq!(euler(&filled), 2);
        assert!(filled.face_normal(5).dot(filled.face_center(5)) > 0.0, "filled face points out");
        // A box whose -X side sits on the mirror plane becomes a closed box twice as wide.
        let mut half = delete_faces(&c, &[1]).unwrap();
        half.map_positions(|_, p| p + Vec3::X);
        let m = mirror(&half, 0, 1e-4).unwrap();
        assert!(closed(&m), "mirror left the seam open");
        assert_eq!((m.vertex_count(), m.face_count()), (12, 10));
        let (lo, hi) = m.bounds();
        assert!((lo.x + 2.0).abs() < 1e-5 && (hi.x - 2.0).abs() < 1e-5);
    }

    #[test]
    fn stale_selections_are_ignored() {
        let c = cube();
        assert_eq!(extrude_faces(&c, &[99], 1.0).unwrap(), c);
        assert_eq!(bevel_edges(&c, &[1000], 0.1).unwrap(), c);
        assert_eq!(loop_cut(&c, 500, 1).unwrap(), c);
        assert!(check_selection(&[7], 6, "face").is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        /// Random sequences of edits on random primitives always validate.
        #[test]
        fn random_edit_sequences_stay_valid(kind in 0usize..7, ops in prop::collection::vec((0u8..20, 0u32..200, -1.0f32..1.0), 1..6)) {
            let kind = crate::primitives::KINDS[kind];
            let mut m = Primitive::default_of(kind).unwrap();
            if let Primitive::Sphere { segments, rings, .. } = &mut m { *segments = 8; *rings = 5; }
            let mut m = m.build().unwrap();
            for (op, i, x) in ops {
                let f = if m.face_count() > 0 { i % m.face_count() as u32 } else { 0 };
                let e = if m.edge_count() > 0 { i % m.edge_count() as u32 } else { 0 };
                let r = match op {
                    0 => extrude_faces(&m, &[f], x),
                    1 => inset_faces(&m, &[f], x.abs()),
                    2 => bevel_edges(&m, &[e], x.abs() * 0.3),
                    3 => loop_cut(&m, e, 1 + i % 3),
                    4 => merge_vertices(&m, &[f, f + 1]),
                    5 => delete_faces(&m, &[f]),
                    6 => crate::subdivide::catmull_clark(&m, 1),
                    9 => mirror(&m, (i % 3) as usize, 1e-3),
                    10 => fill_hole(&m, e).or_else(|_| Ok(m.clone())),
                    11 => bridge_faces(&m, f, (f + 3) % m.face_count().max(1) as u32).or_else(|_| Ok(m.clone())),
                    7 => bevel_edges(&m, &[e, e + 1, e + 2], x.abs() * 0.2),
                    12 => {
                        let profile = crate::bevel::BevelProfile::ALL[i as usize % 3];
                        crate::bevel::bevel_edges_with(&m, &[e, e + 1, e + 5], &crate::bevel::BevelOptions { width: x.abs() * 0.25, segments: 1 + i % 6, profile, tension: x.abs() })
                    }
                    13 => crate::bevel::bevel_vertices(&m, &[f % m.vertex_count().max(1) as u32], x.abs() * 0.3),
                    14 => crate::extrude::extrude_faces_with(
                        &m,
                        &[f, f + 1],
                        &crate::extrude::ExtrudeOptions { distance: x, offset: x * 0.2, subdivisions: 1 + i % 4, variation: x.abs(), seed: i, caps: i % 3 != 0, individual: i % 2 == 0 },
                    ),
                    15 => crate::loopcut::loop_cut_with(&m, e, &crate::loopcut::LoopCutOptions { cuts: 1 + i % 4, offset: x, symmetric: i % 2 == 0, profile: x }),
                    16 => crate::extrude::extrude_edges(&m, &[e, e + 1], x, x * 0.5).or_else(|_| Ok(m.clone())),
                    17 => {
                        let (lo, hi) = m.bounds();
                        let n = glam::Vec3::new((i % 3) as f32 - 1.0, x, 1.0 - (i % 2) as f32);
                        crate::cut::slice(&m, &crate::cut::Slice::plane((lo + hi) * 0.5 + n * 0.1, n))
                    }
                    18 => crate::cut::connect(&m, &[f % m.vertex_count().max(1) as u32, (f * 7 + 3) % m.vertex_count().max(1) as u32, (f * 13 + 5) % m.vertex_count().max(1) as u32]).or_else(|_| Ok(m.clone())),
                    19 => {
                        let nv = m.vertex_count().max(1) as u32;
                        let pts = [crate::cut::PenPoint::Vertex { v: f % nv }, crate::cut::PenPoint::Vertex { v: (f + 1) % nv }, crate::cut::PenPoint::Position { p: glam::Vec3::new(x, 1.0, 0.5) }];
                        crate::cut::add_polygon(&m, &pts, Some(glam::Vec3::Y)).or_else(|_| Ok(m.clone()))
                    }
                    _ => flip_faces(&m, &[f]),
                };
                m = r.unwrap();
                prop_assert!(m.validate().is_ok());
                if m.face_count() > 20_000 { break; }
            }
        }
    }
}
