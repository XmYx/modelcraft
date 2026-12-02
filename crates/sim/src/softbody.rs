//! Soft bodies: the cloth solver with two more constraints that make a closed mesh behave like a
//! filled, springy object.
//!
//! - **Volume**: one constraint on the signed volume of the closed surface (the sum over its
//!   triangles of `a · (b × c) / 6`), held at its rest value with a compliance, as in
//!   "XPBD: Position-Based Simulation of Compliant Constrained Dynamics" (Macklin, Müller,
//!   Chentanez, 2016). Its gradient at a vertex is the sum, over the triangles around it, of the
//!   cross product of the triangle's other two corners over six.
//! - **Shape**: shape matching from "Meshless Deformations Based on Shape Matching" (Müller,
//!   Heidelberger, Teschner, Gross, 2005): every vertex is pulled toward where the best rigid
//!   motion of the rest shape puts it. The rotation comes from the polar decomposition of the
//!   moment matrix, found with the incremental quaternion method of "A Robust Method to Extract
//!   the Rotational Part of Deformations" (Müller, Bender, Chentanez, Macklin, 2016), warm started
//!   from the last step so it needs few iterations.
//!
//! Both are plain functions of the positions so they test on their own.

use glam::{Mat3, Quat, Vec3};

/// The signed volume enclosed by triangles (positive when they wind counter-clockwise seen from
/// outside).
pub fn signed_volume(x: &[Vec3], tris: &[[u32; 3]]) -> f32 {
    let mut v = 0.0f64;
    for t in tris {
        let (Some(a), Some(b), Some(c)) = (x.get(t[0] as usize), x.get(t[1] as usize), x.get(t[2] as usize)) else { continue };
        v += f64::from(a.dot(b.cross(*c)));
    }
    (v / 6.0) as f32
}

/// Move `p` so its volume comes back toward `rest`. `w` are inverse masses (0: pinned),
/// `compliance` is `α / dt²` (0: exact), `grad` is scratch space. Returns the multiplier.
pub fn project_volume(p: &mut [Vec3], w: &[f32], tris: &[[u32; 3]], rest: f32, compliance: f32, grad: &mut Vec<Vec3>) -> f32 {
    grad.clear();
    grad.resize(p.len(), Vec3::ZERO);
    let mut volume = 0.0f64;
    for t in tris {
        let (i, j, k) = (t[0] as usize, t[1] as usize, t[2] as usize);
        if i >= p.len() || j >= p.len() || k >= p.len() {
            continue;
        }
        let (a, b, c) = (p[i], p[j], p[k]);
        volume += f64::from(a.dot(b.cross(c)));
        grad[i] += b.cross(c) / 6.0;
        grad[j] += c.cross(a) / 6.0;
        grad[k] += a.cross(b) / 6.0;
    }
    let c = (volume / 6.0) as f32 - rest;
    let denom: f32 = grad.iter().zip(w).map(|(g, w)| w * g.length_squared()).sum::<f32>() + compliance;
    if denom <= 1e-12 || !c.is_finite() || !denom.is_finite() {
        return 0.0;
    }
    let lambda = -c / denom;
    for ((q, g), w) in p.iter_mut().zip(grad.iter()).zip(w) {
        *q += *g * (lambda * w);
    }
    lambda
}

/// Turn `q` toward the rotational part of `a` (its polar decomposition), at most `iterations` times.
pub fn extract_rotation(a: Mat3, q: &mut Quat, iterations: u32) {
    for _ in 0..iterations {
        let r = Mat3::from_quat(*q);
        let num = r.x_axis.cross(a.x_axis) + r.y_axis.cross(a.y_axis) + r.z_axis.cross(a.z_axis);
        let den = (r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis)).abs() + 1e-9;
        let omega = num / den;
        let angle = omega.length();
        if !angle.is_finite() || angle < 1e-9 {
            break;
        }
        *q = (Quat::from_axis_angle(omega / angle, angle) * *q).normalize();
    }
    if !q.is_finite() {
        *q = Quat::IDENTITY;
    }
}

/// The rest shape for shape matching: every vertex relative to the rest centre of mass.
#[derive(Clone, Debug, Default)]
pub struct ShapeMatch {
    rest: Vec<Vec3>,
    mass: Vec<f32>,
    rotation: Quat,
}

impl ShapeMatch {
    /// From rest positions and masses.
    pub fn new(x: &[Vec3], mass: &[f32]) -> ShapeMatch {
        let total: f32 = mass.iter().sum::<f32>().max(1e-12);
        let com = x.iter().zip(mass).fold(Vec3::ZERO, |s, (p, m)| s + *p * *m) / total;
        ShapeMatch { rest: x.iter().map(|p| *p - com).collect(), mass: mass.to_vec(), rotation: Quat::IDENTITY }
    }

    pub fn reset(&mut self) {
        self.rotation = Quat::IDENTITY;
    }

    /// The rotation found by the last projection.
    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    /// Pull every free vertex (inverse mass above zero) `stiffness` of the way to its goal.
    pub fn project(&mut self, p: &mut [Vec3], w: &[f32], stiffness: f32) {
        if self.rest.len() != p.len() || stiffness <= 0.0 {
            return;
        }
        let total: f32 = self.mass.iter().sum::<f32>().max(1e-12);
        let com = p.iter().zip(&self.mass).fold(Vec3::ZERO, |s, (q, m)| s + *q * *m) / total;
        let mut a = Mat3::ZERO;
        for ((q, r), m) in p.iter().zip(&self.rest).zip(&self.mass) {
            let d = (*q - com) * *m;
            // Σ m (p - c) q₀ᵀ, column by column.
            a += Mat3::from_cols(d * r.x, d * r.y, d * r.z);
        }
        extract_rotation(a, &mut self.rotation, 4);
        let k = stiffness.clamp(0.0, 1.0);
        for ((q, r), w) in p.iter_mut().zip(&self.rest).zip(w) {
            if *w > 0.0 {
                let goal = com + self.rotation * *r;
                *q += (goal - *q) * k;
            }
        }
    }
}
