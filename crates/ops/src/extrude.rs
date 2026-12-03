//! Extrude with options: faces (offset, steps along the wall, seeded variation, with or without
//! caps, region or one by one) and border edges.

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};
use modelcraft_mesh::NONE;

use crate::edit::{polys_of, push};
use crate::uvfill::{self, StripEdge};
use crate::{OpError, OpResult, PolyMesh, Polygon, clean_selection, rebuild};

/// Most rows a wall may be divided into.
pub const MAX_SUBDIVISIONS: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtrudeOptions {
    /// How far the new faces move along their normals.
    pub distance: f32,
    /// Slide the new border towards (positive) or away from (negative) the middle of the
    /// extruded faces, in model units.
    pub offset: f32,
    /// Rows of quads on each wall, 1 to [`MAX_SUBDIVISIONS`].
    pub subdivisions: u32,
    /// Random change of the distance, 0 to 1 of `distance` (seeded, so it repeats exactly).
    pub variation: f32,
    pub seed: u32,
    /// Keep the faces at the end of the extrusion; without them the wall is left open.
    pub caps: bool,
    /// Extrude each face on its own instead of the selection as one region.
    pub individual: bool,
}

impl Default for ExtrudeOptions {
    fn default() -> Self {
        ExtrudeOptions { distance: 0.0, offset: 0.0, subdivisions: 1, variation: 0.0, seed: 0, caps: true, individual: false }
    }
}

