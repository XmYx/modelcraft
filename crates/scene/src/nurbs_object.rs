//! NURBS surface objects: the shapes they start as, the edits they take (a control point and its
//! weight, a knot inserted along u or v) and their tessellation to a mesh within a tolerance.
//!
//! The surface itself is [`modelcraft_nurbs::Surface`], which checks every size and knot vector
//! when it is made or read back; everything here goes through it.

use glam::DVec3;
use modelcraft_nurbs::Curve;
pub use modelcraft_nurbs::{Curve as NurbsCurve, MAX_BIRAIL_SECTIONS, MAX_DEGREE, MAX_REBUILD_POINTS, NurbsError, Surface, project_curve};
pub use modelcraft_nurbs::{Edge as SurfaceEdge, Fillet, blend as blend_surfaces, fillet as fillet_surfaces};
use modelcraft_ops::{OpError, PolyMesh};
use serde::{Deserialize, Serialize};

/// Most faces a NURBS object's mesh has; a finer tolerance is coarsened to this, with a note.
pub const MAX_FACES: usize = 1 << 20;
/// The finest tolerance, as a share of the surface's size: finer would only cost time.
pub const MIN_RELATIVE_TOLERANCE: f64 = 1e-4;
/// The fewest segments per degree in each direction: the tolerance search only looks along grid
/// lines, so a coarser start could miss a bump between them (a flat patch with one point pulled up
/// has straight edges).
pub const MIN_SEGMENTS_PER_DEGREE: usize = 8;
/// The tolerance range in scene units.
pub const TOLERANCE_RANGE: (f32, f32) = (1e-4, 10.0);

/// The shape a NURBS object was made as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NurbsShape {
    #[default]
    Sphere,
    Cylinder,
    Torus,
    Patch,
    /// A blend between two surfaces' edges (made by `blend_nurbs`, not from the Create menu).
    Blend,
    /// A rolling-ball fillet between two surfaces (made by `fillet_nurbs`, not from the Create
    /// menu).
    Fillet,
}

impl NurbsShape {
    pub const ALL: [NurbsShape; 4] = [NurbsShape::Sphere, NurbsShape::Cylinder, NurbsShape::Torus, NurbsShape::Patch];

    /// The generator kind that makes this shape.
    pub fn kind(self) -> &'static str {
        match self {
            NurbsShape::Sphere => "nurbs_sphere",
            NurbsShape::Cylinder => "nurbs_cylinder",
            NurbsShape::Torus => "nurbs_torus",
            NurbsShape::Patch => "nurbs_patch",
            NurbsShape::Blend => "nurbs_blend",
            NurbsShape::Fillet => "nurbs_fillet",
        }
    }

    pub fn from_kind(kind: &str) -> Option<NurbsShape> {
        NurbsShape::ALL.into_iter().find(|s| s.kind() == kind)
    }

    /// The starting surface: a unit sphere and torus revolved around the Y axis, an open cylinder
    /// of radius 1 from y = -1 to 1, and a flat 2 × 2 bicubic patch on the XZ plane (4 × 4
    /// points). Closed shapes face outwards.
    pub fn surface(self) -> Result<Surface, NurbsError> {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        match self {
            NurbsShape::Blend => Err(NurbsError::Invalid("a blend is made between two surfaces".into())),
            NurbsShape::Fillet => Err(NurbsError::Invalid("a fillet is made between two surfaces".into())),
            NurbsShape::Sphere => {
                // A half circle from the south pole round +X to the north pole.
                let points = vec![DVec3::NEG_Y, DVec3::new(1.0, -1.0, 0.0), DVec3::X, DVec3::new(1.0, 1.0, 0.0), DVec3::Y];
                let profile = Curve::new(2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], points, vec![1.0, s, 1.0, s, 1.0])?;
                Surface::revolve(&profile, DVec3::ZERO, DVec3::Y, std::f64::consts::TAU)
            }
            NurbsShape::Cylinder => {
                let base = Curve::circle(DVec3::NEG_Y, DVec3::X, DVec3::NEG_Z, 1.0)?;
                Surface::extrude(&base, DVec3::Y * 2.0)
            }
            NurbsShape::Torus => {
                let tube = Curve::circle(DVec3::X, DVec3::X, DVec3::Y, 0.3)?;
                Surface::revolve(&tube, DVec3::ZERO, DVec3::Y, std::f64::consts::TAU)
            }
            NurbsShape::Patch => {
                let at = |i: usize| -1.0 + 2.0 * i as f64 / 3.0;
                let points = (0..4).flat_map(|i| (0..4).map(move |j| DVec3::new(at(j), 0.0, at(i)))).collect();
                let knots = modelcraft_nurbs::clamped_knots(4, 3);
                Surface::new((3, 3), (knots.clone(), knots), (4, 4), points, vec![1.0; 16])
            }
        }
    }
}

