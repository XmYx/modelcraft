//! Trimmed NURBS objects: closed curves in a surface's parameters (u, v) that cut it, each the
//! outline of what is kept or a hole in it, and the mesh of what is kept.
//!
//! A trim curve lives in the parameter plane, so its image lies on the surface exactly and moves
//! with it when its control points change. The kept region is told apart by nesting (a loop
//! inside an outline is a hole, a loop inside a hole an outline again); when every trim is a hole,
//! the surface's own edge is the outline.
//!
//! The mesh is marching triangles over the surface's tessellation grid (the size an untrimmed mesh
//! would use) in parameter space: each grid point is kept or cut (even–odd inside the trim loops,
//! or outside them all when every trim is a hole); a cell with every corner kept stays a quad, any
//! other is split into two triangles, each keeping its kept corners and the points where a trim
//! crosses its edges (one point per grid edge, shared by the cells on both sides, so the mesh has
//! no gaps). Every face is at most a cell, so the trimmed mesh follows a curved surface as closely
//! as an untrimmed one; a trim that dips into a cell and out through the same edge is cut straight
//! across there. Every point is then placed on the surface, and points that land on the same place
//! (a pole, a seam) are joined.

use std::collections::HashMap;

use glam::{DVec2, DVec3, Vec2, Vec3};
use modelcraft_mesh::Polygon;
use modelcraft_nurbs::{Curve, Surface};
use modelcraft_ops::{OpError, PolyMesh};
use serde::{Deserialize, Serialize};

use crate::nurbs_object;

/// Most trims on one object.
pub const MAX_TRIMS: usize = 64;

/// One trim: a closed curve in the surface's parameters (z = 0), the outline of a kept region or
/// a hole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trim {
    pub uv: Curve,
    #[serde(default)]
    pub hole: bool,
}

/// Points along a trim in grid units (a cell is 1 × 1), at most about half a cell apart, without
/// the closing repeat.
fn loop_points(trim: &Trim, to_grid: &dyn Fn(DVec2) -> DVec2) -> Vec<DVec2> {
    let (lo, hi) = trim.uv.domain();
    let at = |t: f64| to_grid(trim.uv.point(t).truncate());
    let rough: f64 = (0..256).map(|i| at(lo + (hi - lo) * i as f64 / 256.0).distance(at(lo + (hi - lo) * (i + 1) as f64 / 256.0))).sum();
    let n = ((rough * 2.0).ceil() as usize).clamp(16, 8192);
    let mut pts: Vec<DVec2> = (0..n).map(|i| at(lo + (hi - lo) * i as f64 / n as f64)).collect();
    pts.dedup_by(|a, b| a.distance(*b) < 1e-9);
    pts
}

/// The mesh of `surface` cut by `trims`, within `tolerance` (as [`nurbs_object::tessellate`]).
pub fn tessellate_trimmed(surface: &Surface, trims: &[Trim], tolerance: f32) -> Result<(PolyMesh, Vec<String>), OpError> {
    if trims.is_empty() {
        return nurbs_object::tessellate(surface, tolerance);
    }
    if trims.len() > MAX_TRIMS {
        return Err(OpError::Invalid(format!("at most {MAX_TRIMS} trims on one surface")));
    }
    let (su, sv, notes) = nurbs_object::grid_size(surface, tolerance);
    Ok((trimmed_grid(surface, trims, su, sv)?, notes))
}

