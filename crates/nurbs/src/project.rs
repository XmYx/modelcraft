//! Curves on surfaces and projection.
//!
//! - **Closest point**: the parameters (u, v) of the point of a surface nearest to p, from a
//!   coarse search over a grid of parameters refined by Newton's method on the gradient of
//!   |S(u, v) − p|² / 2, that is on (S − p)·S_u = 0 and (S − p)·S_v = 0, whose Jacobian adds
//!   (S − p)·S_uu, (S − p)·S_uv and (S − p)·S_vv to the products of the first derivatives (the
//!   second derivatives by central differences of the exact first ones), with a backtracking line
//!   search so the distance never grows, kept inside the parameter range.
//! - **Projection along a direction** d: Newton's method on S(u, v) − p − t·d = 0, a 3 × 3
//!   system in (u, v, t) with Jacobian [S_u S_v −d], solved by Cramer's rule, started from the
//!   grid parameter nearest to the line.
//! - **A curve on a surface** is a curve in the surface's parameter plane, `uv(s)`; its image
//!   S(uv(s)) lies on the surface exactly. A projected curve is made by projecting samples of the
//!   curve and interpolating their parameters with a B-spline (chord-length parameters and knots
//!   by averaging, as in [`interpolate`]; de Boor, *A Practical Guide to Splines*, 1978,
//!   chapter XIII).
//!
//! A projection that crosses the seam of a closed surface (where u jumps from one end of its range
//! to the other) is refused for now.

use glam::{DVec2, DVec3};

use crate::{Curve, NurbsError, Surface, bad, basis, find_span, loft};

/// Most samples taken along a curve to project it.
pub const MAX_PROJECT_SAMPLES: usize = 1024;

/// Most points one interpolation goes through: as many as a projection samples. The system is
/// solved densely (n² numbers, n³ steps), which is quick at this size; a larger cap would want a
/// banded solver, since the interpolation matrix has only degree + 1 numbers in a row.
pub const MAX_INTERPOLATION_POINTS: usize = MAX_PROJECT_SAMPLES + 1;

