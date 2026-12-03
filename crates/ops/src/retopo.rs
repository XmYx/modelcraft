//! Manual retopology: a new low-poly mesh drawn on top of a reference surface.
//!
//! Every new or moved point goes onto the reference: to the closest point of its surface (found
//! through a [`TriBvh`]), lifted by a small offset along the surface normal so the new mesh draws
//! above it. Faces are triangles or quads, made from placed points and existing vertices
//! ([`face`]) or by pulling border edges outwards into a strip of quads ([`extend`]); [`relax`]
//! evens the points out while keeping them on the surface. With symmetry, everything is mirrored
//! across the X = 0 plane and points near it stay on it.
//!
//! The functions here resolve what is drawn into plain geometry: the build-history step
//! [`add_faces`] only adds the faces it is given, and moved points are stored as positions, so
//! replaying the history never needs the reference again. Our own design; the closest-point
//! search is the BVH in [`crate::bvh`], the smoothing a uniform Laplacian.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec2, Vec3};
use modelcraft_mesh::NONE;
use serde::{Deserialize, Serialize};

use crate::bvh::TriBvh;
use crate::edit::polys_of;
use crate::{OpError, OpResult, PolyMesh, Polygon, rebuild};

/// Retopology faces have three or four corners.
pub const MAX_FACE_CORNERS: usize = 4;
/// Most faces one step adds (a strip along a long border, with its mirror).
pub const MAX_STEP_FACES: usize = 20_000;
/// Most smoothing passes of one relax.
pub const MAX_RELAX_ITERATIONS: u32 = 200;
/// The default lift above the surface, as a fraction of the reference's size (its box diagonal).
pub const DEFAULT_OFFSET_RATIO: f32 = 0.002;
/// The largest lift, as a fraction of the reference's size.
pub const MAX_OFFSET_RATIO: f32 = 0.1;
/// Points this close to X = 0 (a fraction of the reference's size) sit on the mirror plane.
pub const AXIS_RATIO: f32 = 0.005;

fn invalid<T>(why: impl Into<String>) -> Result<T, OpError> {
    Err(OpError::Invalid(why.into()))
}

/// One corner of a drawn face: an existing vertex of the retopology mesh or a point.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Corner {
    Vertex { v: u32 },
    Point { p: Vec3 },
}

/// The reference surface, in the retopology mesh's own space.
#[derive(Clone, Debug)]
pub struct Surface {
    bvh: TriBvh,
    offset: f32,
    size: f32,
}

impl Surface {
    /// The surface of `reference` after moving its points by `to`, with points lifted by
    /// `offset` (a small fraction of its size when `None`).
    pub fn new(reference: &PolyMesh, to: Mat4, offset: Option<f32>) -> Result<Surface, OpError> {
        if !to.is_finite() {
            return invalid("the reference cannot be placed in the retopology mesh's space (a zero scale)");
        }
        let bvh = TriBvh::from_mesh(reference, to);
        let Some((lo, hi)) = bvh.bounds() else {
            return invalid("the reference has no faces to draw on");
        };
        let size = (hi - lo).length();
        if !(size.is_finite() && size > 0.0) {
            return invalid("the reference has no size");
        }
        let offset = match offset {
            None => size * DEFAULT_OFFSET_RATIO,
            Some(o) if o.is_finite() => o.clamp(0.0, size * MAX_OFFSET_RATIO),
            Some(_) => return invalid("the offset is not a number"),
        };
        Ok(Surface { bvh, offset, size })
    }

    /// The lift above the surface.
    pub fn offset(&self) -> f32 {
        self.offset
    }

    /// The reference's size (its box diagonal).
    pub fn size(&self) -> f32 {
        self.size
    }

    /// Points nearer to X = 0 than this sit on the mirror plane.
    pub fn axis_tolerance(&self) -> f32 {
        self.size * AXIS_RATIO
    }

    /// The closest point of the surface to `p`, lifted by the offset; `None` for a point that is
    /// not a number.
    pub fn project(&self, p: Vec3) -> Option<Vec3> {
        let h = self.bvh.closest(p)?;
        Some(h.point + self.bvh.normal(h.tri) * self.offset)
    }

    /// The surface normal nearest to `p`.
    pub fn normal_near(&self, p: Vec3) -> Option<Vec3> {
        let h = self.bvh.closest(p)?;
        Some(self.bvh.normal(h.tri)).filter(|n| *n != Vec3::ZERO)
    }

    /// How far `p` is from the surface itself (not the lifted one).
    pub fn distance(&self, p: Vec3) -> Option<f32> {
        self.bvh.closest(p).map(|h| h.distance)
    }

    /// Where the ray from `o` along `d` first meets the surface, lifted by the offset.
    pub fn ray(&self, o: Vec3, d: Vec3) -> Option<Vec3> {
        let (t, tri) = self.bvh.ray(o, d, f32::MAX)?;
        Some(o + d * t + self.bvh.normal(tri) * self.offset)
    }