/// The trimmed mesh on an `su × sv` grid (marching triangles over the grid).
fn trimmed_grid(surface: &Surface, trims: &[Trim], su: usize, sv: usize) -> Result<PolyMesh, OpError> {
    let ((u0, u1), (v0, v1)) = surface.domain();
    let to_grid = |q: DVec2| DVec2::new((q.x - u0) / (u1 - u0) * su as f64, (q.y - v0) / (v1 - v0) * sv as f64);
    let to_param = |g: DVec2| (u0 + (u1 - u0) * g.x / su as f64, v0 + (v1 - v0) * g.y / sv as f64);
    let loops: Vec<Vec<DVec2>> = trims.iter().map(|t| loop_points(t, &to_grid)).filter(|l| l.len() >= 3).collect();
    let only_holes = trims.iter().all(|t| t.hole);
    // Every loop segment, by the cells its box touches.
    let mut segments: Vec<(DVec2, DVec2)> = Vec::new();
    let mut by_cell: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for l in &loops {
        for (k, a) in l.iter().enumerate() {
            let b = l[(k + 1) % l.len()];
            let (lo, hi) = (a.min(b).floor(), a.max(b).floor());
            for j in lo.y as i64..=hi.y as i64 {
                for i in lo.x as i64..=hi.x as i64 {
                    by_cell.entry((i, j)).or_default().push(segments.len());
                }
            }
            segments.push((*a, b));
        }
    }
    // Which grid points are kept: even–odd inside the loops (outside them all when only holes).
    let (nx, ny) = (su + 1, sv + 1);
    let mut kept = vec![false; nx * ny];
    let mut xs: Vec<f64> = Vec::new();
    for j in 0..ny {
        // A hair above the grid line, so a loop point exactly on it is counted once.
        let y = j as f64 + 1e-9;
        xs.clear();
        for (a, b) in &segments {
            if (a.y <= y) != (b.y <= y) {
                xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
            }
        }
        xs.sort_by(f64::total_cmp);
        for i in 0..nx {
            let x = i as f64 + 1e-9;
            let inside = xs.iter().filter(|c| **c < x).count() % 2 == 1;
            kept[j * nx + i] = inside != only_holes;
        }
    }
    let is_kept = |i: usize, j: usize| kept.get(j * nx + i).copied().unwrap_or(false);
    // Points: grid points by (i, j); a crossing by the grid edge it lies on.
    let mut positions: Vec<DVec3> = Vec::new();
    let mut params: Vec<DVec2> = Vec::new();
    let mut grid_index: HashMap<(usize, usize), u32> = HashMap::new();
    let mut cross_index: HashMap<((usize, usize), (usize, usize)), u32> = HashMap::new();
    let place = |g: DVec2, positions: &mut Vec<DVec3>, params: &mut Vec<DVec2>| -> u32 {
        let (u, v) = to_param(g);
        positions.push(surface.point(u, v));
        params.push(DVec2::new(g.x / su as f64, g.y / sv as f64));
        (positions.len() - 1) as u32
    };
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for j in 0..sv {
        for i in 0..su {
            let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let states = corners.map(|(a, b)| is_kept(a, b));
            if states.iter().all(|s| !s) {
                continue;
            }
            let mut grid = |c: (usize, usize), positions: &mut Vec<DVec3>, params: &mut Vec<DVec2>| -> u32 {
                *grid_index.entry(c).or_insert_with(|| place(DVec2::new(c.0 as f64, c.1 as f64), positions, params))
            };
            if states.iter().all(|s| *s) {
                faces.push(corners.iter().map(|c| grid(*c, &mut positions, &mut params)).collect());
                continue;
            }
            // Two triangles along the diagonal, each kept corners plus its edges' crossings.
            for tri in [[corners[0], corners[1], corners[2]], [corners[0], corners[2], corners[3]]] {
                let mut face: Vec<u32> = Vec::with_capacity(5);
                for e in 0..3 {
                    let (a, b) = (tri[e], tri[(e + 1) % 3]);
                    let (ka, kb) = (is_kept(a.0, a.1), is_kept(b.0, b.1));
                    if ka {
                        face.push(grid(a, &mut positions, &mut params));
                    }
                    if ka != kb {
                        let key = if a <= b { (a, b) } else { (b, a) };
                        let id = match cross_index.get(&key) {
                            Some(id) => *id,
                            None => {
                                let (pa, pb) = (DVec2::new(a.0 as f64, a.1 as f64), DVec2::new(b.0 as f64, b.1 as f64));
                                let at = crossing(pa, pb, &segments, &by_cell, (i as i64, j as i64)).unwrap_or((pa + pb) * 0.5);
                                let id = place(at, &mut positions, &mut params);
                                cross_index.insert(key, id);
                                id
                            }
                        };
                        face.push(id);
                    }
                }
                if face.len() >= 3 {
                    faces.push(face);
                }
            }
        }
    }
    if faces.is_empty() {
        return Err(OpError::Invalid("the trims leave nothing of the surface".into()));
    }
    weld(&positions, &params, faces)
}

