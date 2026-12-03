//! UVs for faces an operation creates, so a textured mesh keeps usable UVs through edits.
//!
//! Three kinds of new faces need them:
//!
//! - **Strips** (extrude walls, bridges, thicken rims) grow from a border edge whose face already
//!   has UVs. The strip starts on that edge's own UVs and runs away from the face in UV space, as
//!   far as the strip is long in the model times the edge's UV density (UV units per model unit,
//!   kept near the mesh's texel density), so its cells come out square. Where a border bends
//!   gently and keeps its UVs across a vertex the strips there stay joined; at a sharp corner
//!   each strip unfolds on its own, as the sides of an unfolded box.
//! - **Caps** (fill hole, trim caps, bevel corners) are projected onto their best-fit plane (the
//!   normal of Newell's method), scaled by the texel density and placed beside the existing UVs,
//!   one island after another, so they do not cover what is there.
//! - **A whole mesh without UVs** (one side of a boolean) gets a box projection: every face is
//!   projected along the axis its normal is closest to, the six groups laid out side by side.

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};

use crate::{PolyMesh, Polygon};

/// Gap left between islands placed by a [`Placer`], as a share of the larger island side.
const MARGIN: f32 = 0.05;
/// The strip direction is never stretched by more than this where strips join.
const MAX_MITRE: f32 = 1.0 / 0.35;
/// Half the bend (radians) between neighbouring border edges up to which their strips are joined.
const SMOOTH_BEND: f32 = 0.35;

/// Area of the polygon `points` (any orientation, may be non-planar).
fn area3(points: impl Iterator<Item = Vec3>) -> f32 {
    newell(points).length() * 0.5
}

/// Area of the UV polygon `uvs` (the shoelace formula, absolute value).
fn area2(uvs: &[Vec2]) -> f32 {
    let n = uvs.len();
    (0..n).map(|i| uvs.get(i).copied().unwrap_or_default().perp_dot(uvs.get((i + 1) % n).copied().unwrap_or_default())).sum::<f32>().abs() * 0.5
}

/// Newell's normal of a polygon: twice its vector area. Zero for a degenerate outline.
fn newell(points: impl Iterator<Item = Vec3>) -> Vec3 {
    let pts: Vec<Vec3> = points.collect();
    let n = pts.len();
    let mut sum = Vec3::ZERO;
    for i in 0..n {
        let (a, b) = (pts.get(i).copied().unwrap_or_default(), pts.get((i + 1) % n).copied().unwrap_or_default());
        sum += a.cross(b);
    }
    if sum.is_finite() { sum } else { Vec3::ZERO }
}

/// Area of face `f` in UV space (zero for a mesh without UVs).
pub fn face_uv_area(m: &PolyMesh, f: u32) -> f32 {
    if !m.has_uvs() {
        return 0.0;
    }
    let uvs: Vec<Vec2> = m.face_half_edges(f).map(|h| m.uv(h)).collect();
    area2(&uvs)
}

/// Signed area of face `f` in UV space (the shoelace sum over its corners in order). The
/// primitives lay UVs out with v growing down the picture, so a face that reads the right way
/// round from its front has a negative signed area and a mirrored face a positive one. Zero for a
/// mesh without UVs.
pub fn signed_uv_area(m: &PolyMesh, f: u32) -> f32 {
    if !m.has_uvs() {
        return 0.0;
    }
    let uvs: Vec<Vec2> = m.face_half_edges(f).map(|h| m.uv(h)).collect();
    let n = uvs.len();
    (0..n).map(|i| uvs.get(i).copied().unwrap_or_default().perp_dot(uvs.get((i + 1) % n).copied().unwrap_or_default())).sum::<f32>() * 0.5
}

/// Area of face `f` in the model.
pub fn face_area(m: &PolyMesh, f: u32) -> f32 {
    area3(m.face_vertices(f).map(|v| m.position(v)))
}