    /// `p` projected; with symmetry a point near the mirror plane lands on it.
    fn place(&self, p: Vec3, symmetry: bool) -> Result<Vec3, OpError> {
        if !p.is_finite() {
            return invalid("a point is not a number");
        }
        let mut q = self.project(p).ok_or_else(|| OpError::Invalid("a point could not be placed on the reference".into()))?;
        if symmetry && q.x.abs() <= self.axis_tolerance() {
            q.x = 0.0;
        }
        Ok(q)
    }
}

fn mirror(p: Vec3) -> Vec3 {
    Vec3::new(-p.x, p.y, p.z)
}

/// The corner of the retopology mesh under `p`: a vertex within `reach`, else a point on an edge
/// within `reach`, else `p` itself. (Snapping to the mesh being drawn.)
pub fn snap(m: &PolyMesh, p: Vec3, reach: f32) -> Corner {
    if !p.is_finite() || !(reach.is_finite() && reach > 0.0) {
        return Corner::Point { p };
    }
    let mut best: Option<(f32, u32)> = None;
    for v in 0..m.vertex_count() as u32 {
        let d = m.position(v).distance(p);
        if d <= reach && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, v));
        }
    }
    if let Some((_, v)) = best {
        return Corner::Vertex { v };
    }
    let mut best: Option<(f32, Vec3)> = None;
    for e in 0..m.edge_count() as u32 {
        let (a, b) = m.edge_vertices(e);
        let (pa, pb) = (m.position(a), m.position(b));
        let ab = pb - pa;
        let len2 = ab.length_squared();
        if len2 <= 0.0 {
            continue;
        }
        let t = ((p - pa).dot(ab) / len2).clamp(0.0, 1.0);
        let q = pa + ab * t;
        let d = q.distance(p);
        if d <= reach && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, q));
        }
    }
    match best {
        Some((_, q)) => Corner::Point { p: q },
        None => Corner::Point { p },
    }
}

/// The position of a corner on mesh `m`.
fn corner_pos(m: &PolyMesh, c: &Corner) -> Result<Vec3, OpError> {
    match *c {
        Corner::Vertex { v } if (v as usize) < m.vertex_count() => Ok(m.position(v)),
        Corner::Vertex { v } => invalid(format!("vertex {v} no longer exists (the mesh has {})", m.vertex_count())),
        Corner::Point { p } if p.is_finite() => Ok(p),
        Corner::Point { .. } => invalid("a point is not a number"),
    }
}

/// The sum of the corners' cross products (twice the area, along the normal).
fn area_normal(ps: &[Vec3]) -> Vec3 {
    let n = ps.len();
    (0..n).map(|i| ps[i].cross(ps[(i + 1) % n])).sum()
}

/// Refuse a face with corners on one spot, on a line, or crossing over each other.
fn check_shape(ps: &[Vec3], size: f32) -> Result<(), OpError> {
    let n = ps.len();
    if !(3..=MAX_FACE_CORNERS).contains(&n) {
        return invalid(format!("a face needs three or four corners, not {n}"));
    }
    let tiny = size * 1e-5;
    for i in 0..n {
        for j in i + 1..n {
            if ps[i].distance(ps[j]) <= tiny {
                return invalid("two corners are on the same spot");
            }
        }
    }
    let an = area_normal(ps);
    let perimeter: f32 = (0..n).map(|i| ps[i].distance(ps[(i + 1) % n])).sum();
    let area = an.length();
    if area.is_nan() || area <= perimeter * perimeter * 1e-4 {
        return invalid("the corners lie on a line: the face would have no area");
    }
    // A quad whose corners were placed out of order crosses over itself: two corners turn the
    // wrong way round (a concave quad has only one).
    let wrong = (0..n)
        .filter(|&i| {
            let (a, b, c) = (ps[(i + n - 1) % n], ps[i], ps[(i + 1) % n]);
            (b - a).cross(c - b).dot(an) < 0.0
        })
        .count();
    if wrong >= 2 {
        return invalid("the face crosses over itself: place the corners in order around it");
    }
    Ok(())
}

/// The half-edge from `a` to `b` that has a face, if any.
fn used_half_edge(m: &PolyMesh, a: u32, b: u32) -> Option<bool> {
    let e = m.find_edge(a, b)?;
    let h = m.edge_half_edge(e);
    let t = m.twin(h);
    let (fwd, back) = if m.origin(h) == a { (h, t) } else { (t, h) };
    // Some(true): a→b is taken; Some(false): only b→a is.
    if m.face_of(fwd) != NONE {
        if m.face_of(back) != NONE {
            return None;
        }
        Some(true)
    } else {
        Some(false)
    }
}

