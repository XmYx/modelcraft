//! Lofting (skinning): a surface through a row of section curves.
//!
//! Derived from the published equations:
//!
//! - **Degree elevation** of a Bézier piece of degree p, in homogeneous coordinates:
//!   `Q[0] = P[0]`, `Q[i] = i/(p+1) · P[i-1] + (1 - i/(p+1)) · P[i]` for `0 < i ≤ p`,
//!   `Q[p+1] = P[p]` (A. R. Forrest, "Interactive interpolation and approximation by Bézier
//!   polynomials", *The Computer Journal* 15(1), 1972). A B-spline is first split into Bézier
//!   pieces by knot insertion (Boehm 1980) and the pieces are joined again with every inner knot
//!   repeated p + 1 times: the same curve, one degree higher.
//! - **Compatible sections**: every section on the parameter range 0 to 1, raised to the highest
//!   degree, then given the union of all knot vectors by knot insertion. None of them changes
//!   shape.
//! - **Skinning**: each column of homogeneous control points across the sections is interpolated
//!   by a B-spline of the cross degree, at parameters spaced by the average chord between the
//!   sections, with knots by averaging those parameters (C. de Boor, *A Practical Guide to
//!   Splines*, 1978, chapter XIII; C. D. Woodward, "Skinning techniques for interactive B-spline
//!   surface design", *Computer-Aided Design* 20(8), 1988). The linear systems are solved by
//!   Gaussian elimination with partial pivoting.

use glam::DVec3;

use crate::{Curve, MAX_DEGREE, MAX_POINTS, NurbsError, Surface, bad, basis, find_span};

/// Most section curves one loft goes through.
pub const MAX_SECTIONS: usize = 256;

/// Two knots closer than this (on a 0-to-1 range) are the same knot.
const KNOT_EPS: f64 = 1e-12;

fn homogeneous(c: &Curve) -> Vec<(DVec3, f64)> {
    c.points.iter().zip(&c.weights).map(|(p, w)| (*p * *w, *w)).collect()
}

fn from_homogeneous(degree: usize, knots: Vec<f64>, hom: &[(DVec3, f64)]) -> Result<Curve, NurbsError> {
    if hom.iter().any(|(_, w)| w.is_nan() || *w <= 0.0) {
        return bad("a blended weight is not above zero");
    }
    Curve::new(degree, knots, hom.iter().map(|(p, w)| *p / *w).collect(), hom.iter().map(|(_, w)| *w).collect())
}

/// The distinct values of a knot vector with how often each appears.
fn multiplicities(knots: &[f64]) -> Vec<(f64, usize)> {
    let mut out: Vec<(f64, usize)> = Vec::new();
    for k in knots {
        match out.last_mut() {
            Some((v, m)) if (*k - *v).abs() <= KNOT_EPS => *m += 1,
            _ => out.push((*k, 1)),
        }
    }
    out
}

impl Curve {
    /// The same curve on the parameter range 0 to 1.
    pub fn normalized(&self) -> Result<Curve, NurbsError> {
        let (lo, hi) = self.domain();
        let span = hi - lo;
        if span.is_nan() || span <= 0.0 {
            return bad("the curve has no parameter range");
        }
        let knots = self.knots.iter().map(|k| ((k - lo) / span).clamp(0.0, 1.0)).collect();
        Curve::new(self.degree, knots, self.points.clone(), self.weights.clone())
    }

    /// The same curve with `u` inserted until it appears `target` times (or as often as it can).
    fn raise_multiplicity(&self, u: f64, target: usize) -> Result<Curve, NurbsError> {
        let have = self.knots.iter().filter(|k| (**k - u).abs() <= KNOT_EPS).count();
        if have >= target {
            return Ok(self.clone());
        }
        let (lo, hi) = self.domain();
        if u <= lo || u >= hi {
            return Ok(self.clone());
        }
        // Insert at the stored value when there is one, so the knots stay equal, not merely close.
        let at = self.knots.iter().copied().find(|k| (*k - u).abs() <= KNOT_EPS).unwrap_or(u);
        self.insert_knot(at, target - have)
    }