/// A parameter direction of a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnotDirection {
    #[default]
    U,
    V,
}

/// A kernel error as an operation error.
pub fn op_error(e: NurbsError) -> OpError {
    match e {
        NurbsError::Invalid(m) => OpError::Invalid(m),
        NurbsError::TooLarge(n) => OpError::TooLarge(n),
    }
}

/// `surface` with control point `index` (row-major, u then v) at `position` with `weight`.
pub fn set_point(surface: &Surface, index: usize, position: DVec3, weight: f64) -> Result<Surface, NurbsError> {
    let count = surface.points().len();
    if index >= count {
        return Err(NurbsError::Invalid(format!("the surface has {count} control points; there is no point {index}")));
    }
    let mut points = surface.points().to_vec();
    let mut weights = surface.weights().to_vec();
    points[index] = position;
    weights[index] = weight;
    let (k_u, k_v) = surface.knots();
    Surface::new(surface.degrees(), (k_u.to_vec(), k_v.to_vec()), surface.counts(), points, weights)
}

/// `surface` with one more knot along `direction` at `at` (0 to 1 across the parameter range):
/// every row of control points across that direction gets the knot, so the shape is unchanged
/// and there is one more row to edit.
pub fn insert_knot(surface: &Surface, direction: KnotDirection, at: f64) -> Result<Surface, NurbsError> {
    if !(at.is_finite() && at > 0.0 && at < 1.0) {
        return Err(NurbsError::Invalid("a knot goes strictly inside the surface (between 0 and 1)".into()));
    }
    let along_u = direction == KnotDirection::U;
    let (nu, nv) = surface.counts();
    let (pu, pv) = surface.degrees();
    let (k_u, k_v) = surface.knots();
    let ((u0, u1), (v0, v1)) = surface.domain();
    let grow = if along_u { (nu + 1).checked_mul(nv) } else { nu.checked_mul(nv + 1) };
    match grow {
        Some(n) if n <= modelcraft_nurbs::MAX_POINTS => {}
        _ => return Err(NurbsError::TooLarge(grow.unwrap_or(usize::MAX))),
    }
    // Along u there is one curve per v index, and the other way round.
    let (lines, along, degree, knots, t) = if along_u { (nv, nu, pu, k_u, u0 + (u1 - u0) * at) } else { (nu, nv, pv, k_v, v0 + (v1 - v0) * at) };
    let index = |line: usize, k: usize| if along_u { k * nv + line } else { line * nv + k };
    let mut curves = Vec::with_capacity(lines);
    for line in 0..lines {
        let pts = (0..along).map(|k| surface.points()[index(line, k)]).collect();
        let wts = (0..along).map(|k| surface.weights()[index(line, k)]).collect();
        let c = Curve::new(degree, knots.to_vec(), pts, wts)?.insert_knot(t, 1)?;
        if c.points().len() == along {
            return Err(NurbsError::Invalid(format!("that knot is already there {degree} times, as often as the degree allows")));
        }
        curves.push(c);
    }
    let new_knots = curves.first().map(|c| c.knots().to_vec()).unwrap_or_default();
    let (cu, cv) = if along_u { (nu + 1, nv) } else { (nu, nv + 1) };
    let mut points = vec![DVec3::ZERO; cu * cv];
    let mut weights = vec![1.0; cu * cv];
    for (line, c) in curves.iter().enumerate() {
        for (k, (p, w)) in c.points().iter().zip(c.weights()).enumerate() {
            let i = if along_u { k * cv + line } else { line * cv + k };
            if let (Some(pp), Some(ww)) = (points.get_mut(i), weights.get_mut(i)) {
                *pp = *p;
                *ww = *w;
            }
        }
    }
    let knots = if along_u { (new_knots, k_v.to_vec()) } else { (k_u.to_vec(), new_knots) };
    Surface::new((pu, pv), knots, (cu, cv), points, weights)
}