/// Orient one face: along an existing border edge it runs against that edge's face, otherwise it
/// faces out of the surface. An edge that already has two faces refuses it.
fn orient(m: &PolyMesh, s: &Surface, corners: &mut [Corner], ps: &mut [Vec3]) -> Result<(), OpError> {
    let n = corners.len();
    let mut reverse: Option<bool> = None;
    for i in 0..n {
        if let (Corner::Vertex { v: a }, Corner::Vertex { v: b }) = (corners[i], corners[(i + 1) % n])
            && m.find_edge(a, b).is_some()
        {
            match used_half_edge(m, a, b) {
                None => return invalid(format!("the edge between vertices {a} and {b} already has two faces")),
                Some(taken) => {
                    if reverse.is_some_and(|r| r != taken) {
                        return invalid("the face would join its neighbours facing two ways");
                    }
                    reverse = Some(taken);
                }
            }
        }
    }
    let reverse = match reverse {
        Some(r) => r,
        None => {
            let centre = ps.iter().copied().sum::<Vec3>() / n as f32;
            s.normal_near(centre).is_some_and(|sn| area_normal(ps).dot(sn) < 0.0)
        }
    };
    if reverse {
        corners.reverse();
        ps.reverse();
    }
    Ok(())
}

/// The mirror image of a face across X = 0 (turned round so it faces the same way), or `None`
/// when the face lies across the plane or on it.
fn mirrored(m: &PolyMesh, s: &Surface, corners: &[Corner], ps: &[Vec3]) -> Option<Vec<Corner>> {
    let tol = s.axis_tolerance();
    let (pos, neg) = (ps.iter().any(|p| p.x > tol), ps.iter().any(|p| p.x < -tol));
    if pos == neg {
        return None;
    }
    let mut out: Vec<Corner> = corners
        .iter()
        .zip(ps)
        .map(|(c, p)| {
            if p.x.abs() <= tol {
                return *c;
            }
            let q = mirror(*p);
            // An existing vertex where the mirror image falls is used, so both sides join up.
            match snap(m, q, tol) {
                Corner::Vertex { v } => Corner::Vertex { v },
                Corner::Point { .. } => Corner::Point { p: q },
            }
        })
        .collect();
    out.reverse();
    Some(out)
}

/// Whether every corner is an existing vertex and a face already has exactly these corners.
fn covers_a_face(m: &PolyMesh, corners: &[Corner]) -> bool {
    let mut vs: Vec<u32> = Vec::with_capacity(corners.len());
    for c in corners {
        match c {
            Corner::Vertex { v } if (*v as usize) < m.vertex_count() => vs.push(*v),
            _ => return false,
        }
    }
    vs.sort_unstable();
    let Some(&first) = vs.first() else { return false };
    m.vertex_faces(first).any(|f| {
        let mut fv: Vec<u32> = m.face_vertices(f).collect();
        fv.sort_unstable();
        fv == vs
    })
}

/// Check and orient a list of faces, adding their mirror images with symmetry.
fn finish(m: &PolyMesh, s: &Surface, faces: Vec<Vec<Corner>>, symmetry: bool) -> Result<Vec<Vec<Corner>>, OpError> {
    let mut out = Vec::with_capacity(faces.len() * 2);
    let mut mirrors = Vec::new();
    for mut f in faces {
        let mut ps = f.iter().map(|c| corner_pos(m, c)).collect::<Result<Vec<_>, _>>()?;
        check_shape(&ps, s.size)?;
        if covers_a_face(m, &f) {
            return invalid("there is a face on these corners already");
        }
        orient(m, s, &mut f, &mut ps)?;
        if symmetry && let Some(g) = mirrored(m, s, &f, &ps) {
            mirrors.push(g);
        }
        out.push(f);
    }
    // A mirror image the drawing already holds (drawn on both sides) is not added twice.
    let key = |f: &Vec<Corner>| {
        let mut k: Vec<String> = f.iter().map(|c| format!("{c:?}")).collect();
        k.sort();
        k
    };
    let have: HashSet<Vec<String>> = out.iter().map(key).collect();
    out.extend(mirrors.into_iter().filter(|g| !have.contains(&key(g))));
    if out.len() > MAX_STEP_FACES {
        return invalid(format!("at most {MAX_STEP_FACES} faces at once"));
    }
    Ok(out)
}

/// One face through the corners (three or four): placed points go onto the surface; with
/// symmetry its mirror image comes too. Returns the faces for [`add_faces`].
pub fn face(m: &PolyMesh, corners: &[Corner], s: &Surface, symmetry: bool) -> Result<Vec<Vec<Corner>>, OpError> {
    if !(3..=MAX_FACE_CORNERS).contains(&corners.len()) {
        return invalid(format!("a face needs three or four corners, not {}", corners.len()));
    }
    let mut seen = HashSet::new();
    let mut placed = Vec::with_capacity(corners.len());
    for c in corners {
        placed.push(match *c {
            Corner::Vertex { v } => {
                corner_pos(m, c)?;
                if !seen.insert(v) {
                    return invalid(format!("vertex {v} is used twice"));
                }
                Corner::Vertex { v }
            }
            Corner::Point { p } => {
                // A point that lands on a vertex already there (the same typed point twice) is it.
                let q = s.place(p, symmetry)?;
                match snap(m, q, s.size * 1e-4) {
                    Corner::Vertex { v } if seen.insert(v) => Corner::Vertex { v },
                    Corner::Vertex { v } => return invalid(format!("vertex {v} is used twice")),
                    Corner::Point { .. } => Corner::Point { p: q },
                }
            }
        });
    }
    finish(m, s, vec![placed], symmetry)
}

