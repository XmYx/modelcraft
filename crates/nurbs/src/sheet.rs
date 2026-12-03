//! Planar and birail surfaces.
//!
//! - **Planar**: a closed curve lying in one plane, and star-shaped around its centroid, bounds the
//!   ruled surface between the curve and that point (degree 1 across, the centre a pole). It lies
//!   in the plane and covers the region exactly once. An outline that is not star-shaped would
//!   fold over itself and needs a trimmed surface, which this does not make.
//! - **Birail**: the profile is placed at sections along two rails by a similarity map (a
//!   rotation, a uniform scale and a translation) that puts its first point on the first rail and
//!   its last point on the second, with the profile's plane facing along the rails' mean tangent;
//!   the surface is the loft through those sections ([`Surface::loft`]). An affine map moves the
//!   control points of a rational curve exactly, so every section is exact; between sections the
//!   surface is the loft's interpolation.
//!
//! The plane of a closed curve is found with Newell's method (M. E. Newell, R. G. Newell and
//! T. L. Sancha, "A solution to the hidden surface problem", *Proc. ACM Annual Conference*, 1972).

use glam::DVec3;

use crate::{Curve, NurbsError, Surface, bad, clamped_knots};

/// Most sections a birail places.
pub const MAX_BIRAIL_SECTIONS: usize = 256;

/// Samples taken along a curve to test it (closed, planar, star-shaped).
const SAMPLES: usize = 512;

fn samples(c: &Curve) -> Vec<DVec3> {
    let (lo, hi) = c.domain();
    (0..=SAMPLES).map(|i| c.point(lo + (hi - lo) * i as f64 / SAMPLES as f64)).collect()
}

/// Newell's normal of a closed polygon (not normalized; zero for a degenerate one).
fn newell(points: &[DVec3]) -> DVec3 {
    let mut n = DVec3::ZERO;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        n += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n
}

fn size_of(points: &[DVec3]) -> f64 {
    points.iter().fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9)
}

impl Surface {
    /// The flat surface inside a closed planar `curve` that is star-shaped around its centroid.
    pub fn planar(curve: &Curve) -> Result<Surface, NurbsError> {
        let s = samples(curve);
        let size = size_of(&s);
        let (first, last) = (s[0], s[SAMPLES]);
        if first.distance(last) > size * 1e-9 {
            return bad("a planar surface needs a closed curve");
        }
        let ring = &s[..SAMPLES];
        let Some(normal) = newell(ring).try_normalize() else { return bad("the curve encloses no area") };
        let centre = ring.iter().sum::<DVec3>() / ring.len() as f64;
        if ring.iter().any(|p| (*p - centre).dot(normal).abs() > size * 1e-7) {
            return bad("the curve does not lie in one plane");
        }
        // Star-shaped: seen from the centre, the curve always turns the same way.
        let turns = (0..ring.len()).map(|i| (ring[i] - centre).cross(ring[(i + 1) % ring.len()] - centre).dot(normal));
        if turns.into_iter().any(|t| t <= 0.0) {
            return bad("the outline is not star-shaped around its centre; it needs a trimmed surface, which is not supported yet");
        }
        let n = curve.points.len();
        let mut points = Vec::with_capacity(n * 2);
        let mut weights = Vec::with_capacity(n * 2);
        for (p, w) in curve.points.iter().zip(&curve.weights) {
            points.extend([*p, centre]);
            weights.extend([*w, *w]);
        }
        Surface::new((curve.degree, 1), (curve.knots.clone(), vec![0.0, 0.0, 1.0, 1.0]), (n, 2), points, weights)
    }

    /// `profile` carried along `rail_a` (where its first point goes) and `rail_b` (its last
    /// point), placed at `sections` evenly spaced parameters of the rails (at least 2) and lofted
    /// through with a cubic across.
    pub fn birail(profile: &Curve, rail_a: &Curve, rail_b: &Curve, sections: usize) -> Result<Surface, NurbsError> {
        let k = sections.clamp(2, MAX_BIRAIL_SECTIONS);
        let (p0, p1) = profile.domain();
        let (a, b) = (profile.point(p0), profile.point(p1));
        let span = b - a;
        let Some(x_p) = span.try_normalize() else { return bad("the profile's ends are the same point") };
        // The profile's frame: x between its ends, y the way it bulges (any direction across a
        // straight one), z = x × y, so that placing it is a rotation, never a mirror.
        let bulge = profile.points.iter().map(|q| *q - a).sum::<DVec3>() / profile.points.len() as f64;
        let mut y_p = bulge.reject_from(x_p).try_normalize().unwrap_or_else(|| x_p.any_orthonormal_vector());
        let mut z_p = x_p.cross(y_p);
        let (ra, rb) = (rail_a.normalized()?, rail_b.normalized()?);
        // Face the profile along the rails' start, so one drawn there keeps its shape.
        if z_p.dot(ra.eval(0.0).1 + rb.eval(0.0).1) < 0.0 {
            y_p = -y_p;
            z_p = -z_p;
        }
        let mut placed = Vec::with_capacity(k);
        for s in 0..k {
            let t = s as f64 / (k - 1) as f64;
            let ((pa, ta), (pb, tb)) = (ra.eval(t), rb.eval(t));
            let across = pb - pa;
            let Some(x) = across.try_normalize() else { return bad("the rails meet; the profile would shrink to a point") };
            let Some(z) = (ta + tb).reject_from(x).try_normalize() else {
                return bad("the rails run across each other here, so the profile has no direction to face");
            };
            let y = z.cross(x);
            let scale = across.length() / span.length();
            let points = profile
                .points
                .iter()
                .map(|q| {
                    let d = *q - a;
                    pa + (x * d.dot(x_p) + y * d.dot(y_p) + z * d.dot(z_p)) * scale
                })
                .collect();
            placed.push(Curve::new(profile.degree, profile.knots.clone(), points, profile.weights.clone())?);
        }
        Surface::loft(&placed, 3)
    }
}

/// A closed degree-1 curve through `corners` (the first repeated at the end).
pub fn polygon(corners: &[DVec3]) -> Result<Curve, NurbsError> {
    let mut points = corners.to_vec();
    if let Some(f) = corners.first() {
        points.push(*f);
    }
    let n = points.len();
    Curve::new(1, clamped_knots(n, 1), points, vec![1.0; n])
}
