//! NURBS: rational B-spline curves and surfaces.
//!
//! Derived from the published equations, not from any code or pseudo-code listing:
//!
//! - the B-spline basis from the Cox–de Boor recurrence (M. G. Cox, "The numerical evaluation of
//!   B-splines", *IMA J. Appl. Math.* 10, 1972; C. de Boor, "On calculating with B-splines",
//!   *J. Approx. Theory* 6, 1972), and its first derivative from the derivative identity in
//!   de Boor, *A Practical Guide to Splines* (1978), chapter X;
//! - rational curves and surfaces as projections of homogeneous B-splines (K. J. Versprille,
//!   *Computer-aided design applications of the rational B-spline approximation form*, PhD
//!   thesis, Syracuse University, 1975; W. Tiller, "Rational B-splines for curve and surface
//!   representation", *IEEE CG&A* 3(6), 1983);
//! - knot insertion from Boehm's formula (W. Boehm, "Inserting new knots into B-spline curves",
//!   *Computer-Aided Design* 12(4), 1980);
//! - circles and surfaces of revolution from the rational quadratic conic arc, whose middle weight
//!   is the cosine of half the arc's angle (Tiller 1983).
//!
//! Everything is checked: a curve or surface is validated when it is made ([`Curve::new`],
//! [`Surface::new`]): the degree ([`MAX_DEGREE`]), the control-point count ([`MAX_POINTS`]) and
//! the knot multiplicity (at most degree + 1) are bounded before anything is evaluated, and a
//! tessellation is capped ([`MAX_SEGMENTS`], [`MAX_FACES`]) before its grid is allocated. Malformed
//! knots are an error; no function panics on any input. Coordinates are `f64`; tessellation hands
//! `f32` positions to a [`PolyMesh`].

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::HashMap;

use glam::{DVec3, Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};
use serde::{Deserialize, Serialize};

/// Highest degree in either direction.
pub const MAX_DEGREE: usize = 9;
/// Most control points of a curve, or of a surface in all.
pub const MAX_POINTS: usize = 1_000_000;
/// Most faces a tessellation may make.
pub const MAX_FACES: usize = 4_000_000;
/// Most segments a tessellation puts along one direction.
pub const MAX_SEGMENTS: usize = 2048;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum NurbsError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0} is more than the limit")]
    TooLarge(usize),
}

fn bad<T>(m: impl Into<String>) -> Result<T, NurbsError> {
    Err(NurbsError::Invalid(m.into()))
}

/// Check a knot vector for `n` control points of degree `p`.
fn check_knots(knots: &[f64], n: usize, p: usize, what: &str) -> Result<(), NurbsError> {
    if p == 0 || p > MAX_DEGREE {
        return bad(format!("{what}: the degree must be 1 to {MAX_DEGREE}"));
    }
    if n < p + 1 {
        return bad(format!("{what}: a degree-{p} spline needs at least {} control points", p + 1));
    }
    if knots.len() != n + p + 1 {
        return bad(format!("{what}: {n} control points of degree {p} need {} knots, not {}", n + p + 1, knots.len()));
    }
    if knots.iter().any(|k| !k.is_finite()) || knots.windows(2).any(|w| w[1] < w[0]) {
        return bad(format!("{what}: the knots must be finite and never decrease"));
    }
    if knots[p] >= knots[n] {
        return bad(format!("{what}: the knots leave no parameter range"));
    }
    // A value repeated more than p + 1 times gives basis functions that are zero everywhere.
    let mut run = 1;
    for w in knots.windows(2) {
        run = if w[1] == w[0] { run + 1 } else { 1 };
        if run > p + 1 {
            return bad(format!("{what}: a knot value is repeated more than {} times", p + 1));
        }
    }
    Ok(())
}