/// A repeatable number in -1..1 for a key and a seed (an integer hash, no state).
fn jitter(seed: u32, key: u32) -> f32 {
    let mut x = u64::from(key) ^ (u64::from(seed) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
}

/// A slide towards the middle: positive amounts stop short of it, negative ones go outwards.
fn slide(offset: f32, to_middle: f32) -> f32 {
    if offset >= 0.0 { offset.min(to_middle * 0.9) } else { offset }
}

fn clean(o: &ExtrudeOptions) -> Option<ExtrudeOptions> {
    if !o.distance.is_finite() || !o.offset.is_finite() || !o.variation.is_finite() {
        return None;
    }
    Some(ExtrudeOptions { subdivisions: o.subdivisions.clamp(1, MAX_SUBDIVISIONS), variation: o.variation.clamp(0.0, 1.0), ..*o })
}

/// Extrude faces. With `individual` each face goes on its own (walls between neighbours stay);
/// otherwise faces that share edges move together and only the border of the region gets walls.
pub fn extrude_faces_with(m: &PolyMesh, faces: &[u32], opts: &ExtrudeOptions) -> OpResult {
    let sel = clean_selection(faces, m.face_count());
    let Some(o) = clean(opts) else { return Ok(m.clone()) };
    if sel.is_empty() {
        return Ok(m.clone());
    }
    let rows = o.subdivisions as usize;
    if sel.len().saturating_mul(rows.saturating_mul(4)) > crate::MAX_RESULT_FACES {
        return Err(OpError::TooLarge(sel.len().saturating_mul(rows)));
    }
    let in_sel: HashSet<u32> = sel.iter().copied().collect();
    let (mut pos, mut polys) = polys_of(m);
    let uv_mode = m.has_uvs();
    let density = if uv_mode { uvfill::density_or_default(m) } else { 1.0 };
    // Ring r (0 = the original, rows = the end) of every extruded vertex: `rings[v][r]`.
    // Individual mode keys by (face, corner) instead, so it builds its own table.
    if o.individual {
        let mut cap_polys: Vec<(u32, Polygon)> = Vec::new();
        let mut walls: Vec<Polygon> = Vec::new();
        for &f in &sel {
            let n = m.face_normal(f);
            let c = m.face_center(f);
            let k = 1.0 + o.variation * jitter(o.seed, f);
            let hs: Vec<u32> = m.face_half_edges(f).collect();
            // Ring points per corner.
            let table: Vec<Vec<u32>> = hs
                .iter()
                .map(|h| {
                    let v = m.origin(*h);
                    let p = m.position(v);
                    let inward = (c - p).normalize_or_zero() * slide(o.offset, (c - p).length());
                    let end = p + n * o.distance * k + inward;
                    let mut col = vec![v];
                    for r in 1..=rows {
                        col.push(push(&mut pos, p.lerp(end, r as f32 / rows as f32)));
                    }
                    col
                })
                .collect();
            let top: Vec<u32> = table.iter().map(|c| c.last().copied().unwrap_or(0)).collect();
            let mut cap = Polygon::new(top);
            if uv_mode {
                cap.uvs = Some(hs.iter().map(|h| m.uv(*h)).collect());
            }
            cap.patch = m.patch(f);
            cap_polys.push((f, cap));
            let nn = hs.len();
            // The walls of this face unfold from its own UVs (each face on its own: the faces
            // around it get walls of their own).
            let strips: Vec<StripEdge> = hs.iter().map(|h| StripEdge::of_corner(m, *h)).collect();
            let dirs = if uv_mode { uvfill::strip_dirs(&strips, density) } else { Vec::new() };
            let len = |c: &Vec<u32>| wall_length(&pos, c);
            let lens: Vec<f32> = table.iter().map(len).collect();
            for i in 0..nn {
                let j = (i + 1) % nn;
                let (Some(ci), Some(cj)) = (table.get(i), table.get(j)) else { continue };
                for r in 0..rows {
                    let (Some(&a0), Some(&b0), Some(&b1), Some(&a1)) = (ci.get(r), cj.get(r), cj.get(r + 1), ci.get(r + 1)) else { continue };
                    let mut w = Polygon::new(vec![a0, b0, b1, a1]);
                    if let (true, Some(e), Some(d)) = (uv_mode, strips.get(i), dirs.get(i)) {
                        let (la, lb) = (lens.get(i).copied().unwrap_or(0.0), lens.get(j).copied().unwrap_or(0.0));
                        w.uvs = Some(wall_uvs(e, *d, (la, lb), r, rows));
                    }
                    w.patch = m.patch(f);
                    walls.push(w);
                }
            }
        }
        for (f, cap) in cap_polys {
            if let Some(slot) = polys.get_mut(f as usize) {
                if o.caps {
                    *slot = cap;
                } else {
                    slot.verts.clear();
                }
            }
        }
        polys.retain(|p| p.verts.len() >= 3);
        polys.extend(walls);
        return rebuild(pos, polys);
    }

    // Region mode.
    let mut dir: HashMap<u32, Vec3> = HashMap::new();
    let mut centers: HashMap<u32, (Vec3, f32)> = HashMap::new();
    for &f in &sel {
        let n = m.face_normal(f);
        let c = m.face_center(f);
        for v in m.face_vertices(f) {
            *dir.entry(v).or_default() += n;
            let e = centers.entry(v).or_default();
            e.0 += c;
            e.1 += 1.0;
        }
    }
    let mut verts: Vec<u32> = dir.keys().copied().collect();
    verts.sort_unstable();
    let mut table: HashMap<u32, Vec<u32>> = HashMap::new();
    for v in verts {
        let d = dir.get(&v).copied().unwrap_or_default();
        // Keep the offset distance for corners (scale by 1/cos of the spread).
        let n = d.normalize_or_zero();
        let mean = sel.iter().filter(|f| m.face_vertices(**f).any(|x| x == v)).map(|f| m.face_normal(*f).dot(n)).fold(1.0f32, f32::min).max(0.35);
        let p = m.position(v);
        let k = 1.0 + o.variation * jitter(o.seed, v);
        // Slide inwards along the plane of the region by the offset.
        let inward = match centers.get(&v) {
            Some((sum, count)) if *count > 0.0 && o.offset != 0.0 => {
                let to = *sum / *count - p;
                let flat = to - n * to.dot(n);
                let len = flat.length();
                if len > 1e-9 { flat / len * slide(o.offset, len) } else { Vec3::ZERO }
            }
            _ => Vec3::ZERO,
        };
        let end = p + n * o.distance * k / mean + inward;
        let mut col = vec![v];
        for r in 1..=rows {
            col.push(push(&mut pos, p.lerp(end, r as f32 / rows as f32)));
        }
        table.insert(v, col);
    }
    let end_of = |v: u32| table.get(&v).and_then(|c| c.last().copied()).unwrap_or(v);
    for &f in &sel {
        if let Some(poly) = polys.get_mut(f as usize) {
            if o.caps {
                for v in &mut poly.verts {
                    *v = end_of(*v);
                }
            } else {
                poly.verts.clear();
            }
        }
    }
    polys.retain(|p| p.verts.len() >= 3);
    // The border of the region: every half-edge of a selected face whose other side is not
    // selected gets a wall.
    let border: Vec<(u32, u32)> = sel
        .iter()
        .flat_map(|&f| m.face_half_edges(f).map(move |h| (h, f)))
        .filter(|(h, _)| {
            let other = m.face_of(m.twin(*h));
            other == NONE || !in_sel.contains(&other)
        })
        .collect();
    let strips: Vec<StripEdge> = border.iter().map(|(h, _)| StripEdge::of_corner(m, *h)).collect();
    let dirs = if uv_mode { uvfill::strip_dirs(&strips, density) } else { Vec::new() };
    for (k, (h, f)) in border.iter().enumerate() {
        let (a, b) = (m.origin(*h), m.dest(*h));
        let (Some(ca), Some(cb)) = (table.get(&a), table.get(&b)) else { continue };
        let lens = (wall_length(&pos, ca), wall_length(&pos, cb));
        for r in 0..rows {
            let (Some(&a0), Some(&b0), Some(&b1), Some(&a1)) = (ca.get(r), cb.get(r), cb.get(r + 1), ca.get(r + 1)) else { continue };
            let mut p = Polygon::new(vec![a0, b0, b1, a1]);
            if let (true, Some(e), Some(d)) = (uv_mode, strips.get(k), dirs.get(k)) {
                p.uvs = Some(wall_uvs(e, *d, lens, r, rows));
            }
            p.patch = m.patch(*f);
            polys.push(p);
        }
    }
    rebuild(pos, polys)
}

/// How far the column of ring points `col` (the original point first, the end last) reaches.
fn wall_length(pos: &[Vec3], col: &[u32]) -> f32 {
    let at = |i: Option<&u32>| i.and_then(|v| pos.get(*v as usize)).copied().unwrap_or_default();
    let l = at(col.first()).distance(at(col.last()));
    if l.is_finite() { l } else { 0.0 }
}

/// UVs of wall row `r` of `rows` (row `rows` is the end, next to the cap) along border edge `e`:
/// the end row takes the cap's own edge UVs, and the wall unfolds away from the cap in UV space
/// by its length in the model (`dirs` carry the UV step per model unit), so a checker keeps its
/// squares.
fn wall_uvs(e: &StripEdge, dirs: (Vec2, Vec2), lens: (f32, f32), r: usize, rows: usize) -> Vec<Vec2> {
    let at = |base: Vec2, dir: Vec2, len: f32, row: usize| base + dir * (len * (rows - row.min(rows)) as f32 / rows.max(1) as f32);
    vec![at(e.ua, dirs.0, lens.0, r), at(e.ub, dirs.1, lens.1, r), at(e.ub, dirs.1, lens.1, r + 1), at(e.ua, dirs.0, lens.0, r + 1)]
}

/// UVs of wall row `r` of `rows` along half-edge `h`: the edge's own UVs, stepping down (used by
/// the extrusion along a path).
pub(crate) fn edge_strip_uvs(m: &PolyMesh, h: u32, r: usize, rows: usize) -> Vec<Vec2> {
    let (ua, ub) = (m.uv(h), m.uv(m.next(h)));
    let step = Vec2::new(0.0, 0.05 / rows as f32);
    let (lo, hi) = (step * r as f32, step * (r + 1) as f32);
    vec![ua - lo, ub - lo, ub - hi, ua - hi]
}

/// Extrude edges on the border of an open mesh: each gets a new quad wall and the edge moves
/// outwards by `distance` (away from its face, in the plane of the face) and by `lift` along
/// the face normal. Edges that are not on the border are skipped, because a closed surface has no
/// free side to pull them to; no usable edge is an error.
pub fn extrude_edges(m: &PolyMesh, edges: &[u32], distance: f32, lift: f32) -> OpResult {
    if !distance.is_finite() || !lift.is_finite() {
        return Ok(m.clone());
    }
    let sel = clean_selection(edges, m.edge_count());
    if sel.is_empty() {
        return Ok(m.clone());
    }
    // (boundary half-edge a -> b with no face, the face on its other side)
    let mut walls: Vec<(u32, u32, u32, u32)> = Vec::new();
    for e in sel {
        let h = m.edge_half_edge(e);
        let (hb, hf) = if m.face_of(h) == NONE { (h, m.twin(h)) } else { (m.twin(h), h) };
        if m.face_of(hb) != NONE || m.face_of(hf) == NONE {
            continue;
        }
        walls.push((m.origin(hb), m.dest(hb), m.face_of(hf), hf));
    }
    if walls.is_empty() {
        return Err(OpError::Invalid("pick edges on the border of the mesh: the edges inside a closed surface have no free side to extrude into".into()));
    }
    if walls.len() > crate::MAX_RESULT_FACES {
        return Err(OpError::TooLarge(walls.len()));
    }
    // Direction per vertex: the outward pushes of the walls that meet there, mitred.
    let outward = |hf: u32, f: u32| -> (Vec3, Vec3) {
        let (a, b) = (m.position(m.origin(hf)), m.position(m.dest(hf)));
        let n = m.face_normal(f);
        let mut out = n.cross(b - a).normalize_or_zero();
        if out.dot(m.face_center(f) - (a + b) * 0.5) > 0.0 {
            out = -out;
        }
        (out, n)
    };
    let mut push_sum: HashMap<u32, (Vec3, Vec3)> = HashMap::new();
    for (a, b, f, hf) in &walls {
        let (out, n) = outward(*hf, *f);
        for v in [*a, *b] {
            let e = push_sum.entry(v).or_default();
            e.0 += out;
            e.1 += n;
        }
    }
    let (mut pos, mut polys) = polys_of(m);
    let mut copy: HashMap<u32, u32> = HashMap::new();
    let mut vs: Vec<u32> = push_sum.keys().copied().collect();
    vs.sort_unstable();
    for v in vs {
        let (o, n) = push_sum.get(&v).copied().unwrap_or_default();
        let d = o.normalize_or_zero();
        // Walls that meet at a corner push along the bisector, scaled so each keeps its distance.
        let cos = walls.iter().filter(|w| w.0 == v || w.1 == v).map(|w| outward(w.3, w.2).0.dot(d)).fold(1.0f32, f32::min).max(0.35);
        let p = m.position(v) + d * distance / cos + n.normalize_or_zero() * lift;
        copy.insert(v, push(&mut pos, p));
    }
    let density = uvfill::density_or_default(m);
    // hf runs b → a along the face: its strip edge starts at b.
    let strips: Vec<StripEdge> = if m.has_uvs() { walls.iter().map(|w| StripEdge::of_corner(m, w.3)).collect() } else { Vec::new() };
    let dirs = uvfill::strip_dirs(&strips, density);
    for (k, (a, b, f, _)) in walls.into_iter().enumerate() {
        let (Some(&a2), Some(&b2)) = (copy.get(&a), copy.get(&b)) else { continue };
        let mut p = Polygon::new(vec![a, b, b2, a2]);
        if let (Some(e), Some(d)) = (strips.get(k), dirs.get(k)) {
            // The strip runs b → a along the face; the wall's base a → b is the same edge, and
            // the wall grows away from the face from length 0 (its base) to the pushed edge.
            let len = |v: u32, v2: u32| {
                let l = pos.get(v as usize).copied().unwrap_or_default().distance(pos.get(v2 as usize).copied().unwrap_or_default());
                if l.is_finite() { l } else { 0.0 }
            };
            p.uvs = Some(vec![e.ub, e.ua, e.ua + d.0 * len(b, b2), e.ub + d.1 * len(a, a2)]);
        }
        p.patch = m.patch(f);
        polys.push(p);
    }
    rebuild(pos, polys)
}

/// Extrude vertices: each selected vertex is pulled out into a spike. The edges that meet at it
/// are cut `width` from it (at most 0.45 of the shortest of them), every face around it gives up
/// that corner, and the gap is filled with a fan of triangles up to the vertex itself, moved
/// `distance` along its normal. A polygon mesh has no loose edges, so this is how a single point
/// is extruded; vertices on the border work too and leave the fan open on that side.
pub fn extrude_vertices(m: &PolyMesh, verts: &[u32], width: f32, distance: f32) -> OpResult {
    if !width.is_finite() || !distance.is_finite() || width <= 0.0 {
        return Ok(m.clone());
    }
    let sel: HashSet<u32> = clean_selection(verts, m.vertex_count()).into_iter().filter(|v| m.vertex_faces(*v).next().is_some()).collect();
    if sel.is_empty() {
        return Ok(m.clone());
    }
    let normals = m.vertex_normals();
    let mut pos = m.positions().to_vec();
    let uv_mode = m.has_uvs();
    let limit = |v: u32| m.vertex_neighbors(v).map(|w| m.position(v).distance(m.position(w))).fold(f32::MAX, f32::min) * 0.45;
    // The cut point on edge `e` near vertex `v`.
    let mut cuts: HashMap<(u32, u32), u32> = HashMap::new();
    let mut cut = |v: u32, h: u32, pos: &mut Vec<Vec3>| -> u32 {
        *cuts.entry((v, m.edge_of(h))).or_insert_with(|| {
            let x = if m.origin(h) == v { m.dest(h) } else { m.origin(h) };
            let (pv, px) = (m.position(v), m.position(x));
            push(pos, pv + (px - pv).normalize_or_zero() * width.min(limit(v)))
        })
    };
    let mut polys = Vec::with_capacity(m.face_count());
    let mut spikes: Vec<Polygon> = Vec::new();
    for f in 0..m.face_count() as u32 {
        let mut vs = Vec::new();
        let mut uvs: Vec<Vec2> = Vec::new();
        for h in m.face_half_edges(f) {
            let v = m.origin(h);
            let uv = m.uv(h);
            if sel.contains(&v) {
                let (a, b) = (cut(v, m.prev(h), &mut pos), cut(v, h, &mut pos));
                vs.extend([a, b]);
                uvs.extend([uv, uv]);
                // The face runs a -> b, so its spike triangle runs b -> a -> the tip.
                let mut t = Polygon::new(vec![b, a, v]);
                t.uvs = uv_mode.then_some(vec![uv; 3]);
                t.patch = m.patch(f);
                spikes.push(t);
            } else {
                vs.push(v);
                uvs.push(uv);
            }
        }
        let mut p = Polygon::new(vs);
        p.uvs = uv_mode.then_some(uvs);
        p.patch = m.patch(f);
        polys.push(p);
    }
    if polys.len().saturating_add(spikes.len()) > crate::MAX_RESULT_FACES {
        return Err(OpError::TooLarge(polys.len().saturating_add(spikes.len())));
    }
    for v in &sel {
        if let (Some(p), Some(n)) = (pos.get_mut(*v as usize), normals.get(*v as usize)) {
            *p += n.normalize_or_zero() * distance;
        }
    }
    polys.extend(spikes);
    rebuild(pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::*;

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
    }
    fn grid() -> PolyMesh {
        Primitive::Plane { width: 2.0, depth: 2.0, segments: 2 }.build().unwrap()
    }

    #[test]
    fn the_defaults_are_the_plain_extrude() {
        let m = extrude_faces_with(&cube(), &[0], &ExtrudeOptions { distance: 1.0, ..Default::default() }).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (12, 10));
        assert_eq!(m, crate::edit::extrude_faces(&cube(), &[0], 1.0).unwrap());
        assert!(closed(&m));
    }

    #[test]
    fn subdivisions_add_rows_to_every_wall() {
        for rows in 1..=6u32 {
            let m = extrude_faces_with(&cube(), &[0], &ExtrudeOptions { distance: 1.0, subdivisions: rows, ..Default::default() }).unwrap();
            assert!(closed(&m));
            assert_eq!(euler(&m), 2);
            assert_eq!(m.face_count(), 6 + 4 * rows as usize);
        }
    }

    #[test]
    fn without_caps_the_end_stays_open() {
        let m = extrude_faces_with(&cube(), &[0], &ExtrudeOptions { distance: 1.0, caps: false, ..Default::default() }).unwrap();
        assert!(!closed(&m));
        let open = (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count();
        assert_eq!(open, 4);
        m.validate().unwrap();
    }

    #[test]
    fn offset_slides_the_border_in_and_out() {
        // The box is 2 wide; the extruded face makes it 3 tall. Its narrowest extent shows
        // whether the cap stayed inside the box or grew past it.
        let at = |offset: f32| {
            let m = extrude_faces_with(&cube(), &[0], &ExtrudeOptions { distance: 1.0, offset, ..Default::default() }).unwrap();
            let (lo, hi) = m.bounds();
            (hi - lo).min_element()
        };
        assert!((at(0.0) - 2.0).abs() < 1e-4);
        assert!((at(0.4) - 2.0).abs() < 1e-4, "a positive offset pulls the cap inside");
        // The corners slide 0.5 along the diagonal: 0.5 / sqrt 2 on each axis, on both sides.
        assert!((at(-0.5) - (2.0 + 2.0 * 0.5 / 2f32.sqrt())).abs() < 1e-3, "a negative offset grows the cap beyond the box");
        let inset = extrude_faces_with(&cube(), &[0], &ExtrudeOptions { distance: 1.0, offset: 0.4, ..Default::default() }).unwrap();
        assert!(closed(&inset));
        assert_eq!(euler(&inset), 2);
    }

    #[test]
    fn region_interior_vertices_stay_put_with_an_offset() {
        let g = grid();
        let m = extrude_faces_with(&g, &[0, 1, 2, 3], &ExtrudeOptions { distance: 0.5, offset: 0.2, ..Default::default() }).unwrap();
        // The middle vertex of the 2 x 2 grid has all four faces around it: it moves only up.
        let centre = m.positions().iter().filter(|p| p.x.abs() < 1e-5 && p.z.abs() < 1e-5 && p.y > 0.4).count();
        assert_eq!(centre, 1);
        m.validate().unwrap();
    }

    #[test]
    fn individual_extrusion_keeps_neighbouring_walls() {
        let g = grid();
        let region = extrude_faces_with(&g, &[0, 1, 2, 3], &ExtrudeOptions { distance: 0.5, ..Default::default() }).unwrap();
        let each = extrude_faces_with(&g, &[0, 1, 2, 3], &ExtrudeOptions { distance: 0.5, individual: true, ..Default::default() }).unwrap();
        assert_eq!(region.face_count(), 12);
        // Four caps and 4 * 4 walls.
        assert_eq!(each.face_count(), 4 + 16);
        each.validate().unwrap();
        let c = extrude_faces_with(&cube(), &[0, 1, 2, 3, 4, 5], &ExtrudeOptions { distance: 0.3, individual: true, ..Default::default() }).unwrap();
        assert!(closed(&c));
        assert_eq!(euler(&c), 2, "every shared edge now has a wall on each side");
        assert_eq!(c.face_count(), 6 + 24);
    }

    #[test]
    fn variation_is_seeded_and_bounded() {
        let o = ExtrudeOptions { distance: 1.0, variation: 0.5, seed: 7, individual: true, ..Default::default() };
        let a = extrude_faces_with(&cube(), &[0, 1, 2, 3, 4, 5], &o).unwrap();
        let b = extrude_faces_with(&cube(), &[0, 1, 2, 3, 4, 5], &o).unwrap();
        assert_eq!(a, b, "same seed, same result");
        let c = extrude_faces_with(&cube(), &[0, 1, 2, 3, 4, 5], &ExtrudeOptions { seed: 8, ..o }).unwrap();
        assert_ne!(a, c);
        let (lo, hi) = a.bounds();
        // Faces start at 1.0 from the centre and move 0.5..1.5 outwards.
        assert!(hi.max_element() <= 2.5 + 1e-4 && lo.min_element() >= -2.5 - 1e-4);
        for seed in 0..50 {
            for key in 0..50 {
                let j = jitter(seed, key);
                assert!((-1.0..=1.0).contains(&j));
            }
        }
    }

    #[test]
    fn hostile_numbers_change_nothing_or_are_clamped() {
        let c = cube();
        assert_eq!(extrude_faces_with(&c, &[0], &ExtrudeOptions { distance: f32::NAN, ..Default::default() }).unwrap(), c);
        assert_eq!(extrude_faces_with(&c, &[99], &ExtrudeOptions { distance: 1.0, ..Default::default() }).unwrap(), c);
        let m = extrude_faces_with(&c, &[0], &ExtrudeOptions { distance: 1.0, subdivisions: 9999, variation: 50.0, ..Default::default() }).unwrap();
        assert_eq!(m.face_count(), 6 + 4 * MAX_SUBDIVISIONS as usize);
    }

    #[test]
    fn border_edges_extrude_and_inner_edges_do_not() {
        let g = grid();
        let border: Vec<u32> = (0..g.edge_count() as u32).filter(|e| g.is_boundary_edge(*e)).collect();
        assert_eq!(border.len(), 8);
        let m = extrude_edges(&g, &border, 0.5, 0.0).unwrap();
        m.validate().unwrap();
        assert_eq!(m.face_count(), 4 + 8);
        let (lo, hi) = m.bounds();
        assert!((hi.x - 1.5).abs() < 1e-4 && (lo.z + 1.5).abs() < 1e-4, "the border moved outwards: {lo:?} {hi:?}");
        // Lift raises the new edge.
        let up = extrude_edges(&g, &border[..1], 0.0, 0.7).unwrap();
        assert!(up.bounds().1.y > 0.69);
        // A closed cube has no border.
        assert!(extrude_edges(&cube(), &[0], 1.0, 0.0).is_err());
        assert_eq!(extrude_edges(&g, &[], 1.0, 0.0).unwrap(), g);
    }

    #[test]
    fn extruding_a_whole_border_ring_makes_a_clean_rim() {
        let g = grid();
        let border: Vec<u32> = (0..g.edge_count() as u32).filter(|e| g.is_boundary_edge(*e)).collect();
        let m = extrude_edges(&g, &border, 0.3, 0.0).unwrap();
        let open = (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count();
        assert_eq!(open, 8, "the new border has the same number of edges");
    }

    #[test]
    fn walls_unfold_from_the_cap_with_square_cells() {
        let c = cube();
        for opts in [
            ExtrudeOptions { distance: 1.0, ..Default::default() },
            ExtrudeOptions { distance: 0.7, subdivisions: 3, ..Default::default() },
            ExtrudeOptions { distance: 1.0, individual: true, ..Default::default() },
        ] {
            let m = extrude_faces_with(&c, &[0], &opts).unwrap();
            assert!(uvs_usable(&m), "{opts:?}");
            // The walls (the new faces) unfold at the cap edge's own UV density: a checker keeps
            // square cells on them instead of a thin strip.
            for f in c.face_count() as u32..m.face_count() as u32 {
                assert!(square_cells(&m, f, 0.02), "{opts:?}: wall {f}");
            }
        }
        // The wall rows that meet the cap use the cap's own edge UVs: no seam between cap and wall.
        let m = extrude_faces_with(&c, &[0], &ExtrudeOptions { distance: 1.0, ..Default::default() }).unwrap();
        let cap = 0u32;
        for h in m.face_half_edges(cap) {
            let wall = m.twin(h);
            let (a, b) = (m.origin(h), m.dest(h));
            let at = |f_h: u32, v: u32| m.face_half_edges(m.face_of(f_h)).find(|x| m.origin(*x) == v).map(|x| m.uv(x)).unwrap();
            assert!(at(wall, a).distance(m.uv(h)) < 1e-5 && at(wall, b).distance(m.uv(m.next(h))) < 1e-5);
        }
    }

    #[test]
    fn border_edge_walls_unfold_with_square_cells() {
        let g = grid();
        let border: Vec<u32> = (0..g.edge_count() as u32).filter(|e| g.is_boundary_edge(*e)).collect();
        let m = extrude_edges(&g, &border[..2], 0.5, 0.0).unwrap();
        assert!(uvs_usable(&m));
        for f in g.face_count() as u32..m.face_count() as u32 {
            assert!(square_cells(&m, f, 0.02), "wall {f}");
        }
    }

    #[test]
    fn hostile_uvs_give_finite_walls() {
        // All UVs zero (no texel density) and huge ones: the walls still get finite UVs.
        for v in [0.0f32, 1e30] {
            let mut c = cube();
            let n = c.corner_count();
            c.set_uvs(&vec![glam::Vec2::splat(v); n]).unwrap();
            for o in [ExtrudeOptions { distance: 1.0, ..Default::default() }, ExtrudeOptions { distance: 1.0, individual: true, ..Default::default() }] {
                let m = extrude_faces_with(&c, &[0, 1], &o).unwrap();
                assert!(m.corner_uvs().iter().all(|u| u.is_finite()), "{v}");
            }
        }
    }

    #[test]
    fn walls_read_the_right_way_round() {
        let c = cube();
        for f in 0..6u32 {
            for opts in [
                ExtrudeOptions { distance: 1.0, ..Default::default() },
                ExtrudeOptions { distance: -0.5, subdivisions: 2, ..Default::default() },
                ExtrudeOptions { distance: 1.0, individual: true, ..Default::default() },
            ] {
                let m = extrude_faces_with(&c, &[f], &opts).unwrap();
                let bad = mirrored(&m, 0..m.face_count() as u32);
                assert!(bad.is_empty(), "face {f} {opts:?}: mirrored {bad:?}");
            }
        }
        let g = grid();
        let border: Vec<u32> = (0..g.edge_count() as u32).filter(|e| g.is_boundary_edge(*e)).collect();
        let m = extrude_edges(&g, &border, 0.5, 0.2).unwrap();
        let bad = mirrored(&m, 0..m.face_count() as u32);
        assert!(bad.is_empty(), "edge walls: mirrored {bad:?}");
    }

    #[test]
    fn a_vertex_extrudes_into_a_spike() {
        let c = cube();
        let v = 0u32;
        let n = c.vertex_normals()[v as usize];
        let start = c.position(v);
        let m = extrude_vertices(&c, &[v], 0.5, 1.0).unwrap();
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
        // Three faces meet at a cube corner: three cut points and three spike triangles.
        assert_eq!((m.vertex_count(), m.face_count()), (8 + 3, 6 + 3));
        assert!(m.position(v).distance(start + n * 1.0) < 1e-5, "the tip moved along the normal");
        // Every face around the tip is a triangle of the spike.
        assert!(m.vertex_faces(v).all(|f| m.face_vertices(f).count() == 3));
        // A grid's inner vertex and a border vertex both work.
        let g = grid();
        let mid = (0..g.vertex_count() as u32).find(|v| g.position(*v).length() < 1e-5).unwrap();
        let border = (0..g.vertex_count() as u32).find(|v| g.is_boundary_vertex(*v)).unwrap();
        let s = extrude_vertices(&g, &[mid, border], 0.3, 0.5).unwrap();
        s.validate().unwrap();
        assert!((s.position(mid).y - 0.5).abs() < 1e-5);
    }

    #[test]
    fn vertex_extrusion_survives_hostile_input() {
        let c = cube();
        assert_eq!(extrude_vertices(&c, &[0], f32::NAN, 1.0).unwrap(), c);
        assert_eq!(extrude_vertices(&c, &[0], 0.5, f32::INFINITY).unwrap(), c);
        assert_eq!(extrude_vertices(&c, &[0], -1.0, 1.0).unwrap(), c);
        assert_eq!(extrude_vertices(&c, &[u32::MAX, 99], 0.5, 1.0).unwrap(), c);
        // A huge width is held to under half of the shortest edge, so neighbours never cross.
        let all: Vec<u32> = (0..8).collect();
        let m = extrude_vertices(&c, &all, 1e9, 0.5).unwrap();
        assert!(closed(&m));
        assert_eq!(m.face_count(), 6 + 24);
        assert!(m.positions().iter().all(|p| p.is_finite()));
    }
}
