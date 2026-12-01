//! Offset and outline: a curve moved sideways by a distance in its own plane, and a closed
//! outline around a curve (an open curve becomes one closed band; a closed one a ring of two).
//!
//! Curves are flattened first (adaptive tessellation), so the results are polylines. Corners are
//! mitred; a corner sharper than the miter limit is bevelled with two points instead. The plane is
//! the curve's own (its Newell normal), or the XY plane for a straight line. Offsets larger than
//! a curve's local radius make loops; they are kept as drawn (a 2D union cleans them up).

use glam::Vec3;

use crate::{MAX_KNOTS, Polyline, Segment, Spline, SplineError, Tessellation};

/// A corner whose miter would reach further than this many times the distance is bevelled.
pub const MITER_LIMIT: f32 = 4.0;
/// Largest offset distance accepted (in either direction).
pub const MAX_DISTANCE: f32 = 1.0e5;

/// The normal of the plane a polyline lies in: the Newell normal of a closed one, else the
/// plane through the chord and the farthest point, else +Z.
pub fn plane_normal(points: &[Vec3], closed: bool) -> Vec3 {
    let n = points.len();
    let mut sum = Vec3::ZERO;
    for (i, p) in points.iter().enumerate() {
        let q = points.get((i + 1) % n.max(1)).copied().unwrap_or(*p);
        sum += Vec3::new((p.y - q.y) * (p.z + q.z), (p.z - q.z) * (p.x + q.x), (p.x - q.x) * (p.y + q.y));
    }
    if closed && sum.length_squared() > 1e-12 {
        return sum.normalize();
    }
    let (Some(a), Some(b)) = (points.first(), points.last()) else { return Vec3::Z };
    let chord = *b - *a;
    let far = points.iter().map(|p| chord.cross(*p - *a)).max_by(|x, y| x.length_squared().total_cmp(&y.length_squared())).unwrap_or(Vec3::ZERO);
    if far.length_squared() > 1e-12 {
        // Keep the side +Z looks from when the curve lies in a plane facing it.
        return if far.z < 0.0 { -far.normalize() } else { far.normalize() };
    }
    if chord.cross(Vec3::Z).length_squared() > 1e-12 { Vec3::Z } else { Vec3::Y }
}

/// The points of `line` moved `distance` to its left (seen from the side `normal` points to).
pub fn offset_points(line: &Polyline, distance: f32, normal: Vec3) -> Vec<Vec3> {
    let pts = &line.points;
    let n = pts.len();
    if n < 2 {
        return pts.clone();
    }
    let left = |a: Vec3, b: Vec3| normal.cross(b - a).normalize_or_zero();
    let mut out = Vec::with_capacity(n + n / 4);
    for i in 0..n {
        let Some(&p) = pts.get(i) else { continue };
        let prev = if i > 0 {
            pts.get(i - 1).copied()
        } else if line.closed {
            pts.last().copied()
        } else {
            None
        };
        let next = if i + 1 < n {
            pts.get(i + 1).copied()
        } else if line.closed {
            pts.first().copied()
        } else {
            None
        };
        match (prev, next) {
            (Some(a), Some(b)) => {
                let (n1, n2) = (left(a, p), left(p, b));
                let mid = (n1 + n2).normalize_or_zero();
                let cos = mid.dot(n1);
                if mid == Vec3::ZERO || cos < 1.0 / MITER_LIMIT {
                    // Too sharp (or turning back): bevel.
                    out.push(p + n1 * distance);
                    out.push(p + n2 * distance);
                } else {
                    out.push(p + mid * (distance / cos));
                }
            }
            (None, Some(b)) => out.push(p + left(p, b) * distance),
            (Some(a), None) => out.push(p + left(a, p) * distance),
            (None, None) => out.push(p),
        }
    }
    out
}

fn check(distance: f32) -> Result<f32, SplineError> {
    if !distance.is_finite() || distance.abs() > MAX_DISTANCE {
        return Err(SplineError::Invalid(format!("the distance must be a number within ±{MAX_DISTANCE}")));
    }
    Ok(distance)
}

fn fits(segments: &[Segment]) -> Result<(), SplineError> {
    let total: usize = segments.iter().map(|s| s.knots.len()).sum();
    if total > MAX_KNOTS { Err(SplineError::TooManyKnots(total)) } else { Ok(()) }
}

impl Spline {
    /// Every segment moved `distance` sideways (to its left in its plane; negative to its right).
    pub fn offset(&self, distance: f32) -> Result<Spline, SplineError> {
        let d = check(distance)?;
        let segments: Vec<Segment> = self
            .tessellate(Tessellation::default())?
            .iter()
            .filter(|l| l.points.len() >= 2)
            .map(|l| Segment::polyline(&offset_points(l, d, plane_normal(&l.points, l.closed)), l.closed))
            .collect();
        fits(&segments)?;
        Ok(Spline { segments })
    }