/// Where the grid edge from `a` to `b` crosses a trim segment near cell `cell`, if one does.
fn crossing(a: DVec2, b: DVec2, segments: &[(DVec2, DVec2)], by_cell: &HashMap<(i64, i64), Vec<usize>>, cell: (i64, i64)) -> Option<DVec2> {
    let d = b - a;
    let mut best: Option<(f64, DVec2)> = None;
    for dj in -1..=1 {
        for di in -1..=1 {
            for &s in by_cell.get(&(cell.0 + di, cell.1 + dj)).map(Vec::as_slice).unwrap_or(&[]) {
                let (p, q) = segments[s];
                let e = q - p;
                let den = d.perp_dot(e);
                if den.abs() < 1e-18 {
                    continue;
                }
                let t = (p - a).perp_dot(e) / den;
                let w = (p - a).perp_dot(d) / den;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&w) && best.is_none_or(|(bt, _)| t < bt) {
                    best = Some((t, a + d * t));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

/// The mesh, with points that land on the same place joined and faces that collapse dropped.
fn weld(positions: &[DVec3], params: &[DVec2], faces: Vec<Vec<u32>>) -> Result<PolyMesh, OpError> {
    let size = positions.iter().fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9);
    let cell = size * 1e-9;
    let mut index: HashMap<[i64; 3], u32> = HashMap::new();
    let mut out: Vec<Vec3> = Vec::new();
    let remap: Vec<u32> = positions
        .iter()
        .map(|p| {
            let key = [(p.x / cell).round() as i64, (p.y / cell).round() as i64, (p.z / cell).round() as i64];
            *index.entry(key).or_insert_with(|| {
                out.push(p.as_vec3());
                (out.len() - 1) as u32
            })
        })
        .collect();
    let mut polys = Vec::with_capacity(faces.len());
    for f in faces {
        let mut verts: Vec<u32> = Vec::with_capacity(f.len());
        let mut uvs: Vec<Vec2> = Vec::with_capacity(f.len());
        for k in f {
            let v = remap.get(k as usize).copied().unwrap_or(0);
            if !verts.contains(&v) {
                verts.push(v);
                uvs.push(params.get(k as usize).map_or(Vec2::ZERO, |q| q.as_vec2()));
            }
        }
        if verts.len() >= 3 {
            let mut p = Polygon::new(verts);
            p.uvs = Some(uvs);
            polys.push(p);
        }
    }
    PolyMesh::build(out, polys).map(|(m, _)| m).map_err(|e| OpError::Invalid(format!("the trimmed mesh is not valid: {e}")))
}

/// A trim from a closed curve in the surface's parameters, checked closed and within the range.
pub fn trim_of(surface: &Surface, uv: Curve, hole: bool) -> Result<Trim, OpError> {
    let (lo, hi) = uv.domain();
    let ((u0, u1), (v0, v1)) = surface.domain();
    let span = (u1 - u0) + (v1 - v0);
    if uv.point(lo).distance(uv.point(hi)) > span * 1e-6 {
        return Err(OpError::Invalid("a trim must be a closed curve".into()));
    }
    // The curve itself, not its control points (which may overshoot the range a little).
    let pad = span * 1e-6;
    let outside = (0..=256)
        .map(|i| uv.point(lo + (hi - lo) * f64::from(i) / 256.0))
        .any(|p| p.x < u0 - pad || p.x > u1 + pad || p.y < v0 - pad || p.y > v1 + pad || p.z.abs() > pad);
    if outside {
        return Err(OpError::Invalid("a trim must lie within the surface".into()));
    }
    Ok(Trim { uv, hole })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs_object::NurbsShape;

    fn area(m: &PolyMesh) -> f64 {
        let mut a = 0.0;
        for f in 0..m.face_count() as u32 {
            let p: Vec<Vec3> = m.face_vertices(f).map(|i| m.position(i)).collect();
            for k in 1..p.len().saturating_sub(1) {
                a += f64::from((p[k] - p[0]).cross(p[k + 1] - p[0]).length()) * 0.5;
            }
        }
        a
    }

    fn ring(r: f64) -> Curve {
        Curve::circle(DVec3::new(0.5, 0.5, 0.0), DVec3::X, DVec3::Y, r).unwrap()
    }

    #[test]
    fn holes_and_outlines_cut_a_flat_patch_to_the_right_area() {
        // The patch is 2 × 2 m over parameters 0 to 1: a parameter radius of 0.25 is 0.5 m.
        let patch = NurbsShape::Patch.surface().unwrap();
        let hole = vec![trim_of(&patch, ring(0.25), true).unwrap()];
        let (m, _) = tessellate_trimmed(&patch, &hole, 0.002).unwrap();
        let want = 4.0 - std::f64::consts::PI * 0.25;
        assert!((area(&m) - want).abs() < 0.01, "with a hole: {} vs {want}", area(&m));
        let outline = vec![trim_of(&patch, ring(0.4), false).unwrap()];
        let (m, _) = tessellate_trimmed(&patch, &outline, 0.002).unwrap();
        let want = std::f64::consts::PI * 0.8 * 0.8;
        assert!((area(&m) - want).abs() < 0.01, "an outline: {} vs {want}", area(&m));
        // An outline with a hole inside it: a washer.
        let washer = vec![trim_of(&patch, ring(0.4), false).unwrap(), trim_of(&patch, ring(0.2), true).unwrap()];
        let (m, _) = tessellate_trimmed(&patch, &washer, 0.002).unwrap();
        let want = std::f64::consts::PI * (0.64 - 0.16);
        assert!((area(&m) - want).abs() < 0.01, "a washer: {} vs {want}", area(&m));
    }

    #[test]
    fn a_shape_no_planar_fill_takes_is_cut_out_exactly() {
        // A C shape (its centre in the notch): planar surfaces refuse it, a trim does not.
        let c = [(0.1, 0.1), (0.9, 0.1), (0.9, 0.35), (0.35, 0.35), (0.35, 0.65), (0.9, 0.65), (0.9, 0.9), (0.1, 0.9)];
        let shape = modelcraft_nurbs::polygon(&c.map(|(x, y)| DVec3::new(x, y, 0.0))).unwrap();
        let patch = NurbsShape::Patch.surface().unwrap();
        let (m, _) = tessellate_trimmed(&patch, &[trim_of(&patch, shape, false).unwrap()], 0.002).unwrap();
        let uv_area = 0.8 * 0.8 - 0.55 * 0.3;
        assert!((area(&m) - 4.0 * uv_area).abs() < 0.01, "{} vs {}", area(&m), 4.0 * uv_area);
    }

    #[test]
    fn a_trimmed_curved_surface_stays_on_it_and_bad_trims_are_refused() {
        let sphere = NurbsShape::Sphere.surface().unwrap();
        let (m, _) = tessellate_trimmed(&sphere, &[trim_of(&sphere, ring(0.2), true).unwrap()], 0.002).unwrap();
        assert!(m.face_count() > 100);
        assert!(m.positions().iter().all(|p| (p.length() - 1.0).abs() < 1e-4), "every point on the sphere");
        let (full, _) = nurbs_object::tessellate(&sphere, 0.002).unwrap();
        assert!(area(&m) < area(&full) - 0.05, "the hole takes some away");
        let open = Curve::line(DVec3::new(0.2, 0.2, 0.0), DVec3::new(0.8, 0.8, 0.0)).unwrap();
        assert!(trim_of(&sphere, open, true).is_err(), "open");
        assert!(trim_of(&sphere, Curve::circle(DVec3::new(0.5, 0.5, 0.0), DVec3::X, DVec3::Y, 0.7).unwrap(), true).is_err(), "outside");
        assert!(tessellate_trimmed(&sphere, &vec![trim_of(&sphere, ring(0.1), true).unwrap(); MAX_TRIMS + 1], 0.01).is_err());
    }
}