/// The mesh of `surface` within `tolerance` of it (no finer than [`MIN_RELATIVE_TOLERANCE`] of
/// its size, no more than [`MAX_FACES`] faces, at least [`MIN_SEGMENTS_PER_DEGREE`] segments per
/// degree each way), with a note when it had to be coarsened.
pub fn tessellate(surface: &Surface, tolerance: f32) -> Result<(PolyMesh, Vec<String>), OpError> {
    let (su, sv, notes) = grid_size(surface, tolerance);
    let mesh = surface.mesh(su, sv).map_err(op_error)?;
    Ok((mesh, notes))
}

/// The grid an untrimmed mesh of `surface` within `tolerance` uses: segments along u and v (see
/// [`tessellate`]), with a note when it had to be coarsened.
pub fn grid_size(surface: &Surface, tolerance: f32) -> (usize, usize, Vec<String>) {
    let size = surface.points().iter().fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9);
    let tol = f64::from(tolerance).max(size * MIN_RELATIVE_TOLERANCE);
    let (fit_u, fit_v) = surface.segments_for(tol);
    let (pu, pv) = surface.degrees();
    let max = modelcraft_nurbs::MAX_SEGMENTS;
    let (mut su, mut sv) = (fit_u.max(pu * MIN_SEGMENTS_PER_DEGREE).min(max), fit_v.max(pv * MIN_SEGMENTS_PER_DEGREE).min(max));
    let mut notes = Vec::new();
    while su * sv > MAX_FACES {
        if su >= sv {
            su = su.div_ceil(2);
        } else {
            sv = sv.div_ceil(2);
        }
        if notes.is_empty() {
            notes.push(format!("the tolerance would need more than {MAX_FACES} faces; the mesh is coarser"));
        }
    }
    (su, sv, notes)
}

// ---------------------------------------------------------------- curves

/// The spline kinds that make a NURBS curve: an exact circle of radius 1 on the XZ plane, and a
/// free cubic through five control points.
pub const CURVE_KINDS: [&str; 2] = ["nurbs_circle", "nurbs_curve"];

/// The tolerance a new NURBS curve is sampled to.
pub const CURVE_TOLERANCE: f32 = 0.002;

/// Fewest samples per degree in each knot span of a curve (see [`MIN_SEGMENTS_PER_DEGREE`]).
pub const MIN_SAMPLES_PER_DEGREE: usize = 8;

/// The starting curve of a NURBS spline kind.
pub fn curve_of(kind: &str) -> Option<Curve> {
    match kind {
        "nurbs_circle" => Curve::circle(DVec3::ZERO, DVec3::X, DVec3::NEG_Z, 1.0).ok(),
        "nurbs_curve" => {
            let points =
                vec![DVec3::new(-2.0, 0.0, 0.0), DVec3::new(-1.0, 0.0, -1.0), DVec3::new(0.0, 0.0, 1.0), DVec3::new(1.0, 0.0, -1.0), DVec3::new(2.0, 0.0, 0.0)];
            Curve::from_points(points, 3).ok()
        }
        _ => None,
    }
}

/// `curve` with control point `index` at `position` with `weight`.
pub fn curve_set_point(curve: &Curve, index: usize, position: DVec3, weight: f64) -> Result<Curve, NurbsError> {
    let count = curve.points().len();
    if index >= count {
        return Err(NurbsError::Invalid(format!("the curve has {count} control points; there is no point {index}")));
    }
    let mut points = curve.points().to_vec();
    let mut weights = curve.weights().to_vec();
    points[index] = position;
    weights[index] = weight;
    Curve::new(curve.degree(), curve.knots().to_vec(), points, weights)
}