/// The knot span holding `u`, by bisection: `i` with `knots[i] <= u < knots[i + 1]`,
/// clamped to the valid range `p..=n - 1`.
fn find_span(knots: &[f64], n: usize, p: usize, u: f64) -> usize {
    if u >= knots[n] {
        return n - 1;
    }
    if u <= knots[p] {
        return p;
    }
    let (mut lo, mut hi) = (p, n);
    // Invariant: knots[lo] <= u < knots[hi].
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if u < knots[mid] {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo
}

/// The `p + 1` basis functions of degree `p` not zero at `u` in span `i`, as `N[i - p ..= i]`.
///
/// Straight from the Cox–de Boor recurrence: `N(r, 0)` is 1 on span `i` and 0 elsewhere, and
/// `N(r, d) = (u - t[r]) / (t[r + d] - t[r]) · N(r, d - 1)
///          + (t[r + d + 1] - u) / (t[r + d + 1] - t[r + 1]) · N(r + 1, d - 1)`,
/// a term with a zero denominator counting as zero. At degree `d` only `N(i - d ..= i, d)` can be
/// non-zero, so each level keeps `d + 1` values; `level[k]` is `N(i - d + k, d)`.
fn basis(knots: &[f64], i: usize, u: f64, p: usize) -> Vec<f64> {
    let ratio = |num: f64, den: f64| if den > 0.0 { num / den } else { 0.0 };
    let mut level = vec![1.0];
    for d in 1..=p {
        // The previous level holds N(i - d + 1 ..= i, d - 1); outside it the functions are zero.
        let prev = |r: usize| if r + d > i && r <= i { level.get(r + d - 1 - i).copied().unwrap_or(0.0) } else { 0.0 };
        let next: Vec<f64> = (0..=d)
            .map(|k| {
                let r = i + k - d;
                ratio(u - knots[r], knots[r + d] - knots[r]) * prev(r) + ratio(knots[r + d + 1] - u, knots[r + d + 1] - knots[r + 1]) * prev(r + 1)
            })
            .collect();
        level = next;
    }
    level
}

/// The first derivatives of the same `p + 1` basis functions, from those of degree `p - 1`:
/// `N'(r, p) = p / (t[r + p] - t[r]) · N(r, p - 1) - p / (t[r + p + 1] - t[r + 1]) · N(r + 1, p - 1)`.
fn basis_derivatives(knots: &[f64], i: usize, u: f64, p: usize) -> Vec<f64> {
    if p == 0 {
        return vec![0.0];
    }
    let lower = basis(knots, i, u, p - 1);
    let pf = p as f64;
    (0..=p)
        .map(|j| {
            let r = i + j - p;
            let a = if j >= 1 { lower.get(j - 1).copied().unwrap_or(0.0) } else { 0.0 };
            let b = if j < p { lower.get(j).copied().unwrap_or(0.0) } else { 0.0 };
            let d1 = knots[r + p] - knots[r];
            let d2 = knots[r + p + 1] - knots[r + 1];
            pf * ((if d1 > 0.0 { a / d1 } else { 0.0 }) - (if d2 > 0.0 { b / d2 } else { 0.0 }))
        })
        .collect()
}

/// A NURBS curve: `points.len()` control points with `weights`, a degree and a knot vector.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawCurve")]
pub struct Curve {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<DVec3>,
    weights: Vec<f64>,
}

#[derive(Deserialize)]
struct RawCurve {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<DVec3>,
    weights: Vec<f64>,
}

impl TryFrom<RawCurve> for Curve {
    type Error = NurbsError;
    fn try_from(r: RawCurve) -> Result<Curve, NurbsError> {
        Curve::new(r.degree, r.knots, r.points, r.weights)
    }
}

fn check_points(points: &[DVec3], weights: &[f64], what: &str) -> Result<(), NurbsError> {
    if points.len() > MAX_POINTS {
        return Err(NurbsError::TooLarge(points.len()));
    }
    if weights.len() != points.len() {
        return bad(format!("{what}: {} points but {} weights", points.len(), weights.len()));
    }
    if points.iter().any(|p| !p.is_finite() || p.abs().max_element() > 1e12) {
        return bad(format!("{what}: a control point is not a finite position"));
    }
    if weights.iter().any(|w| !(w.is_finite() && *w > 0.0 && *w < 1e12)) {
        return bad(format!("{what}: every weight must be a positive number"));
    }
    Ok(())
}

/// Clamped uniform knots for `n` points of degree `p`: `p + 1` zeros, evenly spaced inner knots,
/// `p + 1` ones.
pub fn clamped_knots(n: usize, p: usize) -> Vec<f64> {
    let inner = n.saturating_sub(p + 1);
    let mut k = vec![0.0; p + 1];
    k.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
    k.extend(std::iter::repeat_n(1.0, p + 1));
    k
}

impl Curve {
    /// A checked curve.
    pub fn new(degree: usize, knots: Vec<f64>, points: Vec<DVec3>, weights: Vec<f64>) -> Result<Curve, NurbsError> {
        check_points(&points, &weights, "curve")?;
        check_knots(&knots, points.len(), degree, "curve")?;
        Ok(Curve { degree, knots, points, weights })
    }

    /// A non-rational clamped B-spline of `degree` (at most one less than the point count) with
    /// `points` as its control polygon: it starts at the first point and ends at the last.
    pub fn from_points(points: Vec<DVec3>, degree: usize) -> Result<Curve, NurbsError> {
        let p = degree.min(points.len().saturating_sub(1)).max(1);
        let knots = clamped_knots(points.len(), p);
        let weights = vec![1.0; points.len()];
        Curve::new(p, knots, points, weights)
    }

    /// The straight segment from `a` to `b`.
    pub fn line(a: DVec3, b: DVec3) -> Result<Curve, NurbsError> {
        Curve::new(1, vec![0.0, 0.0, 1.0, 1.0], vec![a, b], vec![1.0, 1.0])
    }

    /// An exact circle around `center` of `radius` in the plane of `x` and `y` (unit, at right
    /// angles), starting on `x`: nine rational quadratic control points.
    pub fn circle(center: DVec3, x: DVec3, y: DVec3, radius: f64) -> Result<Curve, NurbsError> {
        if !(radius.is_finite() && radius > 0.0) {
            return bad("a circle needs a radius above zero");
        }
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let corners = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (1.0, 0.0)];
        let points = corners.iter().map(|(a, b)| center + radius * (x * *a + y * *b)).collect();
        let weights = (0..9).map(|i| if i % 2 == 1 { s } else { 1.0 }).collect();
        let knots = vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0];
        Curve::new(2, knots, points, weights)
    }

    pub fn degree(&self) -> usize {
        self.degree
    }
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }
    pub fn points(&self) -> &[DVec3] {
        &self.points
    }
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }

    /// The parameter range.
    pub fn domain(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.points.len()])
    }

    /// The point at `u` (clamped to the domain).
    pub fn point(&self, u: f64) -> DVec3 {
        self.eval(u).0
    }

    /// The point and the first derivative at `u` (clamped to the domain).
    pub fn eval(&self, u: f64) -> (DVec3, DVec3) {
        let (lo, hi) = self.domain();
        let u = if u.is_finite() { u.clamp(lo, hi) } else { lo };
        let (n, p) = (self.points.len(), self.degree);
        let span = find_span(&self.knots, n, p, u);
        let nb = basis(&self.knots, span, u, p);
        let db = basis_derivatives(&self.knots, span, u, p);
        let (mut a, mut w, mut da, mut dw) = (DVec3::ZERO, 0.0, DVec3::ZERO, 0.0);
        for j in 0..=p {
            let k = span - p + j;
            let (pt, wt) = (self.points[k], self.weights[k]);
            a += pt * (nb[j] * wt);
            w += nb[j] * wt;
            da += pt * (db[j] * wt);
            dw += db[j] * wt;
        }
        if w <= 0.0 {
            return (DVec3::ZERO, DVec3::ZERO);
        }
        let c = a / w;
        (c, (da - c * dw) / w)
    }

    /// The same curve with the knot `u` inserted `times` times (Boehm's formula applied
    /// repeatedly, up to the degree): one more control point each time, the shape unchanged.
    pub fn insert_knot(&self, u: f64, times: usize) -> Result<Curve, NurbsError> {
        let (lo, hi) = self.domain();
        if !(u.is_finite() && u > lo && u < hi) {
            return bad("a knot can only be inserted inside the curve's range");
        }
        let mut c = self.clone();
        let p = c.degree;
        for _ in 0..times.min(p) {
            if c.knots.iter().filter(|k| **k == u).count() >= p {
                break;
            }
            let n = c.points.len();
            if n + 1 > MAX_POINTS {
                return Err(NurbsError::TooLarge(n + 1));
            }
            let k = find_span(&c.knots, n, p, u);
            let hom: Vec<(DVec3, f64)> = c.points.iter().zip(&c.weights).map(|(q, w)| (*q * *w, *w)).collect();
            let mut out: Vec<(DVec3, f64)> = Vec::with_capacity(n + 1);
            for i in 0..=n {
                if i + p <= k {
                    out.push(hom[i]);
                } else if i > k {
                    out.push(hom[i - 1]);
                } else {
                    let den = c.knots[i + p] - c.knots[i];
                    let alpha = if den > 0.0 { (u - c.knots[i]) / den } else { 0.0 };
                    let (a, b) = (hom[i], hom[i - 1]);
                    out.push((a.0 * alpha + b.0 * (1.0 - alpha), a.1 * alpha + b.1 * (1.0 - alpha)));
                }
            }
            c.knots.insert(k + 1, u);
            c.points = out.iter().map(|(q, w)| *q / *w).collect();
            c.weights = out.iter().map(|(_, w)| *w).collect();
        }
        Curve::new(c.degree, c.knots, c.points, c.weights)
    }

    /// Points along the curve, closer together where it bends: pieces are halved until the
    /// middle of every piece is within `tolerance` of its chord (at most [`MAX_SEGMENTS`] pieces).
    pub fn polyline(&self, tolerance: f64) -> Vec<DVec3> {
        let tol = if tolerance.is_finite() && tolerance > 0.0 { tolerance } else { 1e-3 };
        let mut params: Vec<f64> = self.knots[self.degree..=self.points.len()].to_vec();
        params.dedup();
        let mut segs = params.len().saturating_sub(1).max(1);
        loop {
            let mut next = Vec::with_capacity(params.len() * 2);
            let mut split = false;
            for w in params.windows(2) {
                next.push(w[0]);
                let m = (w[0] + w[1]) * 0.5;
                let (a, b, mid) = (self.point(w[0]), self.point(w[1]), self.point(m));
                if segs < MAX_SEGMENTS && distance_to_segment(mid, a, b) > tol {
                    next.push(m);
                    segs += 1;
                    split = true;
                }
            }
            if let Some(l) = params.last() {
                next.push(*l);
            }
            params = next;
            if !split {
                break;
            }
        }
        params.iter().map(|u| self.point(*u)).collect()
    }
}

