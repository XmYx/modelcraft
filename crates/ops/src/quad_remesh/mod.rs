//! Quad remesh: rebuild a surface as quads whose edges follow its shape, its sharp creases, its
//! borders and the guide edges the user picks.
//!
//! The steps, each bounded:
//!
//! 1. **Samples.** The input is triangulated and its long edges are split until no edge is longer
//!    than a third of the target edge length, so there are several samples per output quad.
//!    Creases (edges bending more than the crease angle, or marked hard), borders and guide
//!    edges are carried through the splits as constraints.
//! 2. **Fields** ([`field`]): a smooth cross field of directions and a lattice of points that
//!    follows it, solved on a hierarchy of coarser graphs first.
//! 3. **Extraction** ([`extract`]): samples on the same lattice point become one vertex,
//!    neighbouring lattice points become edges, and the faces of that graph are traced.
//! 4. **Finish:** vertices are pulled back onto the input surface and relaxed, holes left by
//!    the extraction on a closed input are filled, and with X symmetry the half that was
//!    remeshed is mirrored and welded along X = 0.
//!
//! The result is quad-dominant: lattice singularities (where the cross field turns around a
//! point, eight on a sphere) give a few triangles and pentagons. [`QuadReport`] says how many.

mod extract;
mod field;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::bvh::TriBvh;
use crate::{MAX_RESULT_FACES, OpError, PolyMesh, Polygon};
use field::Con;

/// Most input triangles one remesh takes.
pub const MAX_INPUT_TRIANGLES: usize = 4_000_000;
/// Most faces one remesh may aim for (larger targets are clamped to it). The remesh runs in one
/// go and every face costs samples, time and memory; targets this large are already sampled
/// more coarsely so the samples fit their limit.
pub const MAX_TARGET_FACES: u32 = 50_000;
/// Fewest faces one remesh may aim for.
pub const MIN_TARGET_FACES: u32 = 6;
/// Most sample triangles after splitting long edges.
const MAX_SAMPLE_TRIANGLES: usize = 8_000_000;
/// Rounds of edge splitting.
const MAX_SPLIT_ROUNDS: usize = 24;
/// Samples per edge length.
const SAMPLES_PER_EDGE: f32 = 3.0;
/// Most squares of the sample length that fit the surface: [`sample_length`] samples more
/// coarsely beyond it, so the splitting stays well under [`MAX_SAMPLE_TRIANGLES`].
const SAMPLE_AREA_BUDGET: f64 = 250_000.0;
/// Times the sample length grows when the splitting still runs over its limit.
const COARSER_TRIES: usize = 3;
/// Relaxation sweeps of the result.
const RELAX_SWEEPS: usize = 3;

fn default_crease() -> f32 {
    35.0
}

/// What a quad remesh aims for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuadRemeshOptions {
    /// Faces to aim for; 0 uses `edge_length` instead.
    #[serde(default)]
    pub target_faces: u32,
    /// Edge length to aim for, in object units (used when `target_faces` is 0).
    #[serde(default)]
    pub edge_length: f32,
    /// Edges bending more than this (degrees) are kept as edge loops; 180 turns it off.
    #[serde(default = "default_crease")]
    pub crease_angle: f32,
    /// Edges of the input that edge loops of the result follow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<u32>,
    /// Make the result mirror-symmetric across X = 0.
    #[serde(default)]
    pub symmetry_x: bool,
}

impl Default for QuadRemeshOptions {
    fn default() -> Self {
        QuadRemeshOptions { target_faces: 2000, edge_length: 0.0, crease_angle: default_crease(), guides: Vec::new(), symmetry_x: false }
    }
}

/// What a quad remesh made.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuadReport {
    pub faces: usize,
    pub quads: usize,
    pub triangles: usize,
    /// Faces with five or more corners.
    pub others: usize,
    /// Share of the inner vertices with four edges (0..1).
    pub valence4: f32,
    /// The edge length the lattice used.
    pub edge_length: f32,
    /// Holes the extraction left on a closed input, filled afterwards.
    pub filled: usize,
}

impl QuadReport {
    /// Share of the faces that are quads, in percent.
    pub fn quad_percent(&self) -> f32 {
        if self.faces == 0 { 0.0 } else { self.quads as f32 * 100.0 / self.faces as f32 }
    }
}

