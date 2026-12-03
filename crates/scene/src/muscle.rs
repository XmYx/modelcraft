//! Muscles: a deformer in a mesh's stack that bulges the skin over a muscle running between two
//! objects (usually joints), and lets the skin slide over it.
//!
//! The muscle is a spindle along the line from its origin to its insertion, `radius` thick in
//! the middle. It keeps its volume: when the two ends come closer than its rest length the
//! spindle grows thicker by the square root of how much shorter it is, and thinner when it is
//! stretched. Points of the skin within reach of the line move out (or in) by the change in the
//! spindle's thickness where they are, fully within `radius` of the line and fading to nothing at
//! twice that. `bulge` scales the effect. With `slide`, the moved points then relax along the
//! skin, in proportion to how much the muscle changed shape (their neighbours' average with the part towards or away from the muscle taken out), so
//! the skin slides over the muscle instead of stretching in place.

use glam::Vec3;
use modelcraft_mesh::PolyMesh;
use serde::{Deserialize, Serialize};

use crate::ObjectId;

/// Relaxation passes of the sliding skin.
pub const SLIDE_PASSES: usize = 3;
/// The spindle thickens at most this many times (and thins to its inverse).
pub const MAX_SWELL: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Muscle {
    pub origin: ObjectId,
    pub insertion: ObjectId,
    /// Thickness in the middle at rest (mesh units).
    pub radius: f32,
    /// The distance between the ends at rest.
    pub rest_length: f32,
    /// How much of the volume change shows (0 none, 1 all, more exaggerates).
    #[serde(default = "one")]
    pub bulge: f32,
    /// How freely the skin slides over the muscle (0..1).
    #[serde(default)]
    pub slide: f32,
}

fn one() -> f32 {
    1.0
}

impl Muscle {
    /// The same muscle with every number finite and within its range.
    pub fn sanitized(self) -> Muscle {
        let fix = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        Muscle {
            radius: fix(self.radius, 1e-5, 1e4, 0.1),
            rest_length: fix(self.rest_length, 1e-5, 1e6, 1.0),
            bulge: fix(self.bulge, 0.0, 10.0, 1.0),
            slide: fix(self.slide, 0.0, 1.0, 0.0),
            ..self
        }
    }

    /// How many times thicker the spindle is when its ends are `length` apart.
    pub fn swell(&self, length: f32) -> f32 {
        if length <= 1e-9 || !length.is_finite() {
            return 1.0;
        }
        (self.rest_length / length).clamp(1.0 / (MAX_SWELL * MAX_SWELL), MAX_SWELL * MAX_SWELL).sqrt()
    }
}

