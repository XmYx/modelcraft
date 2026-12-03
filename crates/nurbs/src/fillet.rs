//! A rolling-ball fillet between two intersecting surfaces.
//!
//! A ball of radius r touches both surfaces when its centre c lies at signed distance r from each
//! (on a chosen side of each: the side the surface's normal points to, or the other). Given c,
//! each foot point comes from the closest point on that surface; the two conditions
//! dA(c) = r and dB(c) = r, whose gradients are the unit normals nA and nB at the foot points, are
//! solved by Newton's minimum-norm step for two equations in three unknowns:
//! c ← c − Jᵀ (J Jᵀ)⁻¹ (dA − r, dB − r) with J = [nA; nB].
//!
//! The centres form a curve running along nA × nB. It is traced from a seed (the grid point of
//! one surface whose ball best fits the other) in both directions by predicting a step along that
//! tangent and correcting it as above, the closest points warm-started from the last step, until a
//! contact runs off its surface's parameter range or the path closes on itself.
//!
//! At each centre the fillet's cross-section is the circular arc from the contact on the first
//! surface to the contact on the second, around the centre: a rational quadratic with ends on the
//! contacts, its middle point where the end tangents meet and its middle weight cos(θ/2), θ the
//! arc's angle (an exact circle). The arcs' homogeneous control rows are interpolated along the
//! path (as in [`Surface::loft`]), giving one rational surface, quadratic across and cubic along,
//! tangent to both surfaces along the contact curves.

use glam::DVec3;

use crate::rebuild::{averaged_knots, basis_matrix};
use crate::{NurbsError, Surface, bad, loft};

/// Most steps traced each way along the fillet.
pub const MAX_FILLET_STEPS: usize = 2048;
/// Most cross-sections the fillet surface is interpolated through.
const MAX_SECTIONS: usize = 192;

/// A fillet: its surface (u along the path, v across from the first surface to the second) and
/// the contact curves in each surface's parameters, in order along the path.
#[derive(Clone, Debug)]
pub struct Fillet {
    pub surface: Surface,
    pub contact_a: Vec<(f64, f64)>,
    pub contact_b: Vec<(f64, f64)>,
    /// Whether the path closed on itself (a fillet all the way round).
    pub closed: bool,
}

/// One ball position: its centre and the contact parameters on each surface.
#[derive(Clone, Copy, Debug)]
struct Ball {
    centre: DVec3,
    on_a: (f64, f64),
    on_b: (f64, f64),
}

struct Side<'a> {
    surface: &'a Surface,
    sign: f64,
}

impl Side<'_> {
    /// The foot point, the unit normal on the ball's side and the parameters, from `start`.
    fn foot(&self, c: DVec3, start: (f64, f64)) -> Option<(DVec3, DVec3, (f64, f64))> {
        let (u, v) = self.surface.closest_param_from(c, start);
        let n = self.surface.normal(u, v);
        (n.length_squared() > 0.5).then(|| (self.surface.point(u, v), n * self.sign, (u, v)))
    }

    fn on_edge(&self, (u, v): (f64, f64)) -> bool {
        let ((u0, u1), (v0, v1)) = self.surface.domain();
        let (eu, ev) = ((u1 - u0) * 1e-7, (v1 - v0) * 1e-7);
        u <= u0 + eu || u >= u1 - eu || v <= v0 + ev || v >= v1 - ev
    }
}

/// Correct `c` onto the centre curve (both distances r), warm-started from `start`.
fn settle(a: &Side, b: &Side, r: f64, mut c: DVec3, start: ((f64, f64), (f64, f64))) -> Option<Ball> {
    let (mut sa, mut sb) = start;
    for _ in 0..40 {
        let (pa, na, ua) = a.foot(c, sa)?;
        let (pb, nb, ub) = b.foot(c, sb)?;
        (sa, sb) = (ua, ub);
        let (fa, fb) = ((c - pa).dot(na) - r, (c - pb).dot(nb) - r);
        if fa.abs() < r * 1e-10 && fb.abs() < r * 1e-10 {
            return Some(Ball { centre: c, on_a: ua, on_b: ub });
        }
        let g = na.dot(nb);
        let det = 1.0 - g * g;
        if det < 1e-10 {
            return None;
        }
        let (y0, y1) = ((fa - g * fb) / det, (fb - g * fa) / det);
        c -= na * y0 + nb * y1;
    }
    None
}

