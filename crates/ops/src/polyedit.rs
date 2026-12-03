//! Small polygon edits: collapse a selection to points, poke faces, turn (spin) edges and join
//! triangles into quads.
//!
//! Like every operation they take a mesh and return a new one built through
//! [`PolyMesh::build`]. UVs and corner colours travel with the corners; a new corner (the centre
//! of a poked face) gets the average of the corners around it. Edge tags (crease, hard) stay on
//! the edges that remain, borders included; edges an edit makes are plain. Each walk over the
//! mesh is linear in its size (plus one sort for the quad pairing), and the result size is checked against
//! [`MAX_RESULT_FACES`] before anything is allocated.

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};
use modelcraft_mesh::{EdgeTag, NONE};

use crate::edit::{compact, polys_of};
use crate::{MAX_RESULT_FACES, OpError, OpResult, PolyMesh, Polygon, clean_selection, rebuild};

/// Which kind of element a selection names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Elements {
    Vertices,
    Edges,
    Faces,
}

fn find(parent: &mut [u32], mut v: u32) -> u32 {
    // Path halving: every step at least halves the remaining path, so this ends.
    while let Some(&p) = parent.get(v as usize) {
        if p == v {
            break;
        }
        let gp = parent.get(p as usize).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(v as usize) {
            *slot = gp;
        }
        v = gp;
    }
    v
}

fn join(parent: &mut [u32], a: u32, b: u32) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        // The smaller root wins, so every parent points to a smaller index and there are no cycles.
        if let Some(slot) = parent.get_mut(ra.max(rb) as usize) {
            *slot = ra.min(rb);
        }
    }
}

/// Collapse each connected part of the selection to one point at its centre: a run of edges or
/// a patch of faces becomes a single vertex, and the faces around it close up. Faces left with
/// fewer than three corners disappear. Selected vertices collapse as one group per connected run
/// of edges between them (two selected vertices that share no edge stay apart).
pub fn collapse(m: &PolyMesh, kind: Elements, sel: &[u32]) -> OpResult {
    let nv = m.vertex_count();
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    let mut touched: HashSet<u32> = HashSet::new();
    match kind {
        Elements::Edges => {
            for e in clean_selection(sel, m.edge_count()) {
                let (a, b) = m.edge_vertices(e);
                join(&mut parent, a, b);
                touched.extend([a, b]);
            }
        }
        Elements::Faces => {
            for f in clean_selection(sel, m.face_count()) {
                let vs: Vec<u32> = m.face_vertices(f).collect();
                for w in vs.windows(2) {
                    if let [a, b] = w {
                        join(&mut parent, *a, *b);
                    }
                }
                touched.extend(vs);
            }
        }
        Elements::Vertices => {
            let set: HashSet<u32> = clean_selection(sel, nv).into_iter().collect();
            for e in 0..m.edge_count() as u32 {
                let (a, b) = m.edge_vertices(e);
                if set.contains(&a) && set.contains(&b) {
                    join(&mut parent, a, b);
                    touched.extend([a, b]);
                }
            }
        }
    }
    if touched.is_empty() {
        return Ok(m.clone());
    }
    let mut sum: HashMap<u32, (Vec3, u32)> = HashMap::new();
    for &v in &touched {
        let r = find(&mut parent, v);
        let e = sum.entry(r).or_insert((Vec3::ZERO, 0));
        e.0 += m.position(v);
        e.1 += 1;
    }
    let (mut pos, mut polys) = polys_of(m);
    for (r, (s, n)) in &sum {
        if let Some(p) = pos.get_mut(*r as usize) {
            *p = *s / (*n).max(1) as f32;
        }
    }
    let roots: Vec<u32> = (0..nv as u32).map(|v| find(&mut parent, v)).collect();
    for p in &mut polys {
        for v in &mut p.verts {
            *v = roots.get(*v as usize).copied().unwrap_or(*v);
        }
    }
    compact(pos, polys)
}

/// The face count poking `faces` gives (every face when it is empty), without building anything.
pub fn poke_face_count(m: &PolyMesh, faces: &[u32]) -> usize {
    if faces.is_empty() {
        return (0..m.face_count() as u32).map(|f| m.face_len(f)).sum();
    }
    let sel = clean_selection(faces, m.face_count());
    m.face_count() - sel.len() + sel.iter().map(|f| m.face_len(*f)).sum::<usize>()
}