fn distance_to_segment(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t)
}

/// A NURBS surface: a grid of `count_u × count_v` control points (row `i` along u, point `j`
/// along v at `points[i * count_v + j]`) with weights, a degree and a knot vector per direction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawSurface")]
pub struct Surface {
    degree_u: usize,
    degree_v: usize,
    knots_u: Vec<f64>,
    knots_v: Vec<f64>,
    count_u: usize,
    count_v: usize,
    points: Vec<DVec3>,
    weights: Vec<f64>,
}

#[derive(Deserialize)]
struct RawSurface {
    degree_u: usize,
    degree_v: usize,
    knots_u: Vec<f64>,
    knots_v: Vec<f64>,
    count_u: usize,
    count_v: usize,
    points: Vec<DVec3>,
    weights: Vec<f64>,
}

impl TryFrom<RawSurface> for Surface {
    type Error = NurbsError;
    fn try_from(r: RawSurface) -> Result<Surface, NurbsError> {
        Surface::new((r.degree_u, r.degree_v), (r.knots_u, r.knots_v), (r.count_u, r.count_v), r.points, r.weights)
    }
}

impl Surface {
    /// A checked surface.
    pub fn new(
        degrees: (usize, usize),
        knots: (Vec<f64>, Vec<f64>),
        counts: (usize, usize),
        points: Vec<DVec3>,
        weights: Vec<f64>,
    ) -> Result<Surface, NurbsError> {
        let (nu, nv) = counts;
        if nu.checked_mul(nv) != Some(points.len()) {
            return bad(format!("surface: {nu} × {nv} control points, but {} given", points.len()));
        }
        check_points(&points, &weights, "surface")?;
        check_knots(&knots.0, nu, degrees.0, "surface (u)")?;
        check_knots(&knots.1, nv, degrees.1, "surface (v)")?;
        Ok(Surface { degree_u: degrees.0, degree_v: degrees.1, knots_u: knots.0, knots_v: knots.1, count_u: nu, count_v: nv, points, weights })
    }