/// The rolling-ball fillet of `radius` between `a` and `b`, the ball on the side of each that its
/// normal points to (`flip_a`, `flip_b`: the other side).
pub fn fillet(a: &Surface, flip_a: bool, b: &Surface, flip_b: bool, radius: f64) -> Result<Fillet, NurbsError> {
    if !(radius.is_finite() && radius > 0.0) {
        return bad("a fillet's radius must be above zero");
    }
    let (sa, sb) = (Side { surface: a, sign: if flip_a { -1.0 } else { 1.0 } }, Side { surface: b, sign: if flip_b { -1.0 } else { 1.0 } });
    let size = a.points.iter().chain(&b.points).fold(0.0f64, |m, p| m.max(p.abs().max_element())).max(1e-9);
    // Seed: the grid point of `a` whose ball (on its side) best touches `b`.
    let ((u0, u1), (v0, v1)) = a.domain();
    let mut seed: Option<(f64, Ball)> = None;
    for i in 0..=20 {
        for j in 0..=20 {
            let (u, v) = (u0 + (u1 - u0) * i as f64 / 20.0, v0 + (v1 - v0) * j as f64 / 20.0);
            let n = a.normal(u, v);
            if n.length_squared() < 0.5 {
                continue;
            }
            let c = a.point(u, v) + n * sa.sign * radius;
            let start_b = b.closest_param(c);
            let Some((pb, nb, _)) = sb.foot(c, start_b) else { continue };
            let miss = ((c - pb).dot(nb) - radius).abs();
            if seed.as_ref().is_none_or(|(m, _)| miss < *m)
                && let Some(ball) = settle(&sa, &sb, radius, c, ((u, v), start_b))
            {
                seed = Some((miss, ball));
            }
        }
    }
    let Some((_, first)) = seed else { return bad("the surfaces do not meet within reach of that radius on those sides") };
    // Trace both ways along nA × nB.
    let h = (radius * 0.4).min(size * 0.02).max(size * 1e-4);
    let trace = |dir: f64, closed: &mut bool| -> Vec<Ball> {
        let mut out = Vec::new();
        let mut at = first;
        for step in 0..MAX_FILLET_STEPS {
            let (Some((_, na, _)), Some((_, nb, _))) = (sa.foot(at.centre, at.on_a), sb.foot(at.centre, at.on_b)) else { break };
            let Some(t) = na.cross(nb).try_normalize() else { break };
            let Some(next) = settle(&sa, &sb, radius, at.centre + t * h * dir, (at.on_a, at.on_b)) else { break };
            if step > 3 && next.centre.distance(first.centre) < h * 0.6 {
                *closed = true;
                break;
            }
            out.push(next);
            at = next;
            if sa.on_edge(next.on_a) || sb.on_edge(next.on_b) {
                break;
            }
        }
        out
    };
    let mut closed = false;
    let ahead = trace(1.0, &mut closed);
    let behind = if closed { Vec::new() } else { trace(-1.0, &mut closed) };
    let path: Vec<Ball> = behind.into_iter().rev().chain(std::iter::once(first)).chain(ahead).collect();
    if path.len() < 4 {
        return bad("the fillet is too short to make (the surfaces barely meet within that radius)");
    }
    // Cross-sections, evenly picked along the path, as rational quadratic arcs.
    let k = path.len().min(MAX_SECTIONS);
    let picks: Vec<Ball> = (0..k).map(|i| path[i * (path.len() - 1) / (k - 1)]).collect();
    let mut rows: Vec<Vec<[f64; 4]>> = Vec::with_capacity(k);
    for ball in &picks {
        let (pa, pb) = (a.point(ball.on_a.0, ball.on_a.1), b.point(ball.on_b.0, ball.on_b.1));
        let (va, vb) = (pa - ball.centre, pb - ball.centre);
        let cos = (va.dot(vb) / (va.length() * vb.length())).clamp(-1.0, 1.0);
        let theta = cos.acos();
        if theta < 1e-6 || theta > std::f64::consts::PI - 1e-6 {
            return bad("the surfaces meet too flat or too sharply here for a round fillet");
        }
        let w = (theta * 0.5).cos();
        let Some(mid) = (va + vb).try_normalize() else { return bad("the fillet's arc has no middle here") };
        let corner = ball.centre + mid * (radius / w);
        rows.push(vec![[pa.x, pa.y, pa.z, 1.0], [corner.x * w, corner.y * w, corner.z * w, w], [pb.x, pb.y, pb.z, 1.0]]);
    }
    let mut params = vec![0.0; k];
    for i in 1..k {
        params[i] = params[i - 1] + picks[i].centre.distance(picks[i - 1].centre);
    }
    let total = params[k - 1];
    if total.is_nan() || total <= 0.0 {
        return bad("the fillet has no length");
    }
    for t in &mut params {
        *t /= total;
    }
    let p = 3.min(k - 1);
    let knots_u = averaged_knots(&params, p);
    let solved =
        loft::solve(basis_matrix(&params, &knots_u, p), rows).ok_or_else(|| NurbsError::Invalid("the fillet's sections cannot be interpolated".into()))?;
    let mut points = Vec::with_capacity(k * 3);
    let mut weights = Vec::with_capacity(k * 3);
    for row in &solved {
        for h in row {
            if h[3].is_nan() || h[3] <= 0.0 {
                return bad("the fillet's weights cannot be blended along it");
            }
            points.push(DVec3::new(h[0], h[1], h[2]) / h[3]);
            weights.push(h[3]);
        }
    }
    let surface = Surface::new((p, 2), (knots_u, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]), (k, 3), points, weights)?;
    Ok(Fillet { surface, contact_a: picks.iter().map(|b| b.on_a).collect(), contact_b: picks.iter().map(|b| b.on_b).collect(), closed })
}