/// Poke each selected face (every face when the selection is empty): a new vertex at its centre,
/// moved along the face normal by `offset`, and a fan of triangles to it.
pub fn poke(m: &PolyMesh, faces: &[u32], offset: f32) -> OpResult {
    let total = poke_face_count(m, faces);
    if total > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(total));
    }
    let sel: HashSet<u32> = if faces.is_empty() { (0..m.face_count() as u32).collect() } else { clean_selection(faces, m.face_count()).into_iter().collect() };
    if m.vertex_count() + sel.len() > modelcraft_mesh::MAX_ELEMENTS {
        return Err(OpError::TooLarge(total));
    }
    let off = if offset.is_finite() { offset.clamp(-1.0e4, 1.0e4) } else { 0.0 };
    let (mut pos, polys) = polys_of(m);
    let mut out = Vec::with_capacity(total);
    for (f, p) in polys.into_iter().enumerate() {
        if !sel.contains(&(f as u32)) {
            out.push(p);
            continue;
        }
        let n = p.verts.len();
        pos.push(m.face_center(f as u32) + m.face_normal(f as u32) * off);
        let mid = (pos.len() - 1) as u32;
        let uv_c = p.uvs.as_ref().map(|u| u.iter().copied().sum::<Vec2>() / n.max(1) as f32);
        let col_c = p.colors.as_ref().map(|c| average_color(c));
        for i in 0..n {
            let j = (i + 1) % n;
            let (Some(&a), Some(&b)) = (p.verts.get(i), p.verts.get(j)) else { continue };
            let mut t = Polygon::new(vec![a, b, mid]);
            t.patch = p.patch;
            if let (Some(u), Some(uc)) = (&p.uvs, uv_c) {
                t.uvs = Some(vec![u.get(i).copied().unwrap_or_default(), u.get(j).copied().unwrap_or_default(), uc]);
            }
            if let (Some(c), Some(cc)) = (&p.colors, col_c) {
                let w = modelcraft_mesh::WHITE;
                t.colors = Some(vec![c.get(i).copied().unwrap_or(w), c.get(j).copied().unwrap_or(w), cc]);
            }
            // The outer edge keeps its tag; the two spokes are new.
            if let Some(e) = &p.edges {
                t.edges = Some(vec![e.get(i).copied().unwrap_or_default(), EdgeTag::default(), EdgeTag::default()]);
            }
            out.push(t);
        }
    }
    rebuild(pos, out)
}

fn average_color(c: &[[f32; 4]]) -> [f32; 4] {
    let mut s = [0.0f32; 4];
    for x in c {
        for (a, b) in s.iter_mut().zip(x) {
            *a += b;
        }
    }
    let n = c.len().max(1) as f32;
    s.map(|a| a / n)
}

/// One corner of a polygon with what it carries, and the tag of the edge leaving it in the face
/// it came from.
#[derive(Clone, Copy)]
struct Corner {
    v: u32,
    uv: Option<Vec2>,
    col: Option<[f32; 4]>,
    tag: EdgeTag,
}

impl Corner {
    /// The same corner, leaving along a new (plain) edge.
    fn plain(self) -> Corner {
        Corner { tag: EdgeTag::default(), ..self }
    }
}

/// A polygon through `cs`; each corner's tag goes on the edge to the next corner, so a corner
/// must be taken from the face whose edge it leaves along.
fn polygon(cs: &[Corner], (patch, material): (u32, u32), uvs: bool, cols: bool) -> Polygon {
    Polygon {
        verts: cs.iter().map(|c| c.v).collect(),
        uvs: uvs.then(|| cs.iter().map(|c| c.uv.unwrap_or_default()).collect()),
        colors: cols.then(|| cs.iter().map(|c| c.col.unwrap_or(modelcraft_mesh::WHITE)).collect()),
        edges: cs.iter().any(|c| c.tag != EdgeTag::default()).then(|| cs.iter().map(|c| c.tag).collect()),
        normals: None,
        patch,
        material,
    }
}

/// The corners of face `f` in `polys`, starting at the corner where half-edge `h` begins.
fn face_from(m: &PolyMesh, polys: &[Polygon], f: u32, h: u32) -> Option<Vec<Corner>> {
    let p = polys.get(f as usize)?;
    let start = m.face_half_edges(f).position(|x| x == h)?;
    let n = p.verts.len();
    (0..n)
        .map(|i| {
            let k = (start + i) % n;
            Some(Corner {
                v: *p.verts.get(k)?,
                uv: p.uvs.as_ref().and_then(|u| u.get(k).copied()),
                col: p.colors.as_ref().and_then(|c| c.get(k).copied()),
                tag: p.edges.as_ref().and_then(|e| e.get(k).copied()).unwrap_or_default(),
            })
        })
        .collect()
}