/// UV units per model unit: the square root of the total UV area over the total surface area.
/// `None` for a mesh without UVs or with no area on either side.
pub fn texel_density(m: &PolyMesh) -> Option<f32> {
    if !m.has_uvs() {
        return None;
    }
    let (mut uv, mut world) = (0.0f64, 0.0f64);
    for f in 0..m.face_count() as u32 {
        uv += f64::from(face_uv_area(m, f));
        world += f64::from(face_area(m, f));
    }
    let d = (uv / world).sqrt() as f32;
    (uv > 0.0 && world > 0.0 && d.is_finite() && d > 0.0).then_some(d)
}

/// [`texel_density`], or one UV unit across the mesh's largest extent when there is none.
pub fn density_or_default(m: &PolyMesh) -> f32 {
    texel_density(m).unwrap_or_else(|| {
        let (lo, hi) = m.bounds();
        let size = (hi - lo).max_element();
        if size.is_finite() && size > 1e-12 { 1.0 / size } else { 1.0 }
    })
}

/// The box around every UV of `m`, or `None` when it has none.
pub fn uv_bounds(m: &PolyMesh) -> Option<(Vec2, Vec2)> {
    let uvs = m.corner_uvs();
    if uvs.is_empty() {
        return None;
    }
    Some(uvs.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), u| (lo.min(*u), hi.max(*u))))
}

/// Lays new UV islands out in a row to the right of the existing UVs.
#[derive(Clone, Copy, Debug)]
pub struct Placer {
    cursor: Vec2,
}

impl Placer {
    /// Start beside the UVs of `m` (at the origin when it has none).
    pub fn beside(m: &PolyMesh) -> Placer {
        match uv_bounds(m) {
            Some((lo, hi)) => {
                let gap = (hi - lo).max_element().max(0.0) * MARGIN;
                Placer { cursor: Vec2::new(hi.x + gap.max(0.01), lo.y) }
            }
            None => Placer { cursor: Vec2::ZERO },
        }
    }
    /// Start at `at`.
    pub fn at(at: Vec2) -> Placer {
        Placer { cursor: if at.is_finite() { at } else { Vec2::ZERO } }
    }
    /// Move `uvs` so their lower-left corner sits at the cursor, and step past them.
    pub fn place(&mut self, uvs: &mut [Vec2]) {
        let Some((lo, hi)) = bounds2(uvs) else { return };
        let shift = self.cursor - lo;
        for u in uvs.iter_mut() {
            *u += shift;
        }
        let size = hi - lo;
        self.cursor.x += size.x + size.max_element().max(1e-3) * MARGIN;
    }
}

fn bounds2(uvs: &[Vec2]) -> Option<(Vec2, Vec2)> {
    if uvs.is_empty() {
        return None;
    }
    Some(uvs.iter().fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), u| (lo.min(*u), hi.max(*u))))
}

/// Two unit axes spanning the plane with normal `n` (any `n`; a zero one counts as +Y).
fn plane_axes(n: Vec3) -> (Vec3, Vec3) {
    let n = n.normalize_or(Vec3::Y);
    // Keep "up" readable: the second axis follows +Y (or +Z for a level plane) where it can.
    let up = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::Z };
    let u = up.cross(n).normalize_or(Vec3::X);
    let v = n.cross(u).normalize_or(Vec3::Z);
    (u, v)
}

/// The directed edges of a polygon list, to tell which way round the build will turn a new
/// polygon (it turns a polygon to agree with its neighbours).
pub struct Directed(HashSet<(u32, u32)>);

impl Directed {
    pub fn of(polys: &[Polygon]) -> Directed {
        let mut set = HashSet::with_capacity(polys.len() * 4);
        for p in polys {
            let n = p.verts.len();
            for i in 0..n {
                if let (Some(a), Some(b)) = (p.verts.get(i), p.verts.get((i + 1) % n)) {
                    set.insert((*a, *b));
                }
            }
        }
        Directed(set)
    }
    /// True when `verts` runs along an existing edge in the same direction: the build will turn
    /// it around to agree with that neighbour.
    pub fn turned(&self, verts: &[u32]) -> bool {
        let n = verts.len();
        (0..n).any(|i| matches!((verts.get(i), verts.get((i + 1) % n)), (Some(a), Some(b)) if self.0.contains(&(*a, *b))))
    }
    /// `verts` in the order the face will have once built.
    pub fn final_order(&self, verts: &[u32]) -> Vec<u32> {
        let mut v = verts.to_vec();
        if self.turned(verts) {
            v.reverse();
        }
        v
    }
}

