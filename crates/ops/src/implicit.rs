//! Implicit surfaces: a field sampled on a grid and turned into a quad mesh, and the two fields
//! the generators use.
//!
//! - [`surface_nets`] meshes the zero level of a field (negative inside) by marching
//!   tetrahedra: each grid cell is cut into six tetrahedra and each tetrahedron the surface
//!   crosses gives a triangle or a quad, with a vertex where the field crosses zero along the
//!   segment. Flat triangle pairs are then joined into quads. The callers sample a box with a
//!   margin, so the surface closes.
//! - [`metaballs`]: balls whose influence `(1 - (d / R)²)³` (Wyvill's soft-object falloff) adds
//!   up; the surface is where the sum reaches a threshold.
//! - [`volume`]: closed meshes as signed distances (nearest point for the distance, the parity of
//!   ray crossings for inside or out), joined, cut or intersected with a smooth blend (the
//!   polynomial smooth minimum).
//!
//! The grid is capped at [`MAX_SAMPLES`] points: a finer cell is coarsened to fit, and the cell
//! actually used is returned.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::bvh::TriBvh;
use crate::{MAX_RESULT_FACES, OpError, PolyMesh, Polygon, rebuild};

/// Most grid points one meshing samples.
pub const MAX_SAMPLES: usize = 2_000_000;
/// Most balls in one metaball object, and most meshes in one volume.
pub const MAX_INPUTS: usize = 1_000;

/// The grid points along each axis for a box and cell size, coarsening the cell until the grid
/// fits [`MAX_SAMPLES`]. Returns the counts and the cell used.
pub fn grid_for(lo: Vec3, hi: Vec3, cell: f32) -> ([usize; 3], f32) {
    let size = (hi - lo).max(Vec3::splat(1e-6));
    let mut c = if cell.is_finite() && cell > 0.0 { cell } else { size.max_element() / 32.0 };
    c = c.max(size.max_element() / 2048.0).max(1e-6);
    for _ in 0..64 {
        let n = [(size.x / c).ceil() as usize + 1, (size.y / c).ceil() as usize + 1, (size.z / c).ceil() as usize + 1];
        if n.iter().product::<usize>() <= MAX_SAMPLES {
            return (n, c);
        }
        c *= 1.25;
    }
    ([2, 2, 2], size.max_element())
}

/// The corners of a grid cell, bit 0 = +X, bit 1 = +Y, bit 2 = +Z.
const CORNERS: [(usize, usize, usize); 8] = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0), (0, 0, 1), (1, 0, 1), (0, 1, 1), (1, 1, 1)];
/// Six tetrahedra around the cell's diagonal from corner 0 to corner 7 (the Freudenthal split):
/// every cell is cut the same way, so neighbouring cells agree on their shared faces.
const TETS: [[usize; 4]; 6] = [[0, 1, 3, 7], [0, 3, 2, 7], [0, 2, 6, 7], [0, 6, 4, 7], [0, 4, 5, 7], [0, 5, 1, 7]];