/// Whether two corners of one vertex carry the same UV and colour (no seam between them).
fn same(a: &Corner, b: &Corner) -> bool {
    let uv = match (a.uv, b.uv) {
        (Some(x), Some(y)) => x.distance_squared(y) < 1e-10,
        _ => true,
    };
    let col = match (a.col, b.col) {
        (Some(x), Some(y)) => x.iter().zip(y.iter()).all(|(p, q)| (p - q).abs() < 1e-6),
        _ => true,
    };
    uv && col
}

/// The two faces beside half-edge `h` as corner lists `[a, b, p1 ..]` and `[b, a, q1 ..]`, when
/// the edge is inner and has no seam at its ends.
fn pair(m: &PolyMesh, polys: &[Polygon], h: u32) -> Option<(u32, u32, Vec<Corner>, Vec<Corner>)> {
    let t = m.twin(h);
    let (f1, f2) = (m.face_of(h), m.face_of(t));
    if f1 == NONE || f2 == NONE || f1 == f2 {
        return None;
    }
    let (c1, c2) = (face_from(m, polys, f1, h)?, face_from(m, polys, f2, t)?);
    let ok = same(c1.first()?, c2.get(1)?) && same(c1.get(1)?, c2.first()?) && c1.len() >= 3 && c2.len() >= 3;
    ok.then_some((f1, f2, c1, c2))
}

/// Turn each selected inner edge one step around the two faces beside it: its ends move on to
/// the next corners of those faces (between two triangles, the edge joins the other two
/// corners). The faces keep their corner counts. Edges on a border, edges whose turned version
/// already exists, edges across a UV or colour seam, and edges that share a face with an earlier
/// selected edge are left alone. Returns the mesh and how many edges turned.
pub fn spin_edges(m: &PolyMesh, edges: &[u32]) -> Result<(PolyMesh, usize), OpError> {
    let (pos, mut polys) = polys_of(m);
    let (uvs, cols) = (m.has_uvs(), m.has_colors());
    let mut used: HashSet<u32> = HashSet::new();
    let mut turned = 0;
    for e in clean_selection(edges, m.edge_count()) {
        let Some((f1, f2, c1, c2)) = pair(m, &polys, m.edge_half_edge(e)) else { continue };
        if used.contains(&f1) || used.contains(&f2) {
            continue;
        }
        // `a` from the second face leaves along a–q1, `b` from the first along b–p1.
        let (Some(a), Some(b), Some(p1), Some(q1)) = (c2.get(1), c1.get(1), c1.get(2), c2.get(2)) else { continue };
        if p1.v == q1.v || m.find_edge(p1.v, q1.v).is_some() {
            continue;
        }
        // Around the joined outline a, q1 .. qm, b, p1 .. pk the new edge runs from q1 to p1.
        let mut fa: Vec<Corner> = c2.get(2..).map(<[Corner]>::to_vec).unwrap_or_default();
        fa.extend([*b, p1.plain()]);
        let mut fb: Vec<Corner> = c1.get(2..).map(<[Corner]>::to_vec).unwrap_or_default();
        fb.extend([*a, q1.plain()]);
        let (patch1, patch2) = ((m.patch(f1), m.material(f1)), (m.patch(f2), m.material(f2)));
        if let Some(slot) = polys.get_mut(f1 as usize) {
            *slot = polygon(&fb, patch1, uvs, cols);
        }
        if let Some(slot) = polys.get_mut(f2 as usize) {
            *slot = polygon(&fa, patch2, uvs, cols);
        }
        used.extend([f1, f2]);
        turned += 1;
    }
    if turned == 0 {
        return Ok((m.clone(), 0));
    }
    Ok((rebuild(pos, polys)?, turned))
}