/// UVs of `points` projected onto their best-fit plane, `density` UV units per model unit, with
/// the lower-left corner at the origin. `outline` must run in the order of the face's corners as
/// built (counter-clockwise around its front): the island then reads the right way round on it
/// (v grows down the picture, as on the primitives).
pub fn planar(outline: &[Vec3], points: &[Vec3], density: f32) -> Vec<Vec2> {
    let density = if density.is_finite() && density > 0.0 { density } else { 1.0 };
    let (u, v) = plane_axes(newell(outline.iter().copied()));
    // v grows down the picture, as on the primitives.
    let mut out: Vec<Vec2> = points.iter().map(|p| if p.is_finite() { Vec2::new(p.dot(u), -p.dot(v)) * density } else { Vec2::ZERO }).collect();
    if let Some((lo, _)) = bounds2(&out) {
        for o in &mut out {
            *o -= lo;
        }
    }
    out
}

/// [`planar`] for one polygon whose corners are `points`, placed with `placer`. With `turned`
/// (the build will turn the polygon around) the plane faces the other way, so the island still
/// reads the right way round on the built face.
pub fn planar_island(points: &[Vec3], density: f32, turned: bool, placer: &mut Placer) -> Vec<Vec2> {
    let outline: Vec<Vec3> = if turned { points.iter().rev().copied().collect() } else { points.to_vec() };
    let mut uvs = planar(&outline, points, density);
    placer.place(&mut uvs);
    uvs
}

/// The UV box of `uvs` (`None` when empty), for [`unmirror_islands`].
pub fn island_box(uvs: &[Vec2]) -> Option<(Vec2, Vec2)> {
    bounds2(uvs)
}

/// After the build, as a last guard: an island (given by its UV box) whose faces came out
/// mirrored, because the build turned them round another way than expected, is mirrored left to
/// right within its box so it reads the right way round. Faces are matched to an island by the
/// UV centre; other faces are left alone. A mesh whose UVs cannot be set stays as it was.
pub fn unmirror_islands(m: &mut PolyMesh, islands: &[(Vec2, Vec2)]) {
    if islands.is_empty() || !m.has_uvs() {
        return;
    }
    let eps = 1e-5;
    let island_of = |c: Vec2| islands.iter().position(|(lo, hi)| c.x >= lo.x - eps && c.x <= hi.x + eps && c.y >= lo.y - eps && c.y <= hi.y + eps);
    let mut owner: Vec<Option<usize>> = Vec::with_capacity(m.face_count());
    let mut sum = vec![0.0f32; islands.len()];
    for f in 0..m.face_count() as u32 {
        let k = island_of(face_uv_center(m, f));
        if let Some(s) = k.and_then(|k| sum.get_mut(k)) {
            *s += signed_uv_area(m, f);
        }
        owner.push(k);
    }
    if sum.iter().all(|s| *s <= 0.0) {
        return;
    }
    let mut uvs = m.corner_uvs().to_vec();
    for (f, k) in owner.iter().enumerate() {
        let Some(k) = *k else { continue };
        let (Some(s), Some((lo, hi))) = (sum.get(k), islands.get(k)) else { continue };
        if *s <= 0.0 {
            continue;
        }
        for h in m.face_half_edges(f as u32) {
            if let Some(u) = uvs.get_mut(h as usize) {
                u.x = lo.x + hi.x - u.x;
            }
        }
    }
    let _ = m.set_uvs(&uvs);
}