/// Mesh the zero level of `field` over the box `lo`..`hi` with cells of about `cell` (marching
/// tetrahedra: no ambiguous cases, so the surface is always a closed manifold where it stays
/// inside the box). Pairs of flat triangles are joined into quads. Returns the mesh (faces
/// outwards, towards positive values) and the cell used.
pub fn surface_nets(lo: Vec3, hi: Vec3, cell: f32, field: &dyn Fn(Vec3) -> f32) -> Result<(PolyMesh, f32), OpError> {
    let ([nx, ny, nz], c) = grid_for(lo, hi, cell);
    let at = |g: usize| {
        let (i, j, k) = (g % nx, (g / nx) % ny, g / (nx * ny));
        lo + Vec3::new(i as f32, j as f32, k as f32) * c
    };
    let gid = |i: usize, j: usize, k: usize| (k * ny + j) * nx + i;
    // Exact zeros are nudged outwards, so no crossing lands on a grid point.
    let nudge = c * 1e-4;
    let mut v = vec![0.0f32; nx * ny * nz];
    for (g, s) in v.iter_mut().enumerate() {
        let f = field(at(g));
        *s = if !f.is_finite() {
            1.0
        } else if f == 0.0 {
            nudge
        } else {
            f
        };
    }
    let val = |g: usize| v.get(g).copied().unwrap_or(1.0);
    // One vertex per grid segment the surface crosses (cell edges, face and cell diagonals).
    let mut verts: std::collections::HashMap<(usize, usize), u32> = std::collections::HashMap::new();
    let mut pos: Vec<Vec3> = Vec::new();
    let mut cross = |a: usize, b: usize, pos: &mut Vec<Vec3>| -> u32 {
        let key = (a.min(b), a.max(b));
        *verts.entry(key).or_insert_with(|| {
            let (fa, fb) = (val(key.0), val(key.1));
            let t = if (fa - fb).abs() > 1e-30 { (fa / (fa - fb)).clamp(0.0, 1.0) } else { 0.5 };
            pos.push(at(key.0).lerp(at(key.1), t));
            (pos.len() - 1) as u32
        })
    };
    // Whether each tetrahedron's corners, in the listed order, enclose a positive volume.
    let corner = |n: usize| CORNERS.get(n).map_or(Vec3::ZERO, |(a, b, d)| Vec3::new(*a as f32, *b as f32, *d as f32));
    let positive = TETS.map(|[p, q, r, w]| (corner(q) - corner(p)).dot((corner(r) - corner(p)).cross(corner(w) - corner(p))) > 0.0);
    let mut polys: Vec<Polygon> = Vec::new();
    for k in 0..nz.saturating_sub(1) {
        for j in 0..ny.saturating_sub(1) {
            for i in 0..nx.saturating_sub(1) {
                let g = CORNERS.map(|(a, b, d)| gid(i + a, j + b, k + d));
                let inside_count = g.iter().filter(|x| val(**x) < 0.0).count();
                if inside_count == 0 || inside_count == 8 {
                    continue;
                }
                for (t, pos_t) in TETS.iter().zip(positive) {
                    let ids = t.map(|n| g.get(n).copied().unwrap_or(0));
                    let ins = ids.iter().filter(|x| val(**x) < 0.0).count();
                    if ins == 0 || ins == 4 {
                        continue;
                    }
                    // Reorder the corners so the inside ones come first (the lone outside one
                    // first when three are inside), keeping the tetrahedron positive: in a
                    // positive (a, b, c, d) the triangle on edges ab, ac, ad faces away from a,
                    // and the quad ac, ad, bd, bc faces from a and b towards c and d.
                    let lone_out = ins == 3;
                    let first: Vec<usize> = ids.iter().copied().filter(|x| (val(*x) < 0.0) != lone_out).collect();
                    let rest: Vec<usize> = ids.iter().copied().filter(|x| (val(*x) < 0.0) == lone_out).collect();
                    let mut o: Vec<usize> = first.into_iter().chain(rest).collect();
                    // The parity of the reordering, from the positions the corners came from.
                    let place: Vec<usize> = o.iter().filter_map(|x| ids.iter().position(|y| y == x)).collect();
                    let inversions = (0..4).flat_map(|p| (p + 1..4).map(move |q| (p, q))).filter(|(p, q)| place.get(*p) > place.get(*q)).count();
                    if (inversions % 2 == 1) == pos_t {
                        o.swap(2, 3);
                    }
                    let &[a, b, c2, d] = o.as_slice() else { continue };
                    let mut poly = match ins {
                        1 | 3 => vec![cross(a, b, &mut pos), cross(a, c2, &mut pos), cross(a, d, &mut pos)],
                        _ => vec![cross(a, c2, &mut pos), cross(a, d, &mut pos), cross(b, d, &mut pos), cross(b, c2, &mut pos)],
                    };
                    if lone_out {
                        poly.reverse();
                    }
                    polys.push(Polygon::new(poly));
                    if polys.len() > MAX_RESULT_FACES {
                        return Err(OpError::TooLarge(polys.len()));
                    }
                }
            }
        }
    }
    let tris = rebuild(pos, polys)?;
    let (mesh, _) = crate::polyedit::quadrangulate(&tris, &[], 15.0)?;
    Ok((mesh, c))
}

/// One ball of a metaball object: its centre and the radius its influence reaches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ball {
    pub center: Vec3,
    pub radius: f32,
}

