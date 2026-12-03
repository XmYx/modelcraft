//! Rebuilding a surface: the same shape approximated by a non-rational B-spline surface of a chosen
//! degree and number of control points each way.
//!
//! The surface is sampled on a grid of parameters evenly spaced across its range, as many each way
//! as the new surface has control points, and that grid is interpolated: first every column of
//! samples along v, then every row of the results along u, all at the same parameters with knots
//! averaged from them (tensor-product interpolation; C. de Boor, *A Practical Guide to Splines*,
//! 1978, chapters XIII and XVII). The new surface passes through every sample, so the denser the
//! rebuild, the closer it follows; a surface the new degree and knots can hold exactly (a polynomial
//! patch of no higher degree) comes back unchanged.

use glam::DVec3;

use crate::{MAX_DEGREE, NurbsError, Surface, bad, basis, find_span, loft};

/// Most control points along one direction of a rebuilt surface.
pub const MAX_REBUILD_POINTS: usize = 256;

/// Knots of degree `p` averaged from `params` (clamped at 0 and 1).
pub(crate) fn averaged_knots(params: &[f64], p: usize) -> Vec<f64> {
    let n = params.len();
    let mut knots = vec![0.0; p + 1];
    for j in 1..n - p {
        knots.push(params[j..j + p].iter().sum::<f64>() / p as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    knots
}

/// The matrix of the degree-`p` basis functions (rows: `params`, columns: functions).
pub(crate) fn basis_matrix(params: &[f64], knots: &[f64], p: usize) -> Vec<Vec<f64>> {
    let n = params.len();
    let mut a = vec![vec![0.0; n]; n];
    for (r, t) in params.iter().enumerate() {
        let span = find_span(knots, n, p, *t);
        for (k, b) in basis(knots, span, *t, p).into_iter().enumerate() {
            if let Some(cell) = a[r].get_mut(span + k - p) {
                *cell = b;
            }
        }
    }
    a
}

impl Surface {
    /// The surface rebuilt with `degrees` (u, v) and `counts` control points (u, v): each count 2
    /// to [`MAX_REBUILD_POINTS`], each degree 1 to one less than its count.
    pub fn rebuild(&self, degrees: (usize, usize), counts: (usize, usize)) -> Result<Surface, NurbsError> {
        let (nu, nv) = counts;
        if !(2..=MAX_REBUILD_POINTS).contains(&nu) || !(2..=MAX_REBUILD_POINTS).contains(&nv) {
            return bad(format!("a rebuilt surface has 2 to {MAX_REBUILD_POINTS} control points each way"));
        }
        let (p, q) = (degrees.0.clamp(1, MAX_DEGREE).min(nu - 1), degrees.1.clamp(1, MAX_DEGREE).min(nv - 1));
        let ((u0, u1), (v0, v1)) = self.domain();
        let su: Vec<f64> = (0..nu).map(|i| i as f64 / (nu - 1) as f64).collect();
        let sv: Vec<f64> = (0..nv).map(|j| j as f64 / (nv - 1) as f64).collect();
        let (ku, kv) = (averaged_knots(&su, p), averaged_knots(&sv, q));
        // Along v: one system per column of samples (the matrix is shared).
        let samples: Vec<Vec<[f64; 4]>> = sv
            .iter()
            .map(|v| {
                su.iter()
                    .map(|u| {
                        let s = self.point(u0 + (u1 - u0) * u, v0 + (v1 - v0) * v);
                        [s.x, s.y, s.z, 1.0]
                    })
                    .collect()
            })
            .collect();
        let rows = loft::solve(basis_matrix(&sv, &kv, q), samples).ok_or_else(|| NurbsError::Invalid("the samples cannot be interpolated along v".into()))?;
        // Along u: the column results, one system per v control point.
        let across: Vec<Vec<[f64; 4]>> = (0..nu).map(|i| (0..nv).map(|j| rows.get(j).and_then(|r| r.get(i)).copied().unwrap_or_default()).collect()).collect();
        let solved = loft::solve(basis_matrix(&su, &ku, p), across).ok_or_else(|| NurbsError::Invalid("the samples cannot be interpolated along u".into()))?;
        let mut points = Vec::with_capacity(nu * nv);
        for row in &solved {
            points.extend(row.iter().map(|h| DVec3::new(h[0], h[1], h[2])));
        }
        Surface::new((p, q), (ku, kv), (nu, nv), points, vec![1.0; nu * nv])
    }
}