/// Deform `points` (the mesh's points, in its space; `mesh` gives their neighbours) by a muscle
/// running from `a` to `b` in the same space. Returns how many points moved.
pub fn apply(points: &mut [Vec3], mesh: &PolyMesh, a: Vec3, b: Vec3, m: &Muscle) -> usize {
    let axis = b - a;
    let len = axis.length();
    if !len.is_finite() || len <= 1e-6 || !a.is_finite() {
        return 0;
    }
    let dir = axis / len;
    let m = m.sanitized();
    let grow = (m.swell(len) - 1.0) * m.bulge;
    let (inner, reach) = (m.radius, m.radius * 2.0);
    // Each point's share of the muscle and its way out from the line.
    let mut share = vec![0.0f32; points.len()];
    let mut outward = vec![Vec3::ZERO; points.len()];
    let mut moved = 0;
    for (i, p) in points.iter_mut().enumerate() {
        let t = (*p - a).dot(dir) / len;
        if !(0.0..=1.0).contains(&t) {
            continue;
        }
        let radial = *p - (a + dir * (t * len));
        let d = radial.length();
        if d > reach || d <= 1e-9 {
            continue;
        }
        let f = if d <= inner {
            1.0
        } else {
            let x = (d - inner) / (reach - inner);
            1.0 - x * x * (3.0 - 2.0 * x)
        };
        let profile = (std::f32::consts::PI * t).sin();
        let out = radial / d;
        let push = m.radius * grow * profile * f;
        if push.abs() > 1e-9 {
            *p += out * push;
            moved += 1;
        }
        if let (Some(s), Some(o)) = (share.get_mut(i), outward.get_mut(i)) {
            // Only where the muscle changed shape: a muscle at rest leaves the skin alone.
            *s = f * profile * (grow.abs() * 4.0).min(1.0);
            *o = out;
        }
    }
    // The skin slides: relax the touched points along the skin, never towards or away from it.
    if m.slide > 0.0 && mesh.vertex_count() == points.len() {
        for _ in 0..SLIDE_PASSES {
            let before = points.to_vec();
            for (i, p) in points.iter_mut().enumerate() {
                let s = share.get(i).copied().unwrap_or(0.0) * m.slide;
                if s <= 1e-6 {
                    continue;
                }
                let (mut sum, mut n) = (Vec3::ZERO, 0usize);
                for v in mesh.vertex_neighbors(i as u32).take(64) {
                    if let Some(q) = before.get(v as usize) {
                        sum += *q;
                        n += 1;
                    }
                }
                if n == 0 {
                    continue;
                }
                let o = outward.get(i).copied().unwrap_or(Vec3::ZERO);
                let mut delta = sum / n as f32 - *p;
                delta -= o * delta.dot(o);
                let next = *p + delta * (0.5 * s);
                if next.is_finite() {
                    *p = next;
                }
            }
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shorter_muscle_thickens_by_the_square_root_and_a_longer_one_thins() {
        let m = Muscle { origin: ObjectId(1), insertion: ObjectId(2), radius: 0.2, rest_length: 2.0, bulge: 1.0, slide: 0.0 };
        assert!((m.swell(2.0) - 1.0).abs() < 1e-6);
        assert!((m.swell(1.0) - 2f32.sqrt()).abs() < 1e-5, "half as long: √2 as thick keeps the volume of a spindle");
        assert!(m.swell(4.0) < 1.0);
        assert!(m.swell(0.0) == 1.0 && m.swell(f32::NAN) == 1.0);
        assert!(m.swell(1e-7) <= MAX_SWELL + 1e-4);
        let bad = Muscle { radius: f32::NAN, rest_length: -1.0, bulge: f32::INFINITY, slide: 7.0, ..m }.sanitized();
        assert!(bad.radius > 0.0 && bad.rest_length > 0.0 && bad.bulge.is_finite() && bad.slide <= 1.0);
    }

    #[test]
    fn points_over_the_middle_of_a_shortened_muscle_move_out_and_far_ones_stay() {
        let m = Muscle { origin: ObjectId(1), insertion: ObjectId(2), radius: 0.2, rest_length: 2.0, bulge: 1.0, slide: 0.0 };
        let mut pts = vec![Vec3::new(0.15, 0.5, 0.0), Vec3::new(0.15, 0.02, 0.0), Vec3::new(3.0, 0.5, 0.0), Vec3::new(0.0, 5.0, 0.0)];
        let before = pts.clone();
        let mesh = PolyMesh::default();
        let n = apply(&mut pts, &mesh, Vec3::ZERO, Vec3::Y, &m);
        assert!(n >= 1);
        assert!(pts[0].x > before[0].x + 0.05, "over the middle it bulges out: {:?}", pts[0]);
        assert!((pts[1] - before[1]).length() < (pts[0] - before[0]).length(), "less near the end");
        assert_eq!(pts[2], before[2], "out of reach");
        assert_eq!(pts[3], before[3], "past the end");
        // At its rest length nothing moves; with no length nothing happens.
        let mut same = before.clone();
        assert_eq!(apply(&mut same, &mesh, Vec3::ZERO, Vec3::Y * 2.0, &m), 0);
        assert_eq!(apply(&mut same, &mesh, Vec3::ZERO, Vec3::ZERO, &m), 0);
        assert_eq!(same, before);
    }
}