fn invalid(s: &str) -> OpError {
    OpError::Invalid(s.into())
}

/// Rebuild `m` as quads. See the module documentation.
pub fn quad_remesh(m: &PolyMesh, opts: &QuadRemeshOptions) -> Result<(PolyMesh, QuadReport), OpError> {
    if m.face_count() == 0 {
        return Err(invalid("there is nothing to remesh"));
    }
    let tri_count = m.triangle_count();
    if tri_count > MAX_INPUT_TRIANGLES {
        return Err(OpError::Invalid(format!("the object has {tri_count} triangles; quad remesh takes at most {MAX_INPUT_TRIANGLES}: decimate it first")));
    }
    if m.positions().iter().any(|p| !p.is_finite()) {
        return Err(invalid("the object has a point that is not a number"));
    }
    let crease = if opts.crease_angle.is_finite() { opts.crease_angle.clamp(0.0, 180.0) } else { default_crease() };
    // Guide edges as segments, so they still match after the symmetry cut renumbers vertices.
    let mut guides: Vec<(Vec3, Vec3)> = Vec::new();
    let mut seen = HashSet::new();
    for e in &opts.guides {
        if (*e as usize) < m.edge_count() && seen.insert(*e) {
            let (a, b) = m.edge_vertices(*e);
            guides.push((m.position(a), m.position(b)));
        }
    }
    let closed = (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e));
    let src = if opts.symmetry_x {
        let (lo, hi) = m.bounds();
        if !(lo.x < 0.0 && hi.x > 0.0) {
            return Err(invalid("X symmetry needs an object that crosses the X = 0 plane"));
        }
        let mirrored: Vec<(Vec3, Vec3)> = guides.iter().map(|(a, b)| (*a * Vec3::new(-1.0, 1.0, 1.0), *b * Vec3::new(-1.0, 1.0, 1.0))).collect();
        guides.extend(mirrored);
        crate::trim::trim_plane(m, Vec3::ZERO, Vec3::NEG_X, false)?
    } else {
        m.clone()
    };
    let (tris, _) = src.triangulate();
    let pos = src.positions().to_vec();
    let area: f64 = tris.iter().map(|t| tri_area(&pos, t) as f64).sum();
    if !(area.is_finite() && area > 0.0) {
        return Err(invalid("the object has no area to remesh"));
    }
    let half = if opts.symmetry_x { 2.0 } else { 1.0 };
    let h = if opts.target_faces > 0 {
        edge_for_target(area, opts.target_faces, half)
    } else {
        let h = opts.edge_length;
        if !(h.is_finite() && h > 0.0) {
            return Err(invalid("the edge length must be a positive number (or aim for a face count)"));
        }
        h
    };
    let expected = area / (h as f64 * h as f64) * half;
    if expected > MAX_TARGET_FACES as f64 * 1.5 || !(h.is_finite() && h > 0.0) {
        return Err(OpError::Invalid(format!("the edge length is too small for this object: it would make more than {MAX_TARGET_FACES} faces")));
    }
    if expected < MIN_TARGET_FACES as f64 * 0.5 {
        return Err(invalid("the edge length is too large for this object: aim for more faces"));
    }

    // 1. Samples and their constraints. A surface that still splits into too many samples is
    // sampled more coarsely rather than refused.
    let constrained = constrained_edges(&src, crease, &guides);
    let mut len = sample_length(area, h);
    let mut tries = 0;
    let (spos, stris, scon) = loop {
        match split_long(pos.clone(), tris.clone(), constrained.clone(), len) {
            Ok(s) => break s,
            Err(SplitError::TooMany) if tries < COARSER_TRIES => {
                tries += 1;
                len *= 1.5;
            }
            Err(SplitError::TooMany) => {
                return Err(invalid("the object needs too many samples for this many faces: aim for fewer faces or decimate it first"));
            }
        }
    };
    let graph = sample_graph(spos, &stris, &scon);

    // 2. Fields.
    let hier = field::Hierarchy::new(graph);
    let o = field::orientation(&hier);
    let p = field::position(&hier, &o, h);

    // 3. Extraction.
    let Some(g0) = hier.levels.first() else { return Err(invalid("there is nothing to remesh")) };
    let net = extract::net(g0, &o, &p, h);
    let (net, faces) = extract::faces(&net, h);
    if faces.len() < 3 {
        return Err(invalid("the remesh found no faces: aim for more faces"));
    }

    // 4. Finish.
    let bvh = TriBvh::from_mesh(&src, glam::Mat4::IDENTITY);
    let (mut verts, mut faces, rank) = compact(&net, faces);
    relax(&mut verts, &faces, &rank, &bvh);
    if opts.symmetry_x {
        (verts, faces) = mirror_x(verts, faces, h);
    }
    if faces.len() > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(faces.len()));
    }
    let polys: Vec<Polygon> = faces.into_iter().map(Polygon::new).collect();
    let (mut out, _) = PolyMesh::build(verts, polys)?;
    let mut filled = 0;
    if closed && (0..out.edge_count() as u32).any(|e| out.is_boundary_edge(e)) {
        let (c, done) = crate::holes::close_holes(&out, 0)?;
        out = c;
        filled = done.filled;
    }
    let mut report = report_of(&out);
    report.edge_length = h;
    report.filled = filled;
    Ok((out, report))
}