/// Box projection of the whole mesh: one UV per corner (corner order), `density` UV units per
/// model unit, the six projection directions laid out with `placer`. Each face reads the right way
/// round from its front; with `inside_out` from its back, for a mesh whose faces will be turned
/// around (the subtracted side of a boolean).
pub fn box_project(m: &PolyMesh, density: f32, inside_out: bool, placer: &mut Placer) -> Vec<Vec2> {
    let density = if density.is_finite() && density > 0.0 { density } else { 1.0 };
    let mut out = vec![Vec2::ZERO; m.corner_count()];
    // The corners of each of the six groups (+X, -X, +Y, -Y, +Z, -Z).
    let mut groups: [Vec<u32>; 6] = Default::default();
    for f in 0..m.face_count() as u32 {
        let n = if inside_out { -m.face_normal(f) } else { m.face_normal(f) };
        let a = n.abs();
        let axis = if a.x >= a.y && a.x >= a.z {
            0
        } else if a.y >= a.z {
            1
        } else {
            2
        };
        let side = axis * 2 + usize::from(n[axis] < 0.0);
        let (u, v) = match side {
            0 => (Vec3::NEG_Z, Vec3::Y),
            1 => (Vec3::Z, Vec3::Y),
            2 => (Vec3::X, Vec3::NEG_Z),
            3 => (Vec3::X, Vec3::Z),
            4 => (Vec3::X, Vec3::Y),
            _ => (Vec3::NEG_X, Vec3::Y),
        };
        for h in m.face_half_edges(f) {
            let p = m.position(m.origin(h));
            if let Some(o) = out.get_mut(h as usize) {
                *o = Vec2::new(p.dot(u), -p.dot(v)) * density;
            }
            if let Some(g) = groups.get_mut(side) {
                g.push(h);
            }
        }
    }
    for g in &groups {
        let mut uvs: Vec<Vec2> = g.iter().map(|h| out.get(*h as usize).copied().unwrap_or_default()).collect();
        placer.place(&mut uvs);
        for (h, uv) in g.iter().zip(uvs) {
            if let Some(o) = out.get_mut(*h as usize) {
                *o = uv;
            }
        }
    }
    out
}

/// One border edge a strip grows from: its ends `a` → `b` with their UVs in the face it borders,
/// a UV point inside that face (the strip grows away from it) and its length in the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripEdge {
    pub a: u32,
    pub b: u32,
    pub ua: Vec2,
    pub ub: Vec2,
    pub inside: Vec2,
    pub len: f32,
}

impl StripEdge {
    /// The edge of face corner `h` (from its origin to the next corner) of `m`.
    pub fn of_corner(m: &PolyMesh, h: u32) -> StripEdge {
        let f = m.face_of(h);
        let (a, b) = (m.origin(h), m.dest(h));
        StripEdge { a, b, ua: m.uv(h), ub: m.uv(m.next(h)), inside: face_uv_center(m, f), len: m.position(a).distance(m.position(b)) }
    }
    /// The unit direction across the edge, away from `inside`.
    fn across(&self) -> Vec2 {
        let d = self.ub - self.ua;
        let mid = (self.ua + self.ub) * 0.5;
        let away = mid - self.inside;
        let mut p = Vec2::new(-d.y, d.x).normalize_or_zero();
        if p == Vec2::ZERO || !p.is_finite() {
            p = away.normalize_or(Vec2::NEG_Y);
        }
        if p.dot(away) < 0.0 { -p } else { p }
    }
    /// UV units per model unit along this edge, kept within a factor of four of the mesh's
    /// `density` (the mesh's own when the edge has no length on either side).
    fn density(&self, density: f32) -> f32 {
        let uv = self.ua.distance(self.ub);
        let d = uv / self.len;
        if self.len > 1e-12 && uv > 1e-12 && d.is_finite() { d.clamp(density * 0.25, density * 4.0) } else { density }
    }
}

/// The UV centre of face `f`.
pub fn face_uv_center(m: &PolyMesh, f: u32) -> Vec2 {
    let (mut sum, mut n) = (Vec2::ZERO, 0.0f32);
    for h in m.face_half_edges(f) {
        sum += m.uv(h);
        n += 1.0;
    }
    if n > 0.0 { sum / n } else { Vec2::ZERO }
}

fn uv_key(v: u32, uv: Vec2) -> (u32, i64, i64) {
    (v, (uv.x * 1e5).round() as i64, (uv.y * 1e5).round() as i64)
}