/// Pull border edges outwards along the surface: each edge gets a quad, and edges that share a
/// vertex share the new point beside it, so a run of edges becomes a strip. The new points go
/// `distance` out (the edges' mean length when `None`), or, with `to`, the edges move by the
/// offset from their middle to `to`.
pub fn extend(m: &PolyMesh, edges: &[u32], s: &Surface, distance: Option<f32>, to: Option<Vec3>, symmetry: bool) -> Result<Vec<Vec<Corner>>, OpError> {
    let mut list: Vec<u32> = edges.to_vec();
    list.sort_unstable();
    list.dedup();
    if list.is_empty() {
        return invalid("select one or more border edges to extend");
    }
    if list.len() > MAX_STEP_FACES / 2 {
        return invalid(format!("at most {} edges at once", MAX_STEP_FACES / 2));
    }
    // Each edge as it runs on its face (a to b), and the outward direction at each end.
    let mut runs = Vec::with_capacity(list.len());
    let mut out_dir: HashMap<u32, Vec3> = HashMap::new();
    let mut total = 0.0;
    for &e in &list {
        if e as usize >= m.edge_count() {
            return invalid(format!("edge {e} no longer exists"));
        }
        if !m.is_boundary_edge(e) {
            return invalid(format!("edge {e} is not on the border: it already has a face on both sides"));
        }
        let mut h = m.edge_half_edge(e);
        if m.face_of(h) == NONE {
            h = m.twin(h);
        }
        let (a, b) = (m.origin(h), m.dest(h));
        let (pa, pb) = (m.position(a), m.position(b));
        let mid = (pa + pb) * 0.5;
        let n = s.normal_near(mid).unwrap_or_else(|| m.face_normal(m.face_of(h)));
        let out = (pb - pa).cross(n).normalize_or_zero();
        // The surface normal can be at right angles to the edge's face; then the face decides.
        let out = if out == Vec3::ZERO { (pb - pa).cross(m.face_normal(m.face_of(h))).normalize_or_zero() } else { out };
        *out_dir.entry(a).or_insert(Vec3::ZERO) += out;
        *out_dir.entry(b).or_insert(Vec3::ZERO) += out;
        total += pa.distance(pb);
        runs.push((a, b));
    }
    let length = match distance {
        None => total / runs.len() as f32,
        Some(d) if d.is_finite() && d > 0.0 => d.min(s.size),
        Some(_) => return invalid("the distance must be a number above zero"),
    };
    let shift = match to {
        None => None,
        Some(t) if t.is_finite() => {
            let vs: HashSet<u32> = runs.iter().flat_map(|(a, b)| [*a, *b]).collect();
            let centre = vs.iter().map(|v| m.position(*v)).sum::<Vec3>() / vs.len().max(1) as f32;
            Some(t - centre)
        }
        Some(_) => return invalid("the target point is not a number"),
    };
    let tol = s.axis_tolerance();
    let mut new_point: HashMap<u32, Vec3> = HashMap::new();
    for (&v, dir) in &out_dir {
        let p = m.position(v);
        let delta = match shift {
            Some(d) => d,
            None => dir.normalize_or_zero() * length,
        };
        if delta == Vec3::ZERO {
            return invalid("the edges have no outward direction (they fold back on themselves)");
        }
        let mut target = p + delta;
        // A vertex on the mirror plane moves along it.
        if symmetry && p.x.abs() <= tol {
            target.x = 0.0;
        }
        let mut q = s.place(target, symmetry)?;
        if symmetry && p.x.abs() <= tol {
            q.x = 0.0;
        }
        new_point.insert(v, q);
    }
    let faces = runs
        .iter()
        .map(|(a, b)| {
            let (qa, qb) = (new_point.get(a).copied().unwrap_or_default(), new_point.get(b).copied().unwrap_or_default());
            vec![Corner::Vertex { v: *b }, Corner::Vertex { v: *a }, Corner::Point { p: qa }, Corner::Point { p: qb }]
        })
        .collect();
    finish(m, s, faces, symmetry)
}