/// The edge length that gives `target` faces (clamped to the limits) on a surface of `area`,
/// `half` being 2 when only half of it is remeshed.
fn edge_for_target(area: f64, target: u32, half: f64) -> f32 {
    let target = target.clamp(MIN_TARGET_FACES, MAX_TARGET_FACES) as f64 / half;
    (area / target).sqrt() as f32
}

/// The sample length for edges of `h` on a surface of `area`: a third of `h`, or longer when
/// that would put more than [`SAMPLE_AREA_BUDGET`] samples on the surface.
fn sample_length(area: f64, h: f32) -> f32 {
    let fine = h / SAMPLES_PER_EDGE;
    let coarse = (area / SAMPLE_AREA_BUDGET).sqrt() as f32;
    if coarse.is_finite() { fine.max(coarse) } else { fine }
}

/// Why [`split_long`] stopped.
#[derive(Debug, PartialEq)]
enum SplitError {
    /// The samples would pass [`MAX_SAMPLE_TRIANGLES`].
    TooMany,
}

fn tri_area(pos: &[Vec3], t: &[u32; 3]) -> f32 {
    let p = |i: u32| pos.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
}

/// Position key for matching guide segments by their end points.
fn key(p: Vec3) -> [u32; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// The edges of `m` (as sorted vertex pairs) that are borders, creases, hard or guides.
fn constrained_edges(m: &PolyMesh, crease: f32, guides: &[(Vec3, Vec3)]) -> HashSet<(u32, u32)> {
    let guide_keys: HashSet<([u32; 3], [u32; 3])> = guides.iter().flat_map(|(a, b)| [(key(*a), key(*b)), (key(*b), key(*a))]).collect();
    let cos = crease.to_radians().cos();
    let normals: Vec<Vec3> = (0..m.face_count() as u32).map(|f| m.face_normal(f)).collect();
    let mut out = HashSet::new();
    for e in 0..m.edge_count() as u32 {
        let (a, b) = m.edge_vertices(e);
        let mut hold = m.is_boundary_edge(e) || m.edge_hard(e) || guide_keys.contains(&(key(m.position(a)), key(m.position(b))));
        if !hold && crease < 180.0 {
            let h = m.edge_half_edge(e);
            let (f, g) = (m.face_of(h), m.face_of(m.twin(h)));
            if let (Some(nf), Some(ng)) = (normals.get(f as usize), normals.get(g as usize)) {
                hold = nf.dot(*ng) < cos;
            }
        }
        if hold {
            out.insert((a.min(b), a.max(b)));
        }
    }
    out
}

/// Split every edge longer than `len` at its middle until none is left (each triangle is split
/// by a template for its 1, 2 or 3 long edges, so neighbours stay joined). Constrained edges
/// pass their constraint to both halves.
#[allow(clippy::type_complexity)]
fn split_long(
    mut pos: Vec<Vec3>,
    mut tris: Vec<[u32; 3]>,
    mut con: HashSet<(u32, u32)>,
    len: f32,
) -> Result<(Vec<Vec3>, Vec<[u32; 3]>, HashSet<(u32, u32)>), SplitError> {
    let len2 = len * len;
    let sorted = |a: u32, b: u32| (a.min(b), a.max(b));
    let p = |pos: &[Vec3], i: u32| pos.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    for _ in 0..MAX_SPLIT_ROUNDS {
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let e = sorted(a, b);
                if !mid.contains_key(&e) && (p(&pos, a) - p(&pos, b)).length_squared() > len2 {
                    mid.insert(e, pos.len() as u32);
                    pos.push((p(&pos, a) + p(&pos, b)) * 0.5);
                }
            }
        }
        if mid.is_empty() {
            return Ok((pos, tris, con));
        }
        if pos.len() > MAX_SAMPLE_TRIANGLES / 2 || tris.len() > MAX_SAMPLE_TRIANGLES / 4 {
            return Err(SplitError::TooMany);
        }
        // Split constraints, in a fixed order.
        let mut split: Vec<((u32, u32), u32)> = mid.iter().map(|(e, m)| (*e, *m)).collect();
        split.sort_unstable();
        for ((a, b), m) in split {
            if con.remove(&(a, b)) {
                con.insert(sorted(a, m));
                con.insert(sorted(m, b));
            }
        }
        let mut next = Vec::with_capacity(tris.len() * 2);
        for t in &tris {
            let m = [0, 1, 2].map(|k| mid.get(&sorted(t[k], t[(k + 1) % 3])).copied());
            match m.iter().filter(|x| x.is_some()).count() {
                0 => next.push(*t),
                3 => {
                    let [Some(ab), Some(bc), Some(ca)] = m else { continue };
                    let [a, b, c] = *t;
                    next.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
                }
                1 => {
                    // Rotate so the long edge is the first.
                    let k = (0..3).find(|k| m[*k].is_some()).unwrap_or(0);
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let Some(ab) = m[k] else { continue };
                    next.extend([[a, ab, c], [ab, b, c]]);
                }
                _ => {
                    // Two long edges: rotate so the short one is the last (c → a).
                    let k = (0..3).find(|k| m[(*k + 2) % 3].is_none()).unwrap_or(0);
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let (Some(ab), Some(bc)) = (m[k], m[(k + 1) % 3]) else { continue };
                    next.extend([[ab, b, bc], [a, ab, bc], [a, bc, c]]);
                }
            }
        }
        tris = next;
    }
    Ok((pos, tris, con))
}