/// The non-rational B-spline of `degree` (at most one less than the number of points) through
/// `points` in order, at chord-length parameters with knots averaged from them.
pub fn interpolate(points: &[DVec3], degree: usize) -> Result<Curve, NurbsError> {
    let n = points.len();
    if n < 2 {
        return bad("an interpolated curve needs at least two points");
    }
    if n > MAX_INTERPOLATION_POINTS {
        return Err(NurbsError::TooLarge(n));
    }
    let p = degree.clamp(1, crate::MAX_DEGREE).min(n - 1);
    let mut params = vec![0.0; n];
    for i in 1..n {
        params[i] = params[i - 1] + points[i].distance(points[i - 1]);
    }
    let total = params[n - 1];
    if !(total.is_finite() && total > 0.0) || params.windows(2).any(|w| w[1] - w[0] <= total * 1e-12) {
        return bad("two neighbouring points to interpolate are the same point");
    }
    for t in &mut params {
        *t /= total;
    }
    let mut knots = vec![0.0; p + 1];
    for j in 1..n - p {
        knots.push(params[j..j + p].iter().sum::<f64>() / p as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    let mut a = vec![vec![0.0; n]; n];
    for (r, t) in params.iter().enumerate() {
        let span = find_span(&knots, n, p, *t);
        for (k, b) in basis(&knots, span, *t, p).into_iter().enumerate() {
            if let Some(cell) = a[r].get_mut(span + k - p) {
                *cell = b;
            }
        }
    }
    let rhs: Vec<Vec<[f64; 4]>> = points.iter().map(|q| vec![[q.x, q.y, q.z, 1.0]]).collect();
    let solved = loft::solve(a, rhs).ok_or_else(|| NurbsError::Invalid("the points cannot be interpolated (the system is singular)".into()))?;
    let control = solved.iter().map(|row| row.first().map_or(DVec3::ZERO, |h| DVec3::new(h[0], h[1], h[2]))).collect();
    Curve::new(p, knots, control, vec![1.0; n])
}

/// A curve in a surface's parameter plane (stored as a curve with z = 0).
#[derive(Clone, Debug, PartialEq)]
pub struct CurveOnSurface {
    pub uv: Curve,
}

impl CurveOnSurface {
    /// The parameters at `s` along the curve (clamped to the curve's range).
    pub fn param(&self, s: f64) -> DVec2 {
        self.uv.point(s).truncate()
    }

    /// The point of `surface` at `s` along the curve: on the surface exactly.
    pub fn point(&self, surface: &Surface, s: f64) -> DVec3 {
        let q = self.param(s);
        surface.point(q.x, q.y)
    }
}

impl Surface {
    /// The parameters of a grid point, `n` steps each way, nearest to `p` by `metric`.
    fn grid_start(&self, n: usize, metric: impl Fn(DVec3) -> f64) -> (f64, f64) {
        let ((u0, u1), (v0, v1)) = self.domain();
        let mut best = (u0, v0, f64::INFINITY);
        for i in 0..=n {
            for j in 0..=n {
                let (u, v) = (u0 + (u1 - u0) * i as f64 / n as f64, v0 + (v1 - v0) * j as f64 / n as f64);
                let d = metric(self.point(u, v));
                if d < best.2 {
                    best = (u, v, d);
                }
            }
        }
        (best.0, best.1)
    }

    /// The parameters (u, v) of the point of the surface nearest to `p`.
    pub fn closest_param(&self, p: DVec3) -> (f64, f64) {
        let start = self.grid_start(24, |q| q.distance_squared(p));
        self.closest_param_from(p, start)
    }

    /// [`Surface::closest_param`] refined from `start` (a nearby answer, as when following a
    /// curve), without the grid search.
    pub fn closest_param_from(&self, p: DVec3, start: (f64, f64)) -> (f64, f64) {
        let ((u0, u1), (v0, v1)) = self.domain();
        let clamp = |u: f64, v: f64| (u.clamp(u0, u1), v.clamp(v0, v1));
        let dist = |u: f64, v: f64| self.point(u, v).distance_squared(p);
        let (hu, hv) = ((u1 - u0) * 1e-6, (v1 - v0) * 1e-6);
        let (mut u, mut v) = clamp(start.0, start.1);
        for _ in 0..60 {
            let (s, su, sv) = self.eval(u, v);
            let r = s - p;
            // The gradient of |S − p|² / 2, and its Jacobian with the second derivatives of S
            // taken by central differences of the exact first derivatives.
            let g = DVec2::new(r.dot(su), r.dot(sv));
            let ((_, su_a, sv_a), (_, su_b, sv_b)) = (self.eval(u + hu, v), self.eval(u - hu, v));
            let suu = (su_a - su_b) / (2.0 * hu);
            let suv = (sv_a - sv_b) / (2.0 * hu);
            let svv_from = |a: DVec3, b: DVec3| (a - b) / (2.0 * hv);
            let svv = svv_from(self.eval(u, v + hv).2, self.eval(u, v - hv).2);
            let (a, b, c) = (su.dot(su) + r.dot(suu), su.dot(sv) + r.dot(suv), sv.dot(sv) + r.dot(svv));
            let det = a * c - b * b;
            // Newton where the Hessian is positive definite; a gradient step otherwise.
            let step = if det > 1e-24 && a > 0.0 {
                DVec2::new((c * g.x - b * g.y) / det, (a * g.y - b * g.x) / det)
            } else {
                let scale = su.length_squared().max(sv.length_squared()).max(1e-12);
                g / scale
            };
            // Backtrack until the distance does not grow.
            let here = dist(u, v);
            let mut t = 1.0;
            let mut next = clamp(u - step.x, v - step.y);
            while dist(next.0, next.1) > here && t > 1e-6 {
                t *= 0.5;
                next = clamp(u - step.x * t, v - step.y * t);
            }
            let moved = (next.0 - u).abs() + (next.1 - v).abs();
            (u, v) = next;
            if moved < 1e-15 {
                break;
            }
        }
        (u, v)
    }

    /// The parameters where the line through `p` along `direction` meets the surface (the meeting
    /// nearest the grid point closest to the line), or `None` when it does not meet it.
    pub fn project_along(&self, p: DVec3, direction: DVec3) -> Option<(f64, f64)> {
        let d = direction.try_normalize()?;
        let ((u0, u1), (v0, v1)) = self.domain();
        let size = self.points.iter().fold(0.0f64, |m, q| m.max(q.abs().max_element())).max(1e-9);
        let off_line = |q: DVec3| (q - p).reject_from(d).length_squared();
        let (mut u, mut v) = self.grid_start(24, off_line);
        let mut t = (self.point(u, v) - p).dot(d);
        for _ in 0..50 {
            let (s, su, sv) = self.eval(u, v);
            let f = s - p - d * t;
            if f.length() < size * 1e-12 {
                break;
            }
            // Solve [su sv −d] (du, dv, dt) = −f by Cramer's rule.
            let det = glam::DMat3::from_cols(su, sv, -d).determinant();
            if det.is_nan() || det.abs() <= 1e-24 {
                return None;
            }
            let replaced = |k: usize| {
                let mut cols = [su, sv, -d];
                cols[k] = -f;
                glam::DMat3::from_cols(cols[0], cols[1], cols[2]).determinant() / det
            };
            (u, v, t) = ((u + replaced(0)).clamp(u0, u1), (v + replaced(1)).clamp(v0, v1), t + replaced(2));
        }
        let miss = (self.point(u, v) - p - d * t).length();
        (miss <= size * 1e-7).then_some((u, v))
    }
}

/// `curve` projected onto `surface`: along `direction`, or to the nearest points when it is
/// `None`. Returns the curve on the surface and a 3D cubic through the same projected points,
/// from `samples` samples (at least 8 per degree in each knot span, at most
/// [`MAX_PROJECT_SAMPLES`]).
pub fn project_curve(curve: &Curve, surface: &Surface, direction: Option<DVec3>, samples: usize) -> Result<(CurveOnSurface, Curve), NurbsError> {
    let mut spans = curve.knots.clone();
    spans.dedup();
    let floor = spans.len().saturating_sub(1).max(1) * curve.degree * 8;
    let n = samples.max(floor).clamp(4, MAX_PROJECT_SAMPLES);
    let (lo, hi) = curve.domain();
    let ((u0, u1), (v0, v1)) = surface.domain();
    let mut uv: Vec<DVec3> = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let p = curve.point(lo + (hi - lo) * i as f64 / n as f64);
        let (u, v) = match direction {
            Some(d) => {
                surface.project_along(p, d).ok_or_else(|| NurbsError::Invalid("part of the curve does not land on the surface along that direction".into()))?
            }
            None => surface.closest_param(p),
        };
        if let Some(prev) = uv.last()
            && ((u - prev.x).abs() > (u1 - u0) * 0.5 || (v - prev.y).abs() > (v1 - v0) * 0.5)
        {
            return bad("the projected curve crosses the surface's seam, which is not supported yet");
        }
        uv.push(DVec3::new(u, v, 0.0));
    }
    // Drop repeats (a curve resting on a pole projects many samples to one point).
    uv.dedup_by(|a, b| a.distance(*b) <= 1e-12);
    let on = CurveOnSurface { uv: interpolate(&uv, 3)? };
    let mut space: Vec<DVec3> = uv.iter().map(|q| surface.point(q.x, q.y)).collect();
    space.dedup_by(|a, b| a.distance(*b) <= 1e-12);
    Ok((on, interpolate(&space, 3)?))
}