/// Add faces to the mesh: the build-history step of retopology. Corners that are points with the
/// same position become one new vertex, so neighbouring faces of one step join up. Faces must
/// fit the mesh as they are: a face that would overlap one already there is refused.
pub fn add_faces(m: &PolyMesh, faces: &[Vec<Corner>]) -> OpResult {
    if faces.is_empty() {
        return invalid("there are no faces to add");
    }
    if faces.len() > MAX_STEP_FACES {
        return invalid(format!("at most {MAX_STEP_FACES} faces at once"));
    }
    let nv = m.vertex_count();
    let (mut pos, mut polys) = polys_of(m);
    let before = polys.len();
    let mut new_ids: HashMap<[u32; 3], u32> = HashMap::new();
    for f in faces {
        if !(3..=MAX_FACE_CORNERS).contains(&f.len()) {
            return invalid(format!("a face needs three or four corners, not {}", f.len()));
        }
        let mut ids = Vec::with_capacity(f.len());
        for c in f {
            let id = match *c {
                Corner::Vertex { v } if (v as usize) < nv => v,
                Corner::Vertex { v } => return invalid(format!("vertex {v} no longer exists (the mesh has {nv})")),
                Corner::Point { p } if p.is_finite() => {
                    let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
                    match new_ids.get(&key) {
                        Some(id) => *id,
                        None => {
                            let id = u32::try_from(pos.len()).map_err(|_| OpError::TooLarge(pos.len()))?;
                            pos.push(p);
                            new_ids.insert(key, id);
                            id
                        }
                    }
                }
                Corner::Point { .. } => return invalid("a point is not a number"),
            };
            if ids.contains(&id) {
                return invalid("a face uses one vertex twice");
            }
            ids.push(id);
        }
        let mut poly = Polygon::new(ids);
        if m.has_uvs() {
            poly.uvs = Some(vec![Vec2::ZERO; poly.verts.len()]);
        }
        polys.push(poly);
    }
    let expected = (pos.len(), before + faces.len());
    let out = rebuild(pos, polys)?;
    if (out.vertex_count(), out.face_count()) != expected {
        return invalid("the new faces would overlap faces already there");
    }
    Ok(out)
}

/// Positions with `verts` (all when empty) moved back onto the surface.
pub fn project(m: &PolyMesh, verts: &[u32], s: &Surface, symmetry: bool) -> Result<Vec<Vec3>, OpError> {
    let mut pos = m.positions().to_vec();
    let all: Vec<u32>;
    let verts = if verts.is_empty() {
        all = (0..m.vertex_count() as u32).collect();
        &all
    } else {
        verts
    };
    for &v in verts {
        let Some(p) = pos.get(v as usize).copied() else {
            return invalid(format!("vertex {v} no longer exists"));
        };
        let on_plane = symmetry && p.x.abs() <= s.axis_tolerance();
        let mut q = s.place(p, symmetry)?;
        if on_plane {
            q.x = 0.0;
        }
        if let Some(slot) = pos.get_mut(v as usize) {
            *slot = q;
        }
    }
    Ok(pos)
}