/// The metaball surface of `balls`: where the summed influence reaches `threshold` (0 to 1;
/// lower makes fatter blobs). `cell` is the grid spacing.
pub fn metaballs(balls: &[Ball], threshold: f32, cell: f32) -> Result<(PolyMesh, f32), OpError> {
    if balls.len() > MAX_INPUTS {
        return Err(OpError::Invalid(format!("at most {MAX_INPUTS} balls are used")));
    }
    let balls: Vec<Ball> = balls.iter().filter(|b| b.center.is_finite() && b.radius.is_finite() && b.radius > 1e-6).copied().collect();
    if balls.is_empty() {
        return Err(OpError::Invalid("metaballs need at least one ball inside".into()));
    }
    let t = if threshold.is_finite() { threshold.clamp(0.01, 0.99) } else { 0.3 };
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for b in &balls {
        lo = lo.min(b.center - Vec3::splat(b.radius));
        hi = hi.max(b.center + Vec3::splat(b.radius));
    }
    let margin = Vec3::splat(cell.abs().max((hi - lo).max_element() / 64.0) * 2.0);
    let field = move |p: Vec3| {
        let mut s = 0.0f32;
        for b in &balls {
            let q = (p - b.center).length_squared() / (b.radius * b.radius);
            if q < 1.0 {
                let w = 1.0 - q;
                s += w * w * w;
            }
        }
        t - s
    };
    surface_nets(lo - margin, hi + margin, cell, &field)
}

/// How a volume input combines with what came before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Union,
    Subtract,
    Intersect,
}

/// Signed distance to a closed mesh: negative inside.
struct Solid {
    bvh: TriBvh,
    lo: Vec3,
    hi: Vec3,
}

impl Solid {
    fn distance(&self, p: Vec3) -> f32 {
        let Some(hit) = self.bvh.closest(p) else { return f32::MAX };
        let inside = p.cmpge(self.lo).all() && p.cmple(self.hi).all() && self.inside(p);
        if inside { -hit.distance } else { hit.distance }
    }

    /// Crossings of a ray to +X (slightly tilted, so it misses edges), counted by stepping past
    /// each hit; an odd count is inside. At most 64 crossings are counted.
    fn inside(&self, p: Vec3) -> bool {
        let d = Vec3::new(1.0, 0.000_123, 0.000_071).normalize();
        let far = (self.hi - self.lo).length() * 2.0 + 1.0;
        let mut o = p;
        let mut count = 0u32;
        for _ in 0..64 {
            match self.bvh.ray(o, d, far) {
                Some((t, _)) => {
                    count += 1;
                    o += d * (t + 1e-5 * far);
                }
                None => break,
            }
        }
        count % 2 == 1
    }
}