/// Join pairs of neighbouring triangles into quads where the pair is nearly flat (the normals
/// differ by at most `max_angle` degrees) and the quad is convex. The flattest, squarest pairs
/// join first; each triangle joins at most once. Triangles in different patches, or across a UV
/// or colour seam, stay apart. Only triangles in `faces` take part (every triangle when it is
/// empty). Returns the mesh and how many quads were made.
pub fn quadrangulate(m: &PolyMesh, faces: &[u32], max_angle: f32) -> Result<(PolyMesh, usize), OpError> {
    let limit = if max_angle.is_finite() { max_angle.clamp(0.0, 180.0) } else { 40.0 };
    let cos_limit = limit.to_radians().cos() - 1e-6;
    let only: Option<HashSet<u32>> = (!faces.is_empty()).then(|| clean_selection(faces, m.face_count()).into_iter().collect());
    let allowed = |f: u32| m.face_len(f) == 3 && only.as_ref().is_none_or(|s| s.contains(&f));
    let (pos, polys) = polys_of(m);
    // (score, edge): lower scores join first.
    let mut candidates: Vec<(f32, u32)> = Vec::new();
    for e in 0..m.edge_count() as u32 {
        let h = m.edge_half_edge(e);
        let Some((f1, f2, c1, c2)) = pair(m, &polys, h) else { continue };
        if !allowed(f1) || !allowed(f2) || m.patch(f1) != m.patch(f2) {
            continue;
        }
        let (n1, n2) = (m.face_normal(f1), m.face_normal(f2));
        let cos = n1.dot(n2);
        if cos < cos_limit {
            continue;
        }
        let (Some(a), Some(b), Some(p), Some(q)) = (c1.first(), c1.get(1), c1.get(2), c2.get(2)) else { continue };
        let [pa, pb, pp, pq] = [a.v, b.v, p.v, q.v].map(|v| m.position(v));
        // Convex: a and b on opposite sides of p–q, and p and q on opposite sides of a–b.
        let n = (n1 + n2).normalize_or_zero();
        let side = |o: Vec3, d: Vec3, x: Vec3| d.cross(x - o).dot(n);
        let convex = side(pp, pq - pp, pa) * side(pp, pq - pp, pb) < 0.0 && side(pa, pb - pa, pp) * side(pa, pb - pa, pq) < 0.0;
        if !convex {
            continue;
        }
        let quad = [pa, pq, pb, pp];
        let mut skew = 0.0f32;
        for i in 0..4 {
            let (Some(&prev), Some(&cur), Some(&next)) = (quad.get((i + 3) % 4), quad.get(i), quad.get((i + 1) % 4)) else { continue };
            skew += (prev - cur).normalize_or_zero().dot((next - cur).normalize_or_zero()).abs();
        }
        candidates.push(((1.0 - cos) + skew * 0.25, e));
    }
    candidates.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let mut gone: HashSet<u32> = HashSet::new();
    let mut quads: Vec<Polygon> = Vec::new();
    let (uvs, cols) = (m.has_uvs(), m.has_colors());
    for (_, e) in candidates {
        let Some((f1, f2, c1, c2)) = pair(m, &polys, m.edge_half_edge(e)) else { continue };
        if gone.contains(&f1) || gone.contains(&f2) {
            continue;
        }
        // Each corner from the triangle whose edge it leaves along: a–q and q–b in the second,
        // b–p and p–a in the first.
        let (Some(a), Some(b), Some(p), Some(q)) = (c2.get(1), c1.get(1), c1.get(2), c2.get(2)) else { continue };
        quads.push(polygon(&[*a, *q, *b, *p], (m.patch(f1), m.material(f1)), uvs, cols));
        gone.extend([f1, f2]);
    }
    let made = quads.len();
    if made == 0 {
        return Ok((m.clone(), 0));
    }
    let mut out: Vec<Polygon> = polys.into_iter().enumerate().filter(|(f, _)| !gone.contains(&(*f as u32))).map(|(_, p)| p).collect();
    out.extend(quads);
    Ok((rebuild(pos, out)?, made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};

    fn cube(segments: u32) -> PolyMesh {
        Primitive::Cube { size: Vec3::ONE, segments }.build().unwrap()
    }

    #[test]
    fn edge_tags_stay_on_the_edges_that_remain_borders_included() {
        use crate::testutil::{tag_all, tags_kept};
        let plane = tag_all(Primitive::Plane { width: 2.0, depth: 2.0, segments: 3 }.build().unwrap());
        let all = plane.edge_count();
        // Poke: every edge, borders too, keeps its tag; the spokes are new and plain.
        let poked = poke(&plane, &[], 0.0).unwrap();
        assert_eq!(tags_kept(&plane, &poked), (all, all, 0), "poke");
        // Spin an inner edge beside the border: the others keep their tags, the turned one is plain.
        let inner = (0..all as u32)
            .find(|e| {
                let (a, b) = plane.edge_vertices(*e);
                !plane.is_boundary_edge(*e) && (plane.is_boundary_vertex(a) || plane.is_boundary_vertex(b))
            })
            .unwrap();
        let (spun, n) = spin_edges(&plane, &[inner]).unwrap();
        assert_eq!(n, 1);
        assert_eq!(tags_kept(&plane, &spun), (all - 1, all - 1, 0), "spin");
        // Triangulated and joined back into quads: the grid's edges come back with their tags.
        let tris = crate::edit::triangulate(&plane).unwrap();
        let (found, kept, _) = tags_kept(&plane, &tris);
        assert_eq!((found, kept), (all, all), "triangulate");
        let (quads, made) = quadrangulate(&tris, &[], 40.0).unwrap();
        assert!(made > 0);
        let (found, kept, _) = tags_kept(&plane, &quads);
        assert!(found > 0 && kept == found, "quadrangulate: {kept} of {found}");
        // Collapse an edge: the edges whose ends stay put keep their tags.
        let collapsed = collapse(&plane, Elements::Edges, &[inner]).unwrap();
        let (found, kept, _) = tags_kept(&plane, &collapsed);
        assert!(found > 0 && kept == found, "collapse: {kept} of {found}");
    }

    #[test]
    fn collapsing_an_edge_merges_its_ends_and_keeps_the_cube_closed() {
        let m = cube(1);
        let out = collapse(&m, Elements::Edges, &[0]).unwrap();
        out.validate().unwrap();
        assert_eq!(out.vertex_count(), 7);
        assert!(closed(&out));
        assert_eq!(euler(&out), 2);
        assert_eq!((0..out.face_count() as u32).filter(|f| out.face_len(*f) == 3).count(), 2, "the two quads beside the edge are triangles");
    }

    #[test]
    fn collapsing_a_face_leaves_a_point_where_it_was() {
        let m = cube(1);
        let c = m.face_center(0);
        let out = collapse(&m, Elements::Faces, &[0]).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), 5, "the face is gone, its four neighbours are triangles");
        assert_eq!(out.vertex_count(), 5);
        assert!(out.positions().iter().any(|p| p.distance(c) < 1e-5));
        assert!(closed(&out));
    }

    #[test]
    fn separate_runs_collapse_to_separate_points_and_lone_vertices_stay() {
        let m = cube(4);
        let far = |e: u32| m.edge_vertices(e);
        let (e1, e2) = (0u32, (m.edge_count() - 1) as u32);
        let (a, b) = (far(e1), far(e2));
        assert!(a.0 != b.0 && a.0 != b.1 && a.1 != b.0 && a.1 != b.1);
        let out = collapse(&m, Elements::Edges, &[e1, e2]).unwrap();
        assert_eq!(out.vertex_count(), m.vertex_count() - 2);
        // Two selected vertices with no edge between them: nothing collapses.
        let (v0, vn) = (0u32, (m.vertex_count() - 1) as u32);
        assert!(m.find_edge(v0, vn).is_none());
        assert_eq!(collapse(&m, Elements::Vertices, &[v0, vn]).unwrap(), m);
        assert_eq!(collapse(&m, Elements::Faces, &[]).unwrap(), m);
        assert_eq!(collapse(&m, Elements::Faces, &[u32::MAX]).unwrap(), m);
    }

    #[test]
    fn poking_a_cube_face_makes_a_fan_with_the_centre_raised() {
        let m = cube(1);
        let out = poke(&m, &[0], 0.5).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), 9);
        assert_eq!(out.vertex_count(), 9);
        assert!(closed(&out));
        assert!(out.has_uvs());
        let raised = m.face_center(0) + m.face_normal(0) * 0.5;
        assert!(out.positions().iter().any(|p| p.distance(raised) < 1e-5));
        assert_eq!(poke(&m, &[], 0.0).unwrap().face_count(), 24, "everything poked: 6 × 4 triangles");
    }

    #[test]
    fn the_poke_estimate_is_the_result_size_so_the_cap_is_checked_first() {
        let m = cube(6);
        for sel in [vec![], vec![0, 3, 7], vec![u32::MAX, 2]] {
            assert_eq!(poke(&m, &sel, 0.1).unwrap().face_count(), poke_face_count(&m, &sel), "{sel:?}");
        }
    }

    #[test]
    fn spinning_the_diagonal_of_two_triangles_joins_the_other_corners() {
        let pos = vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0), Vec3::Y];
        let m = PolyMesh::from_faces(pos, &[vec![0, 1, 2], vec![0, 2, 3]]).unwrap();
        let diag = m.find_edge(0, 2).unwrap();
        let (out, n) = spin_edges(&m, &[diag]).unwrap();
        assert_eq!(n, 1);
        out.validate().unwrap();
        assert!(out.find_edge(0, 2).is_none());
        assert!(out.find_edge(1, 3).is_some());
        assert_eq!(out.face_count(), 2);
        // Turning again brings the first diagonal back.
        let (back, _) = spin_edges(&out, &[out.find_edge(1, 3).unwrap()]).unwrap();
        assert!(back.find_edge(0, 2).is_some());
        // A border edge does not turn.
        assert_eq!(spin_edges(&m, &[m.find_edge(0, 1).unwrap()]).unwrap().1, 0);
    }

    #[test]
    fn spinning_between_quads_keeps_corner_counts_and_the_shell_closed() {
        let m = cube(2);
        // An edge inside one side of the cube (the faces beside it face the same way).
        let inner = (0..m.edge_count() as u32)
            .find(|e| {
                let h = m.edge_half_edge(*e);
                m.face_normal(m.face_of(h)).dot(m.face_normal(m.face_of(m.twin(h)))) > 0.99
            })
            .unwrap();
        let (out, n) = spin_edges(&m, &[inner]).unwrap();
        assert_eq!(n, 1);
        out.validate().unwrap();
        assert!(closed(&out));
        assert_eq!(out.face_count(), m.face_count());
        assert!((0..out.face_count() as u32).all(|f| out.face_len(f) == 4));
        assert_eq!(euler(&out), 2);
    }

    #[test]
    fn a_triangulated_cube_goes_back_to_quads() {
        let m = crate::edit::triangulate(&cube(1)).unwrap();
        assert_eq!(m.face_count(), 12);
        let (out, made) = quadrangulate(&m, &[], 10.0).unwrap();
        out.validate().unwrap();
        assert_eq!(made, 6);
        assert_eq!(out.face_count(), 6);
        assert!((0..6).all(|f| out.face_len(f) == 4));
        assert!(closed(&out));
        assert!(out.has_uvs());
    }

    #[test]
    fn quadrangulate_keeps_patches_apart_and_respects_the_face_list() {
        let m = crate::edit::triangulate(&cube(1)).unwrap();
        let (out, made) = quadrangulate(&m, &[0, 1], 10.0).unwrap();
        assert_eq!(made, 1, "only the two triangles of one cube face may join");
        assert_eq!(out.face_count(), 11);
        let mut split = m.clone();
        split.set_patches(&(0..12).collect::<Vec<u32>>()).unwrap();
        assert_eq!(quadrangulate(&split, &[], 10.0).unwrap().1, 0, "every triangle in its own patch");
        assert_eq!(quadrangulate(&m, &[], f32::NAN).unwrap().1, 6, "a bad angle falls back to the default");
        assert_eq!(quadrangulate(&cube(1), &[], 10.0).unwrap().1, 0, "quads are left alone");
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(48))]
        #[test]
        fn random_polygon_edits_stay_valid(kind in 0usize..7, ops in proptest::collection::vec((0u8..6, 0u32..500, -1.0f32..1.0), 1..6)) {
            let mut p = Primitive::default_of(crate::primitives::KINDS[kind]).unwrap();
            if let Primitive::Sphere { segments, rings, .. } = &mut p { *segments = 8; *rings = 5; }
            let mut m = p.build().unwrap();
            for (op, i, x) in ops {
                let f = i % m.face_count().max(1) as u32;
                let e = i % m.edge_count().max(1) as u32;
                let v = i % m.vertex_count().max(1) as u32;
                let r = match op {
                    0 => collapse(&m, Elements::Edges, &[e]),
                    1 => collapse(&m, Elements::Faces, &[f, f + 1]),
                    2 => collapse(&m, Elements::Vertices, &[v, v + 1, v + 2]),
                    3 => poke(&m, &[f], x),
                    4 => spin_edges(&m, &[e, e + 1, e + 7]).map(|(o, _)| o),
                    _ => quadrangulate(&m, &[], x.abs() * 90.0).map(|(o, _)| o),
                };
                if let Ok(next) = r {
                    next.validate().unwrap();
                    m = next;
                }
                if m.face_count() == 0 { break; }
            }
        }
    }
}