/// Even out the points `verts` (all when empty): each pass moves a point half-way to the middle of
/// its neighbours and back onto the surface. Border points stay where they are, and with symmetry
/// points on the mirror plane stay on it. Returns every position of the mesh.
pub fn relax(m: &PolyMesh, verts: &[u32], s: &Surface, iterations: u32, symmetry: bool) -> Result<Vec<Vec3>, OpError> {
    let nv = m.vertex_count();
    let chosen: Vec<u32> = if verts.is_empty() {
        (0..nv as u32).collect()
    } else {
        if let Some(v) = verts.iter().find(|v| **v as usize >= nv) {
            return invalid(format!("vertex {v} no longer exists"));
        }
        verts.to_vec()
    };
    let moving: Vec<u32> = chosen.into_iter().filter(|v| !m.is_boundary_vertex(*v)).collect();
    let mut pos = m.positions().to_vec();
    let tol = s.axis_tolerance();
    let on_plane: HashSet<u32> = if symmetry { moving.iter().copied().filter(|v| m.position(*v).x.abs() <= tol).collect() } else { HashSet::new() };
    for _ in 0..iterations.clamp(1, MAX_RELAX_ITERATIONS) {
        let mut next = pos.clone();
        for &v in &moving {
            let (mut sum, mut k) = (Vec3::ZERO, 0usize);
            for u in m.vertex_neighbors(v) {
                if let Some(p) = pos.get(u as usize) {
                    sum += *p;
                    k += 1;
                }
            }
            let Some(p) = pos.get(v as usize).copied() else { continue };
            if k == 0 {
                continue;
            }
            let mut target = p.lerp(sum / k as f32, 0.5);
            if on_plane.contains(&v) {
                target.x = 0.0;
            }
            let mut q = s.place(target, symmetry)?;
            if on_plane.contains(&v) {
                q.x = 0.0;
            }
            if let Some(slot) = next.get_mut(v as usize) {
                *slot = q;
            }
        }
        pos = next;
    }
    Ok(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn sphere() -> (PolyMesh, Surface) {
        let m = Primitive::Sphere { radius: 1.0, segments: 32, rings: 16 }.build().unwrap();
        let s = Surface::new(&m, Mat4::IDENTITY, Some(0.01)).unwrap();
        (m, s)
    }

    fn empty() -> PolyMesh {
        PolyMesh::default()
    }

    fn pt(x: f32, y: f32, z: f32) -> Corner {
        Corner::Point { p: Vec3::new(x, y, z) }
    }

    /// Every vertex of `m` lies `offset` above the surface, within `tol`.
    fn on_surface(m: &PolyMesh, s: &Surface, tol: f32) {
        for v in 0..m.vertex_count() as u32 {
            let d = s.distance(m.position(v)).unwrap();
            assert!((d - s.offset()).abs() <= tol, "vertex {v} is {d} from the surface");
        }
    }

    /// A quad on the front (+Z) of the sphere.
    fn front_quad(s: &Surface) -> PolyMesh {
        let faces = face(&empty(), &[pt(-0.3, -0.3, 2.0), pt(0.3, -0.3, 2.0), pt(0.3, 0.3, 2.0), pt(-0.3, 0.3, 2.0)], s, false).unwrap();
        add_faces(&empty(), &faces).unwrap()
    }

    #[test]
    fn projection_keeps_points_on_the_surface() {
        let (_, s) = sphere();
        for p in [Vec3::new(3.0, 0.2, 0.1), Vec3::new(0.0, 0.0, 0.0), Vec3::new(-0.2, 0.9, 0.4), Vec3::new(0.0, -5.0, 0.0)] {
            let q = s.project(p).unwrap();
            assert!((s.distance(q).unwrap() - 0.01).abs() < 1e-3, "{p} → {q}");
            // Projecting again stays put (up to the turn of the normal where triangles meet).
            assert!(s.project(q).unwrap().distance(q) < s.offset() * 0.5);
        }
        assert!(s.project(Vec3::NAN).is_none());
        // A ray from the front hits the front.
        let hit = s.ray(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z).unwrap();
        assert!((hit.z - 1.0).abs() < 0.05, "{hit}");
    }

    #[test]
    fn four_points_make_a_quad_facing_out() {
        let (_, s) = sphere();
        let m = front_quad(&s);
        m.validate().unwrap();
        assert_eq!((m.vertex_count(), m.face_count(), m.face_len(0)), (4, 1, 4));
        assert!(m.face_normal(0).z > 0.9, "faces out of the sphere: {}", m.face_normal(0));
        on_surface(&m, &s, 1e-3);
        // Drawn the other way round, it still faces out.
        let faces = face(&empty(), &[pt(-0.3, 0.3, 2.0), pt(0.3, 0.3, 2.0), pt(0.3, -0.3, 2.0), pt(-0.3, -0.3, 2.0)], &s, false).unwrap();
        assert!(add_faces(&empty(), &faces).unwrap().face_normal(0).z > 0.9);
    }

    #[test]
    fn a_quad_on_existing_vertices_joins_the_mesh() {
        let (_, s) = sphere();
        let m = front_quad(&s);
        // The right edge of the first quad (vertices at x = 0.3) and two new points.
        let right: Vec<u32> = (0..4).filter(|v| m.position(*v).x > 0.0).collect();
        let (lo, hi) = if m.position(right[0]).y < m.position(right[1]).y { (right[0], right[1]) } else { (right[1], right[0]) };
        let faces = face(&m, &[Corner::Vertex { v: lo }, pt(0.8, -0.3, 2.0), pt(0.8, 0.3, 2.0), Corner::Vertex { v: hi }], &s, false).unwrap();
        let out = add_faces(&m, &faces).unwrap();
        out.validate().unwrap();
        assert_eq!((out.vertex_count(), out.face_count(), out.edge_count()), (6, 2, 7));
        assert!(out.face_normal(1).z > 0.5);
        on_surface(&out, &s, 1e-3);
        // Typing the same points again joins up as well.
        let typed = face(&m, &[pt(0.3, -0.3, 2.0), pt(0.8, -0.3, 2.0), pt(0.8, 0.3, 2.0), pt(0.3, 0.3, 2.0)], &s, false).unwrap();
        let out = add_faces(&m, &typed).unwrap();
        assert_eq!((out.vertex_count(), out.edge_count()), (6, 7));
    }

    #[test]
    fn extending_a_border_edge_adds_a_quad_beside_it() {
        let (_, s) = sphere();
        let m = front_quad(&s);
        let e = (0..m.edge_count() as u32).find(|e| {
            let (a, b) = m.edge_vertices(*e);
            m.position(a).x > 0.0 && m.position(b).x > 0.0
        });
        let faces = extend(&m, &[e.unwrap()], &s, None, None, false).unwrap();
        let out = add_faces(&m, &faces).unwrap();
        out.validate().unwrap();
        assert_eq!((out.vertex_count(), out.face_count(), out.edge_count()), (6, 2, 7));
        // The new points are further out in X, on the surface, and the faces agree.
        assert!((4..6).all(|v| out.position(v).x > 0.2), "{:?}", out.positions());
        on_surface(&out, &s, 1e-3);
        assert!(out.face_normal(0).dot(out.face_normal(1)) > 0.5);
        // An inner edge (now shared) cannot be extended.
        let inner = (0..out.edge_count() as u32).find(|e| !out.is_boundary_edge(*e)).unwrap();
        assert!(extend(&out, &[inner], &s, None, None, false).is_err());
    }

    #[test]
    fn a_run_of_border_edges_becomes_a_strip() {
        let (_, s) = sphere();
        // Two quads side by side, then their top border as a strip.
        let m = front_quad(&s);
        let right = (0..m.edge_count() as u32).find(|e| {
            let (a, b) = m.edge_vertices(*e);
            m.position(a).x > 0.0 && m.position(b).x > 0.0
        });
        let m = add_faces(&m, &extend(&m, &[right.unwrap()], &s, None, None, false).unwrap()).unwrap();
        let top: Vec<u32> = (0..m.edge_count() as u32)
            .filter(|e| {
                let (a, b) = m.edge_vertices(*e);
                m.is_boundary_edge(*e) && m.position(a).y > 0.05 && m.position(b).y > 0.05
            })
            .collect();
        assert_eq!(top.len(), 2);
        let faces = extend(&m, &top, &s, Some(0.3), None, false).unwrap();
        assert_eq!(faces.len(), 2);
        let out = add_faces(&m, &faces).unwrap();
        out.validate().unwrap();
        // Three new points (the middle one shared), four quads.
        assert_eq!((out.vertex_count(), out.face_count()), (9, 4));
        on_surface(&out, &s, 1e-3);
        // Toward a point: the strip moves there.
        let faces = extend(&m, &top, &s, None, Some(Vec3::new(0.3, 0.9, 1.0)), false).unwrap();
        assert!(add_faces(&m, &faces).is_ok());
    }

    #[test]
    fn relax_evens_points_and_stays_on_the_surface() {
        let (_, s) = sphere();
        // A 3 × 3 grid of quads with its middle point pulled to one side.
        let mut faces = Vec::new();
        // Points of a 4 × 4 lattice, projected.
        let grid = |i: i32, j: i32| {
            let off = if (i, j) == (1, 1) { 0.2 } else { 0.0 };
            s.project(Vec3::new(i as f32 * 0.25 - 0.375 + off, j as f32 * 0.25 - 0.375, 2.0)).unwrap()
        };
        for i in 0..3 {
            for j in 0..3 {
                faces.push(vec![
                    Corner::Point { p: grid(i, j) },
                    Corner::Point { p: grid(i + 1, j) },
                    Corner::Point { p: grid(i + 1, j + 1) },
                    Corner::Point { p: grid(i, j + 1) },
                ]);
            }
        }
        let m = add_faces(&empty(), &faces).unwrap();
        assert_eq!((m.vertex_count(), m.face_count()), (16, 9));
        let inner: Vec<u32> = (0..16).filter(|v| !m.is_boundary_vertex(*v)).collect();
        assert_eq!(inner.len(), 4);
        let spread = |pos: &[Vec3]| {
            // How unevenly the inner points sit: largest distance from the middle of their neighbours.
            inner
                .iter()
                .map(|v| {
                    let ns: Vec<u32> = m.vertex_neighbors(*v).collect();
                    let c = ns.iter().map(|u| pos[*u as usize]).sum::<Vec3>() / ns.len() as f32;
                    pos[*v as usize].distance(c)
                })
                .fold(0.0, f32::max)
        };
        let pos = relax(&m, &[], &s, 20, false).unwrap();
        assert!(spread(&pos) < spread(m.positions()) * 0.5, "{} → {}", spread(m.positions()), spread(&pos));
        // Borders stayed; everything is on the surface.
        for v in 0..16u32 {
            if m.is_boundary_vertex(v) {
                assert_eq!(pos[v as usize], m.position(v));
            }
            assert!((s.distance(pos[v as usize]).unwrap() - s.offset()).abs() < 1e-3);
        }
        // Hostile: a vertex that does not exist.
        assert!(relax(&m, &[99], &s, 3, false).is_err());
    }

    #[test]
    fn symmetry_mirrors_across_x_and_shares_the_middle() {
        let (_, s) = sphere();
        // A quad touching the mirror plane: its left side (x ≈ 0) stays shared.
        let faces = face(&empty(), &[pt(0.001, -0.2, 2.0), pt(0.4, -0.2, 2.0), pt(0.4, 0.2, 2.0), pt(-0.001, 0.2, 2.0)], &s, true).unwrap();
        assert_eq!(faces.len(), 2);
        let m = add_faces(&empty(), &faces).unwrap();
        m.validate().unwrap();
        assert_eq!((m.vertex_count(), m.face_count(), m.edge_count()), (6, 2, 7));
        let xs: Vec<f32> = m.positions().iter().map(|p| p.x).collect();
        assert_eq!(xs.iter().filter(|x| **x == 0.0).count(), 2, "{xs:?}");
        for p in m.positions() {
            assert!(m.positions().iter().any(|q| q.distance(mirror(*p)) < 1e-5), "{p} has no mirror image");
        }
        assert!(m.face_normal(0).z > 0.5 && m.face_normal(1).z > 0.5);
        // Extending the right border mirrors to the left border, which already has its twin.
        let e = (0..m.edge_count() as u32)
            .find(|e| {
                let (a, b) = m.edge_vertices(*e);
                m.is_boundary_edge(*e) && m.position(a).x > 0.1 && m.position(b).x > 0.1
            })
            .unwrap();
        let out = add_faces(&m, &extend(&m, &[e], &s, None, None, true).unwrap()).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), 4);
        on_surface(&out, &s, 1e-3);
        // A face across the plane is not mirrored onto itself.
        assert_eq!(face(&empty(), &[pt(-0.3, -0.2, 2.0), pt(0.3, -0.2, 2.0), pt(0.3, 0.2, 2.0), pt(-0.3, 0.2, 2.0)], &s, true).unwrap().len(), 1);
    }

    #[test]
    fn snapping_finds_vertices_then_edges() {
        let (_, s) = sphere();
        let m = front_quad(&s);
        let v0 = m.position(0);
        assert_eq!(snap(&m, v0 + Vec3::splat(0.01), 0.05), Corner::Vertex { v: 0 });
        let (a, b) = m.edge_vertices(0);
        let mid = (m.position(a) + m.position(b)) * 0.5;
        match snap(&m, mid + Vec3::new(0.0, 0.0, 0.02), 0.05) {
            Corner::Point { p } => assert!(p.distance(mid) < 1e-4),
            c => panic!("{c:?}"),
        }
        assert_eq!(snap(&m, Vec3::new(5.0, 5.0, 5.0), 0.05), Corner::Point { p: Vec3::new(5.0, 5.0, 5.0) });
    }

    #[test]
    fn hostile_input_is_refused() {
        let (_, s) = sphere();
        // No reference: a mesh without faces, a matrix that is not a number.
        assert!(Surface::new(&empty(), Mat4::IDENTITY, None).is_err());
        let (m, _) = sphere();
        assert!(Surface::new(&m, Mat4::from_scale(Vec3::splat(f32::NAN)), None).is_err());
        assert!(Surface::new(&m, Mat4::IDENTITY, Some(f32::NAN)).is_err());
        // Not a number, too few or too many corners, a repeated or missing vertex.
        assert!(face(&empty(), &[pt(f32::NAN, 0.0, 1.0), pt(0.3, 0.0, 1.0), pt(0.3, 0.3, 1.0)], &s, false).is_err());
        assert!(face(&empty(), &[pt(0.0, 0.0, 1.0), pt(0.3, 0.0, 1.0)], &s, false).is_err());
        assert!(face(&empty(), &[pt(0.0, 0.0, 2.0); 5], &s, false).is_err());
        let q = front_quad(&s);
        assert!(face(&q, &[Corner::Vertex { v: 0 }, Corner::Vertex { v: 0 }, pt(0.0, 0.8, 2.0)], &s, false).is_err());
        assert!(face(&q, &[Corner::Vertex { v: 40 }, pt(0.5, 0.0, 2.0), pt(0.0, 0.8, 2.0)], &s, false).is_err());
        // Degenerate: all on one spot, on a line, a twisted quad.
        assert!(face(&empty(), &[pt(0.0, 0.0, 2.0), pt(0.0, 0.0, 2.0), pt(0.0, 0.0, 2.0)], &s, false).is_err());
        assert!(face(&empty(), &[pt(0.0, 0.0, 2.0), pt(0.0, 0.0, 3.0), pt(0.3, 0.0, 2.0)], &s, false).is_err(), "two points on one spot");
        assert!(check_shape(&[Vec3::ZERO, Vec3::X, Vec3::X * 2.0], 2.0).is_err(), "on a line");
        let twisted = face(&empty(), &[pt(-0.3, -0.3, 2.0), pt(0.3, 0.3, 2.0), pt(0.3, -0.3, 2.0), pt(-0.3, 0.3, 2.0)], &s, false);
        assert!(twisted.is_err(), "{twisted:?}");
        // The same face twice overlaps.
        let again = face(&q, &[Corner::Vertex { v: 0 }, Corner::Vertex { v: 1 }, Corner::Vertex { v: 2 }, Corner::Vertex { v: 3 }], &s, false);
        assert!(again.is_err(), "{again:?}");
        // The step itself: nothing, too many corners, a missing vertex, not a number.
        assert!(add_faces(&q, &[]).is_err());
        assert!(add_faces(&q, &[vec![Corner::Vertex { v: 9 }, Corner::Vertex { v: 1 }, Corner::Vertex { v: 2 }]]).is_err());
        assert!(add_faces(&q, &[vec![pt(f32::INFINITY, 0.0, 0.0), pt(1.0, 0.0, 0.0), pt(0.0, 1.0, 0.0)]]).is_err());
        assert!(add_faces(&q, &[vec![pt(0.0, 0.0, 0.0); 5]]).is_err());
        // Extend: nothing, a missing edge, a bad distance or target.
        assert!(extend(&q, &[], &s, None, None, false).is_err());
        assert!(extend(&q, &[999], &s, None, None, false).is_err());
        assert!(extend(&q, &[0], &s, Some(f32::NAN), None, false).is_err());
        assert!(extend(&q, &[0], &s, Some(-1.0), None, false).is_err());
        assert!(extend(&q, &[0], &s, None, Some(Vec3::NAN), false).is_err());
        assert!(project(&q, &[77], &s, false).is_err());
    }
}