    /// `curve` swept along `direction`: u follows the curve, v the straight sweep.
    pub fn extrude(curve: &Curve, direction: DVec3) -> Result<Surface, NurbsError> {
        if !direction.is_finite() || direction.length_squared() == 0.0 {
            return bad("an extrusion needs a direction of some length");
        }
        let n = curve.points.len();
        let mut points = Vec::with_capacity(n * 2);
        let mut weights = Vec::with_capacity(n * 2);
        for (p, w) in curve.points.iter().zip(&curve.weights) {
            points.extend([*p, *p + direction]);
            weights.extend([*w, *w]);
        }
        Surface::new((curve.degree, 1), (curve.knots.clone(), vec![0.0, 0.0, 1.0, 1.0]), (n, 2), points, weights)
    }

    /// `profile` turned `angle` radians (up to a full turn) around the axis through `origin`
    /// along `axis`: u goes around in rational quadratic arcs, v follows the profile.
    /// Points on the axis stay there (poles).
    pub fn revolve(profile: &Curve, origin: DVec3, axis: DVec3, angle: f64) -> Result<Surface, NurbsError> {
        let Some(axis) = axis.try_normalize() else { return bad("a revolution needs an axis direction") };
        if !(angle.is_finite() && angle > 1e-6) {
            return bad("a revolution needs an angle above zero");
        }
        let angle = angle.min(std::f64::consts::TAU);
        let arcs = ((angle / std::f64::consts::FRAC_PI_2).ceil() as usize).clamp(1, 4);
        let step = angle / arcs as f64;
        let wm = (step * 0.5).cos();
        let nu = 2 * arcs + 1;
        let nv = profile.points.len();
        let mut knots_u = vec![0.0; 3];
        for i in 1..arcs {
            let k = i as f64 / arcs as f64;
            knots_u.extend([k, k]);
        }
        knots_u.extend([1.0; 3]);
        let mut points = vec![DVec3::ZERO; nu * nv];
        let mut weights = vec![1.0; nu * nv];
        for (j, (p, w)) in profile.points.iter().zip(&profile.weights).enumerate() {
            let o = origin + axis * (*p - origin).dot(axis);
            let x = *p - o;
            let r = x.length();
            let (ex, ey) = if r > 1e-12 {
                let ex = x / r;
                (ex, axis.cross(ex))
            } else {
                (DVec3::ZERO, DVec3::ZERO)
            };
            for i in 0..nu {
                // Even points sit on the arc ends; odd ones at the corner of the arc's tangents.
                let a = step * i as f64 * 0.5;
                let (q, wt) = if i % 2 == 0 { (o + r * (ex * a.cos() + ey * a.sin()), *w) } else { (o + (r / wm) * (ex * a.cos() + ey * a.sin()), *w * wm) };
                points[i * nv + j] = q;
                weights[i * nv + j] = wt;
            }
        }
        Surface::new((2, profile.degree), (knots_u, profile.knots.clone()), (nu, nv), points, weights)
    }

