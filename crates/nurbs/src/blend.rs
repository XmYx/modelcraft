//! A blend surface between two surface edges, tangent to both (G1).
//!
//! Along the two chosen edges, at evenly spaced parameters, each surface gives its edge point and
//! its outward cross-edge tangent (the first derivative across the edge, pointing away from the
//! surface). Across the gap a cubic Bézier runs from one edge to the other: P0 on the first edge,
//! P1 = P0 + k·(its outward tangent), P2 = Q0 + k·(the second's outward tangent), P3 = Q0 on the
//! second edge, with k the tension times half the gap. A cubic's end tangent points to its second
//! control point, so the blend leaves the first surface and meets the second along their tangent
//! planes. The four control rows are then interpolated along the edges (the same tensor
//! interpolation as [`Surface::rebuild`]), giving one B-spline surface: cubic across, cubic along,
//! exact on both edges and tangent to both at every sample.
//!
//! When the second edge runs the other way, it is reversed, so the blend does not twist.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use crate::rebuild::{averaged_knots, basis_matrix};
use crate::{NurbsError, Surface, bad, loft};

/// Most samples taken along the edges.
pub const MAX_BLEND_SAMPLES: usize = 256;

/// One of a surface's four edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    /// u at its start, v running along.
    #[default]
    U0,
    /// u at its end.
    U1,
    /// v at its start, u running along.
    V0,
    /// v at its end.
    V1,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::U0, Edge::U1, Edge::V0, Edge::V1];
}

impl Surface {
    /// The point of `edge` at `t` (0 to 1 along it) and the outward tangent across it there.
    pub fn edge_sample(&self, edge: Edge, t: f64) -> (DVec3, DVec3) {
        let ((u0, u1), (v0, v1)) = self.domain();
        let (u, v, sign, across_u) = match edge {
            Edge::U0 => (u0, v0 + (v1 - v0) * t, -1.0, true),
            Edge::U1 => (u1, v0 + (v1 - v0) * t, 1.0, true),
            Edge::V0 => (u0 + (u1 - u0) * t, v0, -1.0, false),
            Edge::V1 => (u0 + (u1 - u0) * t, v1, 1.0, false),
        };
        let (p, su, sv) = self.eval(u, v);
        (p, if across_u { su } else { sv } * sign)
    }
}

/// The blend from `a`'s edge `edge_a` to `b`'s edge `edge_b`, with `tension` (above zero; 1 is a
/// round blend) and `samples` along the edges (4 to [`MAX_BLEND_SAMPLES`]). u runs along the
/// edges, v across: v = 0 is `a`'s edge, v = 1 `b`'s.
pub fn blend(a: &Surface, edge_a: Edge, b: &Surface, edge_b: Edge, tension: f64, samples: usize) -> Result<Surface, NurbsError> {
    if !(tension.is_finite() && tension > 0.0) {
        return bad("a blend's tension must be above zero");
    }
    let n = samples.clamp(4, MAX_BLEND_SAMPLES);
    let ts: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    // Reverse the second edge when its far end is nearer the first edge's start.
    let start = a.edge_sample(edge_a, 0.0).0;
    let flip = b.edge_sample(edge_b, 1.0).0.distance(start) < b.edge_sample(edge_b, 0.0).0.distance(start);
    let mut rows: Vec<Vec<[f64; 4]>> = Vec::with_capacity(n);
    for t in &ts {
        let (pa, da) = a.edge_sample(edge_a, *t);
        let (pb, db) = b.edge_sample(edge_b, if flip { 1.0 - t } else { *t });
        let gap = pa.distance(pb);
        let (Some(ta), Some(tb)) = (da.try_normalize(), db.try_normalize()) else {
            return bad("an edge has no direction across it here (a pole?); pick another edge");
        };
        if gap.is_nan() || gap <= 1e-12 {
            return bad("the two edges touch; there is no gap to blend");
        }
        let k = tension * gap * 0.5;
        let controls = [pa, pa + ta * k, pb + tb * k, pb];
        rows.push(controls.iter().map(|p| [p.x, p.y, p.z, 1.0]).collect());
    }
    // Along the edges: the four control rows interpolated at the sample parameters.
    let p = 3.min(n - 1);
    let knots_u = averaged_knots(&ts, p);
    let solved = loft::solve(basis_matrix(&ts, &knots_u, p), rows).ok_or_else(|| NurbsError::Invalid("the edges cannot be interpolated".into()))?;
    let mut points = Vec::with_capacity(n * 4);
    for row in &solved {
        points.extend(row.iter().map(|h| DVec3::new(h[0], h[1], h[2])));
    }
    let knots_v = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    Surface::new((p, 3), (knots_u, knots_v), (n, 4), points, vec![1.0; n * 4])
}