/// The sample graph: normals and areas from the triangles, constraints from the constrained
/// edges at each vertex.
fn sample_graph(pos: Vec<Vec3>, tris: &[[u32; 3]], con_edges: &HashSet<(u32, u32)>) -> field::Graph {
    let n = pos.len();
    let mut normal = vec![Vec3::ZERO; n];
    let mut area = vec![0.0f32; n];
    let mut edges = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        let c = (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);
        for k in 0..3 {
            normal[t[k] as usize] += c;
            area[t[k] as usize] += c.length() / 6.0;
            edges.push((t[k], t[(k + 1) % 3]));
        }
    }
    let normal: Vec<Vec3> = normal.into_iter().map(|v| v.normalize_or(Vec3::Z)).collect();
    // Directions of the constrained edges at each vertex.
    let mut dirs: Vec<Vec<Vec3>> = vec![Vec::new(); n];
    let mut sorted: Vec<&(u32, u32)> = con_edges.iter().collect();
    sorted.sort_unstable();
    for (a, b) in sorted {
        let (a, b) = (*a as usize, *b as usize);
        if a >= n || b >= n {
            continue;
        }
        let d = (pos[b] - pos[a]).normalize_or_zero();
        if d != Vec3::ZERO {
            dirs[a].push(d);
            dirs[b].push(-d);
        }
    }
    let con = (0..n)
        .map(|v| {
            let point = pos[v];
            match dirs[v][..] {
                [] => Con::Free,
                [d] => Con::Line { dir: d, point },
                // Two edges going on in a near-straight line: a line along their mean.
                [d, e] if d.dot(e) < -0.85 => Con::Line { dir: (d - e).normalize_or(d), point },
                [d, ..] => Con::Corner { dir: d, point },
            }
        })
        .collect();
    field::Graph::new(pos, normal, area, con, &edges)
}