    /// The same curve one degree higher (more control points; the shape is unchanged). Its
    /// inner knots end up repeated degree + 1 times.
    pub fn elevate(&self) -> Result<Curve, NurbsError> {
        let p = self.degree;
        if p + 1 > MAX_DEGREE {
            return bad(format!("a degree above {MAX_DEGREE} is not supported"));
        }
        // Bézier pieces: every inner knot repeated p times.
        let mut c = self.normalized()?;
        let inner: Vec<f64> = multiplicities(&c.knots).into_iter().map(|(v, _)| v).filter(|v| *v > 0.0 && *v < 1.0).collect();
        let pieces = inner.len() + 1;
        let need = pieces.checked_mul(p + 1).and_then(|n| n.checked_add(1));
        match need {
            Some(n) if n <= MAX_POINTS => {}
            _ => return Err(NurbsError::TooLarge(need.unwrap_or(usize::MAX))),
        }
        for u in &inner {
            c = c.raise_multiplicity(*u, p)?;
        }
        let hom = homogeneous(&c);
        if hom.len() != pieces * p + 1 {
            return bad("the curve could not be split into Bézier pieces");
        }
        let mut out: Vec<(DVec3, f64)> = Vec::with_capacity(pieces * (p + 1) + 1);
        for s in 0..pieces {
            let piece = &hom[s * p..=s * p + p];
            if s == 0 {
                out.push(piece[0]);
            }
            for i in 1..=p {
                let a = i as f64 / (p + 1) as f64;
                let (prev, cur) = (piece[i - 1], piece[i]);
                out.push((prev.0 * a + cur.0 * (1.0 - a), prev.1 * a + cur.1 * (1.0 - a)));
            }
            out.push(piece[p]);
        }
        let mut knots = vec![0.0; p + 2];
        for u in &inner {
            knots.extend(std::iter::repeat_n(*u, p + 1));
        }
        knots.extend(std::iter::repeat_n(1.0, p + 2));
        from_homogeneous(p + 1, knots, &out)
    }
}

/// The curves on one parameter range (0 to 1), one degree and one knot vector, each with the
/// shape it had.
pub fn make_compatible(curves: &[Curve]) -> Result<Vec<Curve>, NurbsError> {
    if curves.len() > MAX_SECTIONS {
        return bad(format!("at most {MAX_SECTIONS} curves at once"));
    }
    let degree = curves.iter().map(|c| c.degree).max().unwrap_or(1);
    let mut out = Vec::with_capacity(curves.len());
    for c in curves {
        let mut c = c.normalized()?;
        while c.degree < degree {
            c = c.elevate()?;
        }
        out.push(c);
    }
    // The union of the knot vectors, each value as often as the curve that has it most.
    let mut union: Vec<(f64, usize)> = Vec::new();
    for c in &out {
        for (v, m) in multiplicities(&c.knots) {
            match union.iter_mut().find(|(u, _)| (*u - v).abs() <= KNOT_EPS) {
                Some((_, have)) => *have = (*have).max(m),
                None => union.push((v, m)),
            }
        }
    }
    union.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = union.iter().map(|(_, m)| *m).sum();
    if total.saturating_sub(degree + 1) > MAX_POINTS {
        return Err(NurbsError::TooLarge(total));
    }
    for c in &mut out {
        for (v, m) in &union {
            *c = c.raise_multiplicity(*v, *m)?;
        }
    }
    let first = out.first().map(|c| c.knots.len());
    if out.iter().any(|c| Some(c.knots.len()) != first) {
        return bad("the curves could not be given one knot vector");
    }
    Ok(out)
}

/// Solve `a · x = b` for several right-hand sides (the rows of `b` hold one row of every
/// right-hand side), `a` being n × n, by Gaussian elimination with partial pivoting; `None` when
/// `a` is singular.
pub(crate) fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<Vec<[f64; 4]>>) -> Option<Vec<Vec<[f64; 4]>>> {
    let n = a.len();
    if b.len() != n || a.iter().any(|r| r.len() != n) {
        return None;
    }
    for col in 0..n {
        let pivot = (col..n).max_by(|i, j| a[*i][col].abs().total_cmp(&a[*j][col].abs()))?;
        if a[pivot][col].abs() < 1e-14 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        for row in col + 1..n {
            let f = a[row][col] / a[col][col];
            if f == 0.0 {
                continue;
            }
            for k in col..n {
                a[row][k] -= f * a[col][k];
            }
            let src = b[col].clone();
            for (x, y) in b[row].iter_mut().zip(&src) {
                for c in 0..4 {
                    x[c] -= f * y[c];
                }
            }
        }
    }
    for col in (0..n).rev() {
        for k in col + 1..n {
            let f = a[col][k];
            if f == 0.0 {
                continue;
            }
            let src = b[k].clone();
            for (x, y) in b[col].iter_mut().zip(&src) {
                for c in 0..4 {
                    x[c] -= f * y[c];
                }
            }
        }
        let d = a[col][col];
        for x in b[col].iter_mut() {
            for c in x.iter_mut() {
                *c /= d;
            }
        }
    }
    Some(b)
}