    /// A closed outline `distance` either side of every segment: an open segment becomes one
    /// closed band, a closed one a ring (an outer and an inner loop).
    pub fn outline(&self, distance: f32) -> Result<Spline, SplineError> {
        let d = check(distance)?.abs();
        if d == 0.0 {
            return Err(SplineError::Invalid("an outline needs a width".into()));
        }
        let mut segments = Vec::new();
        for l in self.tessellate(Tessellation::default())?.iter().filter(|l| l.points.len() >= 2) {
            let normal = plane_normal(&l.points, l.closed);
            let left = offset_points(l, d, normal);
            let mut right = offset_points(l, -d, normal);
            right.reverse();
            if l.closed {
                segments.push(Segment::polyline(&left, true));
                segments.push(Segment::polyline(&right, true));
            } else {
                let mut band = left;
                band.extend(right);
                segments.push(Segment::polyline(&band, true));
            }
        }
        fits(&segments)?;
        Ok(Spline { segments })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(size: f32) -> Spline {
        let h = size / 2.0;
        let pts = [Vec3::new(-h, -h, 0.0), Vec3::new(h, -h, 0.0), Vec3::new(h, h, 0.0), Vec3::new(-h, h, 0.0)];
        Spline { segments: vec![Segment::polyline(&pts, true)] }
    }

    fn bounds(s: &Spline) -> (Vec3, Vec3) {
        s.segments.iter().flat_map(|g| g.knots.iter()).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), k| (lo.min(k.pos), hi.max(k.pos)))
    }

    #[test]
    fn a_counter_clockwise_square_grows_to_the_right_and_shrinks_to_the_left() {
        let out = square(2.0).offset(-0.5).unwrap();
        let (lo, hi) = bounds(&out);
        assert!((hi.x - 1.5).abs() < 1e-5 && (lo.y + 1.5).abs() < 1e-5, "{lo} {hi}");
        assert_eq!(out.segments[0].knots.len(), 4, "right angles are mitred, not bevelled");
        let (lo, hi) = bounds(&square(2.0).offset(0.5).unwrap());
        assert!((hi.x - 0.5).abs() < 1e-5 && (lo.x + 0.5).abs() < 1e-5);
    }

    #[test]
    fn an_outline_of_a_line_is_a_closed_band_and_of_a_square_a_ring() {
        let line = Spline { segments: vec![Segment::polyline(&[Vec3::ZERO, Vec3::X * 4.0], false)] };
        let band = line.outline(0.25).unwrap();
        assert_eq!(band.segments.len(), 1);
        assert!(band.segments[0].closed);
        let (lo, hi) = bounds(&band);
        assert!((hi.y - 0.25).abs() < 1e-5 && (lo.y + 0.25).abs() < 1e-5 && (hi.x - 4.0).abs() < 1e-5, "{lo} {hi}");
        let ring = square(2.0).outline(0.1).unwrap();
        assert_eq!(ring.segments.len(), 2);
        assert!(ring.segments.iter().all(|s| s.closed));
        assert!(square(2.0).outline(0.0).is_err());
    }

    #[test]
    fn sharp_corners_are_bevelled_and_bad_numbers_refused() {
        // A thin spike: its tip turns back further than the miter limit allows.
        let spike = Spline { segments: vec![Segment::polyline(&[Vec3::ZERO, Vec3::new(10.0, 0.5, 0.0), Vec3::new(0.0, 1.0, 0.0)], false)] };
        let out = spike.offset(0.1).unwrap();
        assert_eq!(out.segments[0].knots.len(), 4, "the tip became two points");
        let far = out.segments[0].knots.iter().map(|k| k.pos.x).fold(f32::MIN, f32::max);
        assert!(far < 10.0 + 0.1 * MITER_LIMIT, "the miter does not shoot out: {far}");
        assert!(square(1.0).offset(f32::NAN).is_err());
        assert!(square(1.0).offset(1e9).is_err());
        // A curve in another plane offsets within that plane.
        let tilted = Spline { segments: vec![Segment::polyline(&[Vec3::ZERO, Vec3::Y, Vec3::new(0.0, 1.0, 1.0), Vec3::Z], true)] };
        let (lo, hi) = bounds(&tilted.offset(-0.1).unwrap());
        assert!(lo.x.abs() < 1e-5 && hi.x.abs() < 1e-5, "stays in the YZ plane: {lo} {hi}");
    }
}