/// For every strip edge, the UV step per model unit of strip length at `a` and at `b`: across
/// the edge, away from its face, scaled by the edge's own UV density (so the strip's cells come
/// out square). Where two edges meet at a vertex with the same UV and bend less than
/// [`SMOOTH_BEND`] there (a curved border such as a cylinder rim), the steps are averaged so the
/// strips stay joined; at a sharper corner each strip keeps its own (a seam, as an unfolded box).
pub fn strip_dirs(edges: &[StripEdge], density: f32) -> Vec<(Vec2, Vec2)> {
    let density = if density.is_finite() && density > 0.0 { density } else { 1.0 };
    let across: Vec<Vec2> = edges.iter().map(StripEdge::across).collect();
    let dens: Vec<f32> = edges.iter().map(|e| e.density(density)).collect();
    // Per (vertex, UV): sum of directions, sum of densities, count.
    let mut sum: HashMap<(u32, i64, i64), (Vec2, f32, u32)> = HashMap::with_capacity(edges.len() * 2);
    for ((e, p), d) in edges.iter().zip(&across).zip(&dens) {
        for (v, uv) in [(e.a, e.ua), (e.b, e.ub)] {
            let s = sum.entry(uv_key(v, uv)).or_default();
            s.0 += *p;
            s.1 += *d;
            s.2 += 1;
        }
    }
    let at = |v: u32, uv: Vec2, own: Vec2, own_d: f32| match sum.get(&uv_key(v, uv)) {
        Some((s, ds, n)) if *n == 2 => {
            let d = s.normalize_or(own);
            let cos = d.dot(own);
            if cos >= SMOOTH_BEND.cos() { d * (*ds / *n as f32) / cos.max(1.0 / MAX_MITRE) } else { own * own_d }
        }
        _ => own * own_d,
    };
    edges.iter().zip(&across).zip(&dens).map(|((e, p), d)| (at(e.a, e.ua, *p, *d), at(e.b, e.ub, *p, *d))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    #[test]
    fn density_matches_a_known_square() {
        // A 2 x 2 plane whose UVs span 0..1: half a UV unit per model unit.
        let p = Primitive::Plane { width: 2.0, depth: 2.0, segments: 1 }.build().unwrap();
        let d = texel_density(&p).unwrap();
        assert!((d - 0.5).abs() < 1e-4, "{d}");
        let mut bare = p.clone();
        bare.clear_uvs();
        assert_eq!(texel_density(&bare), None);
        assert!((density_or_default(&bare) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn planar_islands_have_area_and_do_not_overlap() {
        let sq = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 0.0, 1.0), Vec3::Z];
        let mut pl = Placer::at(Vec2::ZERO);
        let a = planar_island(&sq, 2.0, false, &mut pl);
        let b = planar_island(&sq, 2.0, false, &mut pl);
        assert!((area2(&a) - 4.0).abs() < 1e-4);
        let (alo, ahi) = bounds2(&a).unwrap();
        let (blo, _) = bounds2(&b).unwrap();
        assert!(alo.abs().max_element() < 1e-6);
        assert!(blo.x > ahi.x, "the second island sits right of the first");
    }

    #[test]
    fn hostile_points_and_densities_give_finite_uvs() {
        let pts = [Vec3::NAN, Vec3::splat(f32::INFINITY), Vec3::ZERO, Vec3::ZERO];
        for d in [f32::NAN, -1.0, 0.0, f32::INFINITY, 1e30] {
            let mut pl = Placer::at(Vec2::splat(f32::NAN));
            let uv = planar_island(&pts, d, true, &mut pl);
            assert_eq!(uv.len(), 4);
            assert!(uv.iter().all(|u| u.is_finite()), "{d}: {uv:?}");
        }
        assert!(planar_island(&[], 1.0, false, &mut Placer::at(Vec2::ZERO)).is_empty());
        assert!(
            strip_dirs(&[StripEdge { a: 0, b: 0, ua: Vec2::ZERO, ub: Vec2::ZERO, inside: Vec2::ZERO, len: f32::NAN }], f32::NAN)
                .iter()
                .all(|(a, b)| a.is_finite() && b.is_finite())
        );
    }

    #[test]
    fn box_projection_gives_every_face_area() {
        let mut c = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        c.clear_uvs();
        let uvs = box_project(&c, 0.5, false, &mut Placer::at(Vec2::ZERO));
        c.set_uvs(&uvs).unwrap();
        for f in 0..c.face_count() as u32 {
            assert!((face_uv_area(&c, f) - 1.0).abs() < 1e-4, "face {f}");
        }
    }
}