impl Surface {
    /// The surface through `sections` in order: u runs along each curve, v across them, and the
    /// surface passes through every section (a B-spline of degree `degree_v` across, at most one
    /// less than the number of sections).
    pub fn loft(sections: &[Curve], degree_v: usize) -> Result<Surface, NurbsError> {
        let k = sections.len();
        if k < 2 {
            return bad("a loft needs at least two curves");
        }
        if k > MAX_SECTIONS {
            return bad(format!("a loft goes through at most {MAX_SECTIONS} curves"));
        }
        let q = degree_v.clamp(1, MAX_DEGREE).min(k - 1);
        let curves = make_compatible(sections)?;
        let n = curves.first().map_or(0, |c| c.points.len());
        if n.checked_mul(k).is_none_or(|t| t > MAX_POINTS) {
            return Err(NurbsError::TooLarge(n.saturating_mul(k)));
        }
        // Parameters across: the average distance between neighbouring sections' points.
        let mut params = vec![0.0; k];
        for j in 1..k {
            let d: f64 = (0..n).map(|i| curves[j].points[i].distance(curves[j - 1].points[i])).sum::<f64>() / n as f64;
            params[j] = params[j - 1] + d;
        }
        let total = params[k - 1];
        if !(total > 0.0 && total.is_finite()) || params.windows(2).any(|w| w[1] - w[0] <= total * 1e-12) {
            return bad("two neighbouring curves of a loft are the same curve");
        }
        for v in &mut params {
            *v /= total;
        }
        // Knots across by averaging: q + 1 zeros, k - q - 1 averages, q + 1 ones.
        let mut knots_v = vec![0.0; q + 1];
        for j in 1..k - q {
            knots_v.push(params[j..j + q].iter().sum::<f64>() / q as f64);
        }
        knots_v.extend(std::iter::repeat_n(1.0, q + 1));
        // The basis matrix: row r holds the degree-q functions at params[r].
        let mut a = vec![vec![0.0; k]; k];
        for (r, v) in params.iter().enumerate() {
            let span = find_span(&knots_v, k, q, *v);
            for (t, b) in basis(&knots_v, span, *v, q).into_iter().enumerate() {
                if let Some(cell) = a[r].get_mut(span + t - q) {
                    *cell = b;
                }
            }
        }
        // One right-hand side per control point along u: its homogeneous point in every section.
        let rhs: Vec<Vec<[f64; 4]>> = curves.iter().map(|c| homogeneous(c).into_iter().map(|(p, w)| [p.x, p.y, p.z, w]).collect()).collect();
        let solved = solve(a, rhs).ok_or_else(|| NurbsError::Invalid("the curves of the loft cannot be passed through (the system is singular)".into()))?;
        let mut points = vec![DVec3::ZERO; n * k];
        let mut weights = vec![1.0; n * k];
        for (j, row) in solved.iter().enumerate() {
            for (i, h) in row.iter().enumerate() {
                if h[3].is_nan() || h[3] <= 0.0 {
                    return bad("the curves' weights cannot be blended across the loft (a weight would not be above zero)");
                }
                if let (Some(p), Some(w)) = (points.get_mut(i * k + j), weights.get_mut(i * k + j)) {
                    *p = DVec3::new(h[0], h[1], h[2]) / h[3];
                    *w = h[3];
                }
            }
        }
        let degree_u = curves.first().map_or(1, |c| c.degree);
        let knots_u = curves.first().map(|c| c.knots.clone()).unwrap_or_default();
        Surface::new((degree_u, q), (knots_u, knots_v), (n, k), points, weights)
    }
}