/// `curve` with one more knot at `at` (0 to 1 across its range): the same shape, one more point.
pub fn curve_insert_knot(curve: &Curve, at: f64) -> Result<Curve, NurbsError> {
    if !(at.is_finite() && at > 0.0 && at < 1.0) {
        return Err(NurbsError::Invalid("a knot goes strictly inside the curve (between 0 and 1)".into()));
    }
    let (lo, hi) = curve.domain();
    let more = curve.insert_knot(lo + (hi - lo) * at, 1)?;
    if more.points().len() == curve.points().len() {
        return Err(NurbsError::Invalid(format!("that knot is already there {} times, as often as the degree allows", curve.degree())));
    }
    Ok(more)
}

/// The same control points and weights at another degree, with evenly spaced knots (1 to one
/// less than the point count): a higher degree is smoother and further from the points.
pub fn curve_with_degree(curve: &Curve, degree: usize) -> Result<Curve, NurbsError> {
    let n = curve.points().len();
    if degree == 0 || degree >= n || degree > modelcraft_nurbs::MAX_DEGREE {
        return Err(NurbsError::Invalid(format!("{n} control points take a degree from 1 to {}", (n - 1).min(modelcraft_nurbs::MAX_DEGREE))));
    }
    Curve::new(degree, modelcraft_nurbs::clamped_knots(n, degree), curve.points().to_vec(), curve.weights().to_vec())
}