/// The polynomial smooth minimum of `a` and `b` over a blend width `k` (0: the plain minimum).
pub fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// Closed meshes (in one space) combined as solids, each with how it joins the ones before it,
/// blended over `smooth`, and meshed with cells of about `cell`.
pub fn volume(inputs: &[(&PolyMesh, Blend)], smooth: f32, cell: f32) -> Result<(PolyMesh, f32), OpError> {
    if inputs.len() > MAX_INPUTS {
        return Err(OpError::Invalid(format!("at most {MAX_INPUTS} meshes are used")));
    }
    let k = if smooth.is_finite() { smooth.clamp(0.0, 1e4) } else { 0.0 };
    let mut solids: Vec<(Solid, Blend)> = Vec::with_capacity(inputs.len());
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (m, blend) in inputs {
        if m.face_count() == 0 {
            continue;
        }
        let (a, b) = m.bounds();
        if *blend == Blend::Union || solids.is_empty() {
            lo = lo.min(a);
            hi = hi.max(b);
        }
        solids.push((Solid { bvh: TriBvh::from_mesh(m, glam::Mat4::IDENTITY), lo: a, hi: b }, *blend));
    }
    if solids.is_empty() {
        return Err(OpError::Invalid("a volume needs a mesh with faces inside it".into()));
    }
    let margin = Vec3::splat(k + cell.abs().max((hi - lo).max_element() / 64.0) * 2.0);
    let field = move |p: Vec3| {
        let mut d = f32::MAX;
        for (i, (s, blend)) in solids.iter().enumerate() {
            let e = s.distance(p);
            d = if i == 0 {
                e
            } else {
                match blend {
                    Blend::Union => smooth_min(d, e, k),
                    Blend::Subtract => -smooth_min(-d, e, k),
                    Blend::Intersect => -smooth_min(-d, -e, k),
                }
            };
        }
        d
    };
    surface_nets(lo - margin, hi + margin, cell, &field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};

    fn signed_volume(m: &PolyMesh) -> f32 {
        let (tris, _) = m.triangulate();
        tris.iter().map(|[a, b, c]| m.position(*a).dot(m.position(*b).cross(m.position(*c))) / 6.0).sum()
    }

    #[test]
    fn a_sphere_field_meshes_into_a_closed_outward_ball() {
        let (m, c) = surface_nets(Vec3::splat(-1.5), Vec3::splat(1.5), 0.1, &|p: Vec3| p.length() - 1.0).unwrap();
        m.validate().unwrap();
        assert!((c - 0.1).abs() < 1e-6);
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
        assert!((0..m.face_count() as u32).all(|f| (3..=4).contains(&m.face_len(f))));
        let v = signed_volume(&m);
        let exact = 4.0 / 3.0 * std::f32::consts::PI;
        assert!(v > 0.0 && (v - exact).abs() / exact < 0.05, "{v} vs {exact}");
        for p in m.positions() {
            assert!((p.length() - 1.0).abs() < 0.06, "{p}");
        }
    }

    #[test]
    fn the_grid_is_capped_and_coarsened_to_fit() {
        let (n, c) = grid_for(Vec3::ZERO, Vec3::splat(100.0), 0.001);
        assert!(n.iter().product::<usize>() <= MAX_SAMPLES, "{n:?}");
        assert!(c > 0.001);
        let (n, _) = grid_for(Vec3::ZERO, Vec3::ONE, f32::NAN);
        assert!(n.iter().product::<usize>() <= MAX_SAMPLES);
    }

    #[test]
    fn two_metaballs_merge_when_close_and_split_when_far() {
        let near = [Ball { center: Vec3::ZERO, radius: 1.0 }, Ball { center: Vec3::X, radius: 1.0 }];
        let (m, _) = metaballs(&near, 0.3, 0.08).unwrap();
        assert!(closed(&m));
        assert_eq!(euler(&m), 2, "one blob");
        let far = [Ball { center: Vec3::ZERO, radius: 1.0 }, Ball { center: Vec3::X * 5.0, radius: 1.0 }];
        let (m, _) = metaballs(&far, 0.3, 0.08).unwrap();
        assert_eq!(euler(&m), 4, "two blobs");
        assert!(metaballs(&[], 0.3, 0.1).is_err());
    }

    #[test]
    fn a_cube_with_a_sphere_added_cut_and_blended() {
        let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        let mut ball = Primitive::Sphere { radius: 0.8, segments: 24, rings: 12 }.build().unwrap();
        ball.map_positions(|_, p| p + Vec3::ONE);
        let (union, _) = volume(&[(&cube, Blend::Union), (&ball, Blend::Union)], 0.0, 0.1).unwrap();
        let (cut, _) = volume(&[(&cube, Blend::Union), (&ball, Blend::Subtract)], 0.0, 0.1).unwrap();
        let (smooth, _) = volume(&[(&cube, Blend::Union), (&ball, Blend::Union)], 0.3, 0.1).unwrap();
        for (name, m) in [("union", &union), ("cut", &cut), ("smooth", &smooth)] {
            m.validate().unwrap();
            let open = (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count();
            assert!(closed(m), "{name}: {open} open edges of {}", m.edge_count());
        }
        let (vu, vc) = (signed_volume(&union), signed_volume(&cut));
        assert!(vc < 8.0 && vc > 6.0, "a bite out of 8: {vc}");
        assert!(vu > 8.0, "more than the cube: {vu}");
        assert!(signed_volume(&smooth) >= vu - 0.05, "the blend only adds");
        assert!(volume(&[], 0.0, 0.1).is_err());
    }
}