/// Keep only the vertices the faces use, renumbered; returns positions, faces and constraint ranks.
fn compact(net: &extract::Net, faces: Vec<Vec<u32>>) -> (Vec<Vec3>, Vec<Vec<u32>>, Vec<u8>) {
    let mut id = vec![u32::MAX; net.pos.len()];
    let (mut pos, mut rank) = (Vec::new(), Vec::new());
    let faces = faces
        .into_iter()
        .map(|f| {
            f.into_iter()
                .map(|v| {
                    let s = &mut id[v as usize];
                    if *s == u32::MAX {
                        *s = pos.len() as u32;
                        pos.push(net.pos[v as usize]);
                        rank.push(net.rank[v as usize]);
                    }
                    *s
                })
                .collect()
        })
        .collect();
    (pos, faces, rank)
}

/// Pull the vertices onto the surface, then even them out: a free vertex moves to the middle of
/// its neighbours and back onto the surface. Constrained vertices stay on their creases.
fn relax(pos: &mut [Vec3], faces: &[Vec<u32>], rank: &[u8], bvh: &TriBvh) {
    let n = pos.len();
    let mut nb: Vec<Vec<u32>> = vec![Vec::new(); n];
    for f in faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            nb[*v as usize].push(w);
            nb[w as usize].push(*v);
        }
    }
    for l in &mut nb {
        l.sort_unstable();
        l.dedup();
    }
    let onto = |p: Vec3| bvh.closest(p).map_or(p, |hit| hit.point);
    for p in pos.iter_mut() {
        *p = onto(*p);
    }
    for _ in 0..RELAX_SWEEPS {
        for v in 0..n {
            if rank[v] > 0 || nb[v].is_empty() {
                continue;
            }
            let c = nb[v].iter().map(|w| pos[*w as usize]).sum::<Vec3>() / nb[v].len() as f32;
            pos[v] = onto(pos[v] * 0.5 + c * 0.5);
        }
    }
}

/// Mirror a half result (on x ≥ 0) across X = 0, sharing the border vertices on the plane.
fn mirror_x(mut pos: Vec<Vec3>, faces: Vec<Vec<u32>>, h: f32) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    // Border edges: used by one face only.
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for f in &faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            *count.entry((*v.min(&w), *v.max(&w))).or_default() += 1;
        }
    }
    let mut seam = vec![false; pos.len()];
    for f in &faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            if count.get(&(*v.min(&w), *v.max(&w))) == Some(&1) {
                for u in [*v, w] {
                    if pos[u as usize].x.abs() < 0.3 * h {
                        seam[u as usize] = true;
                    }
                }
            }
        }
    }
    let n = pos.len();
    let mut twin = vec![0u32; n];
    for v in 0..n {
        if seam[v] {
            pos[v].x = 0.0;
            twin[v] = v as u32;
        } else {
            pos[v].x = pos[v].x.max(0.0);
            twin[v] = pos.len() as u32;
            let q = pos[v];
            pos.push(Vec3::new(-q.x, q.y, q.z));
        }
    }
    let mut out = faces.clone();
    out.extend(faces.into_iter().map(|f| f.into_iter().rev().map(|v| twin[v as usize]).collect()));
    (pos, out)
}

/// Count the faces by corners and the inner vertices with four edges.
pub fn report_of(m: &PolyMesh) -> QuadReport {
    let mut r = QuadReport { faces: m.face_count(), ..QuadReport::default() };
    for f in 0..m.face_count() as u32 {
        match m.face_len(f) {
            3 => r.triangles += 1,
            4 => r.quads += 1,
            _ => r.others += 1,
        }
    }
    let (mut inner, mut four) = (0usize, 0usize);
    for v in 0..m.vertex_count() as u32 {
        if m.is_boundary_vertex(v) {
            continue;
        }
        inner += 1;
        if m.vertex_neighbors(v).count() == 4 {
            four += 1;
        }
    }
    r.valence4 = if inner == 0 { 0.0 } else { four as f32 / inner as f32 };
    r
}