    pub fn degrees(&self) -> (usize, usize) {
        (self.degree_u, self.degree_v)
    }
    pub fn counts(&self) -> (usize, usize) {
        (self.count_u, self.count_v)
    }
    pub fn knots(&self) -> (&[f64], &[f64]) {
        (&self.knots_u, &self.knots_v)
    }
    pub fn points(&self) -> &[DVec3] {
        &self.points
    }
    pub fn weights(&self) -> &[f64] {
        &self.weights
    }

    /// The parameter ranges in u and v.
    pub fn domain(&self) -> ((f64, f64), (f64, f64)) {
        ((self.knots_u[self.degree_u], self.knots_u[self.count_u]), (self.knots_v[self.degree_v], self.knots_v[self.count_v]))
    }

    /// The point and the two first partial derivatives at (`u`, `v`) (clamped to the domain).
    pub fn eval(&self, u: f64, v: f64) -> (DVec3, DVec3, DVec3) {
        let ((u0, u1), (v0, v1)) = self.domain();
        let u = if u.is_finite() { u.clamp(u0, u1) } else { u0 };
        let v = if v.is_finite() { v.clamp(v0, v1) } else { v0 };
        let (p, q) = (self.degree_u, self.degree_v);
        let su = find_span(&self.knots_u, self.count_u, p, u);
        let sv = find_span(&self.knots_v, self.count_v, q, v);
        let (nu, du) = (basis(&self.knots_u, su, u, p), basis_derivatives(&self.knots_u, su, u, p));
        let (nv, dv) = (basis(&self.knots_v, sv, v, q), basis_derivatives(&self.knots_v, sv, v, q));
        let (mut a, mut w) = (DVec3::ZERO, 0.0);
        let (mut au, mut wu, mut av, mut wv) = (DVec3::ZERO, 0.0, DVec3::ZERO, 0.0);
        for i in 0..=p {
            for j in 0..=q {
                let k = (su - p + i) * self.count_v + (sv - q + j);
                let (pt, wt) = (self.points[k], self.weights[k]);
                let (b, bu, bv) = (nu[i] * nv[j], du[i] * nv[j], nu[i] * dv[j]);
                a += pt * (b * wt);
                w += b * wt;
                au += pt * (bu * wt);
                wu += bu * wt;
                av += pt * (bv * wt);
                wv += bv * wt;
            }
        }
        if w <= 0.0 {
            return (DVec3::ZERO, DVec3::ZERO, DVec3::ZERO);
        }
        let s = a / w;
        (s, (au - s * wu) / w, (av - s * wv) / w)
    }