/// Points along `curve` within `tolerance` of it (no finer than [`MIN_RELATIVE_TOLERANCE`] of its
/// size, at least [`MIN_SAMPLES_PER_DEGREE`] per degree in each knot span, at most the kernel's
/// [`modelcraft_nurbs::MAX_SEGMENTS`] pieces), and whether it closes on itself (the last point,
/// then dropped, is the first).
pub fn curve_samples(curve: &Curve, tolerance: f32) -> (Vec<DVec3>, bool) {
    let size = curve.points().iter().fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9);
    let tol = f64::from(tolerance).max(size * MIN_RELATIVE_TOLERANCE);
    let mut points = curve.polyline(tol);
    let mut spans = curve.knots().to_vec();
    spans.dedup();
    let floor = (spans.len().saturating_sub(1).max(1) * curve.degree() * MIN_SAMPLES_PER_DEGREE).min(modelcraft_nurbs::MAX_SEGMENTS);
    if points.len() < floor + 1 {
        let (lo, hi) = curve.domain();
        points = (0..=floor).map(|i| curve.point(lo + (hi - lo) * i as f64 / floor as f64)).collect();
    }
    let closed = points.len() > 2 && points.first().zip(points.last()).is_some_and(|(a, b)| a.distance(*b) <= size * 1e-9);
    if closed {
        points.pop();
    }
    (points, closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(m: &PolyMesh) -> f32 {
        let mut v = 0.0;
        for f in 0..m.face_count() as u32 {
            let p: Vec<glam::Vec3> = m.face_vertices(f).map(|i| m.position(i)).collect();
            for k in 1..p.len().saturating_sub(1) {
                v += p[0].dot(p[k].cross(p[k + 1])) / 6.0;
            }
        }
        v
    }

    #[test]
    fn shapes_are_closed_where_they_should_be_and_face_outwards() {
        let sphere = tessellate(&NurbsShape::Sphere.surface().unwrap(), 0.001).unwrap().0;
        let v = volume(&sphere);
        assert!((v - 4.0 / 3.0 * std::f32::consts::PI).abs() < 0.02, "sphere volume {v}");
        let torus = tessellate(&NurbsShape::Torus.surface().unwrap(), 0.001).unwrap().0;
        let t = volume(&torus);
        let exact = 2.0 * std::f32::consts::PI.powi(2) * 0.09;
        assert!((t - exact).abs() < 0.02, "torus volume {t} vs {exact}");
        // The open cylinder's normals point away from its axis.
        let c = NurbsShape::Cylinder.surface().unwrap();
        let (n, p) = (c.normal(0.1, 0.5), c.point(0.1, 0.5));
        assert!(n.dot(DVec3::new(p.x, 0.0, p.z)) > 0.9, "{n} at {p}");
        let patch = NurbsShape::Patch.surface().unwrap();
        assert_eq!(patch.counts(), (4, 4));
        assert!(patch.normal(0.5, 0.5).y.abs() > 0.99);
        for s in NurbsShape::ALL {
            assert_eq!(NurbsShape::from_kind(s.kind()), Some(s));
        }
    }

    #[test]
    fn moving_a_point_and_inserting_knots_change_or_keep_the_shape_as_asked() {
        let patch = NurbsShape::Patch.surface().unwrap();
        let raised = set_point(&patch, 5, DVec3::new(-1.0 / 3.0, 1.0, -1.0 / 3.0), 2.0).unwrap();
        assert!(raised.point(0.4, 0.4).y > 0.1);
        assert!(set_point(&patch, 16, DVec3::ZERO, 1.0).is_err());
        assert!(set_point(&patch, 0, DVec3::ZERO, 0.0).is_err(), "weights stay positive");
        assert!(set_point(&patch, 0, DVec3::NAN, 1.0).is_err());
        for dir in [KnotDirection::U, KnotDirection::V] {
            let more = insert_knot(&raised, dir, 0.3).unwrap();
            let (a, b) = (raised.counts(), more.counts());
            assert_eq!(a.0 * a.1 + if dir == KnotDirection::U { a.1 } else { a.0 }, b.0 * b.1);
            for (u, v) in [(0.1, 0.2), (0.35, 0.9), (0.7, 0.45)] {
                assert!(raised.point(u, v).distance(more.point(u, v)) < 1e-9, "{dir:?} at {u},{v}");
            }
        }
        assert!(insert_knot(&patch, KnotDirection::U, 0.0).is_err());
        assert!(insert_knot(&patch, KnotDirection::U, f64::NAN).is_err());
        // A cubic takes the same knot three times, then refuses.
        let mut s = patch;
        for _ in 0..3 {
            s = insert_knot(&s, KnotDirection::V, 0.5).unwrap();
        }
        assert!(insert_knot(&s, KnotDirection::V, 0.5).is_err());
    }

    #[test]
    fn a_tiny_tolerance_is_bounded() {
        let sphere = NurbsShape::Sphere.surface().unwrap();
        let (fine, _) = tessellate(&sphere, 0.0).unwrap();
        assert!(fine.face_count() <= MAX_FACES);
        let (coarse, _) = tessellate(&sphere, 0.5).unwrap();
        assert!(coarse.face_count() < fine.face_count());
    }

    #[test]
    fn curves_sample_close_and_edit_without_breaking() {
        let circle = curve_of("nurbs_circle").unwrap();
        let (pts, closed) = curve_samples(&circle, 0.001);
        assert!(closed, "a circle closes");
        assert!(pts.iter().all(|p| (p.length() - 1.0).abs() < 1e-9 && p.y.abs() < 1e-12), "on the unit circle");
        assert!(pts.len() >= 2 * 4 * MIN_SAMPLES_PER_DEGREE);
        let free = curve_of("nurbs_curve").unwrap();
        let (open, closed) = curve_samples(&free, 0.001);
        assert!(!closed);
        assert_eq!(open.first().copied(), Some(DVec3::new(-2.0, 0.0, 0.0)));
        assert!(open.len() <= modelcraft_nurbs::MAX_SEGMENTS + 1);
        // A point, a knot and a degree.
        let up = curve_set_point(&free, 2, DVec3::new(0.0, 1.0, 1.0), 3.0).unwrap();
        assert!(up.point(0.5).y > 0.3);
        assert!(curve_set_point(&free, 5, DVec3::ZERO, 1.0).is_err());
        assert!(curve_set_point(&free, 0, DVec3::ZERO, f64::NAN).is_err());
        let more = curve_insert_knot(&up, 0.3).unwrap();
        assert_eq!(more.points().len(), 6);
        for u in [0.1, 0.42, 0.77] {
            assert!(more.point(u).distance(up.point(u)) < 1e-9);
        }
        assert!(curve_insert_knot(&up, 1.0).is_err());
        let linear = curve_with_degree(&free, 1).unwrap();
        assert!(linear.point(0.25).distance(DVec3::new(-1.0, 0.0, -1.0)) < 1e-9, "degree 1 passes through the points");
        assert!(curve_with_degree(&free, 5).is_err() && curve_with_degree(&free, 0).is_err());
        assert!(curve_of("nope").is_none());
    }
}