    /// The point at (`u`, `v`).
    pub fn point(&self, u: f64, v: f64) -> DVec3 {
        self.eval(u, v).0
    }

    /// The unit normal at (`u`, `v`) (zero where the surface has none, as at a pole).
    pub fn normal(&self, u: f64, v: f64) -> DVec3 {
        let (_, su, sv) = self.eval(u, v);
        su.cross(sv).try_normalize().unwrap_or(DVec3::ZERO)
    }

    /// A grid of `segments_u × segments_v` quads (UVs from the parameters), with points that
    /// coincide (seams of closed surfaces, poles) joined and faces that collapse dropped.
    pub fn mesh(&self, segments_u: usize, segments_v: usize) -> Result<PolyMesh, NurbsError> {
        let (su, sv) = (segments_u.clamp(1, MAX_SEGMENTS), segments_v.clamp(1, MAX_SEGMENTS));
        if su * sv > MAX_FACES {
            return Err(NurbsError::TooLarge(su * sv));
        }
        let ((u0, u1), (v0, v1)) = self.domain();
        let mut grid: Vec<DVec3> = Vec::with_capacity((su + 1) * (sv + 1));
        for i in 0..=su {
            let u = u0 + (u1 - u0) * i as f64 / su as f64;
            for j in 0..=sv {
                grid.push(self.point(u, v0 + (v1 - v0) * j as f64 / sv as f64));
            }
        }
        // Join points that coincide, to a billionth of the surface's size.
        let size = grid.iter().fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9);
        let cell = size * 1e-9;
        let mut index: HashMap<[i64; 3], u32> = HashMap::new();
        let mut positions: Vec<Vec3> = Vec::new();
        let remap: Vec<u32> = grid
            .iter()
            .map(|p| {
                let key = [(p.x / cell).round() as i64, (p.y / cell).round() as i64, (p.z / cell).round() as i64];
                *index.entry(key).or_insert_with(|| {
                    positions.push(p.as_vec3());
                    (positions.len() - 1) as u32
                })
            })
            .collect();
        let at = |i: usize, j: usize| remap.get(i * (sv + 1) + j).copied().unwrap_or(0);
        let mut polys = Vec::with_capacity(su * sv);
        for i in 0..su {
            for j in 0..sv {
                let mut verts: Vec<u32> = Vec::with_capacity(4);
                let mut uvs: Vec<Vec2> = Vec::with_capacity(4);
                for (a, b) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)] {
                    let v = at(a, b);
                    if !verts.contains(&v) {
                        verts.push(v);
                        uvs.push(Vec2::new(a as f32 / su as f32, b as f32 / sv as f32));
                    }
                }
                if verts.len() >= 3 {
                    let mut p = Polygon::new(verts);
                    p.uvs = Some(uvs);
                    polys.push(p);
                }
            }
        }
        PolyMesh::build(positions, polys).map(|(m, _)| m).map_err(|e| NurbsError::Invalid(format!("the tessellation is not a valid mesh: {e}")))
    }

    /// The segments per direction that keep the grid within `tolerance` of the surface: each
    /// direction is doubled (from one per knot span) until the middle of every grid edge in it is
    /// that close to the edge, up to [`MAX_SEGMENTS`].
    pub fn segments_for(&self, tolerance: f64) -> (usize, usize) {
        let tol = if tolerance.is_finite() && tolerance > 0.0 { tolerance } else { 1e-3 };
        let spans = |k: &[f64], p: usize, n: usize| {
            let mut v = k[p..=n].to_vec();
            v.dedup();
            v.len().saturating_sub(1).max(1)
        };
        let ((u0, u1), (v0, v1)) = self.domain();
        let mut s = [spans(&self.knots_u, self.degree_u, self.count_u), spans(&self.knots_v, self.degree_v, self.count_v)];
        for _ in 0..12 {
            let mut done = true;
            for d in 0..2 {
                // Edges along direction d, sampled on every line of the other direction.
                let (n, m) = (s[d], s[1 - d]);
                let mut worst = 0.0f64;
                for line in 0..=m {
                    let t = line as f64 / m as f64;
                    for k in 0..n {
                        let (a, b) = (k as f64 / n as f64, (k + 1) as f64 / n as f64);
                        let at = |x: f64| {
                            if d == 0 { self.point(u0 + (u1 - u0) * x, v0 + (v1 - v0) * t) } else { self.point(u0 + (u1 - u0) * t, v0 + (v1 - v0) * x) }
                        };
                        worst = worst.max(distance_to_segment(at((a + b) * 0.5), at(a), at(b)));
                    }
                }
                if worst > tol && s[d] * 2 <= MAX_SEGMENTS && s[0] * s[1] * 2 <= MAX_FACES {
                    s[d] *= 2;
                    done = false;
                }
            }
            if done {
                break;
            }
        }
        (s[0], s[1])
    }
}

mod loft;
pub use loft::{MAX_SECTIONS, make_compatible};
mod sheet;
pub use sheet::{MAX_BIRAIL_SECTIONS, polygon};
mod project;
pub use project::{CurveOnSurface, MAX_INTERPOLATION_POINTS, MAX_PROJECT_SAMPLES, interpolate, project_curve};
mod rebuild;
pub use rebuild::MAX_REBUILD_POINTS;
mod blend;
pub use blend::{Edge, MAX_BLEND_SAMPLES, blend};
mod fillet;
pub use fillet::{Fillet, MAX_FILLET_STEPS, fillet};

#[cfg(test)]
mod tests;
