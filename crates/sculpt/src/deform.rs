//! Whole-mesh moves on the mesh being sculpted: every visible vertex goes towards a target
//! position as far as its mask allows (a fully masked vertex stays put, hidden ones are left
//! alone), as one undo step like a stroke. The engine's sculpt deform (bend, twist, taper and the
//! rest) computes the targets with the object deformers and moves the mesh through this.

use glam::Vec3;

use crate::{SculptMesh, StrokeUndo};

impl SculptMesh {
    /// The middle of the box around the mesh's points (the origin for an empty mesh).
    pub fn bounds_center(&self) -> Vec3 {
        if self.positions.is_empty() {
            return Vec3::ZERO;
        }
        let (lo, hi) = self.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        (lo + hi) * 0.5
    }

    /// Move each visible vertex towards its place in `targets` (one per vertex, in mesh space),
    /// as far as its mask allows. A stroke in progress, a list of the wrong length or targets
    /// that are not finite change nothing (the latter only for their own vertex).
    pub fn move_to(&mut self, targets: &[Vec3]) -> StrokeUndo {
        let mut u = StrokeUndo::default();
        if self.stroke.is_some() || targets.len() != self.positions.len() {
            return u;
        }
        for (v, q) in targets.iter().enumerate() {
            let (Some(p), Some(m)) = (self.positions.get(v).copied(), self.mask.get(v).copied()) else { continue };
            let w = 1.0 - m.clamp(0.0, 1.0);
            if w <= 0.0 || self.vertex_hidden(v as u32) {
                continue;
            }
            let q = p + (*q - p) * w;
            if !q.is_finite() || q == p {
                continue;
            }
            if let Some(x) = self.positions.get_mut(v) {
                *x = q;
            }
            u.indices.push(v as u32);
            u.before.push(p);
            u.after.push(q);
            u.mask_before.push(m);
            u.mask_after.push(m);
        }
        self.update_normals(&u.indices);
        self.refit_around(&u.indices);
        u
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Quat};
    use modelcraft_ops::deform::{Context, Deformer, Limits, Time};
    use modelcraft_ops::primitives::Primitive;

    fn frame(axis: Vec3, center: Vec3) -> Mat4 {
        Mat4::from_quat(Quat::from_rotation_arc(axis.normalize(), Vec3::Y)) * Mat4::from_translation(-center)
    }

    /// What the engine does: the deformer's targets, then the masked move.
    fn deform(m: &mut SculptMesh, d: &Deformer, to_local: Mat4) -> StrokeUndo {
        let mut t = m.positions.clone();
        let weight = |_: Vec3| 1.0;
        let cx = Context { to_local, limits: Limits::default(), weight: &weight, topology: None, rest: None, target: None, time: Time::default(), curve: None };
        d.apply_points(&mut t, &cx);
        m.move_to(&t)
    }

    /// A box 0.5 wide and 2 tall, finely cut so it can bend.
    fn column() -> SculptMesh {
        let m = Primitive::Cube { size: Vec3::new(0.5, 2.0, 0.5), segments: 8 }.build().unwrap();
        SculptMesh::new(&m, None, None)
    }

    #[test]
    fn a_bend_curls_the_top_over_and_undo_puts_it_back() {
        let mut m = column();
        let before = m.positions.clone();
        let f = frame(Vec3::Y, m.bounds_center());
        let u = deform(&mut m, &Deformer::Bend { angle: 90.0 }, f);
        assert!(!u.is_empty());
        // Bent a quarter turn around Z: the top now faces sideways, so its points spread in Y.
        let top: Vec<Vec3> = before.iter().zip(&m.positions).filter(|(p, _)| p.y > 0.999).map(|(_, q)| *q).collect();
        assert!(!top.is_empty());
        let spread = top.iter().map(|p| p.y).fold(f32::MIN, f32::max) - top.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        assert!(spread > 0.4, "the top turned on its side: {spread}");
        // The bottom stays where it was.
        for (p, q) in before.iter().zip(&m.positions) {
            if p.y < -0.999 {
                assert!(p.distance(*q) < 1e-4);
            }
        }
        m.apply_undo(&u, false);
        for (p, q) in before.iter().zip(&m.positions) {
            assert!(p.distance(*q) < 1e-6);
        }
    }

    #[test]
    fn the_mask_holds_vertices_back() {
        let mut m = column();
        let before = m.positions.clone();
        // Mask the right half fully.
        for (v, p) in before.iter().enumerate() {
            if p.x > 0.0
                && let Some(k) = m.mask.get_mut(v)
            {
                *k = 1.0;
            }
        }
        let f = frame(Vec3::Y, m.bounds_center());
        deform(&mut m, &Deformer::Twist { angle: 60.0 }, f);
        let mut moved = 0;
        for (p, q) in before.iter().zip(&m.positions) {
            if p.x > 0.0 {
                assert_eq!(p, q, "masked");
            } else if p.distance(*q) > 1e-4 {
                moved += 1;
            }
        }
        assert!(moved > 0);
    }

    #[test]
    fn the_axis_picks_the_direction_and_bad_targets_change_nothing() {
        // Taper along X: the far end in X grows in Y and Z, the near end in X does not.
        let mut m = column();
        let before = m.positions.clone();
        let f = frame(Vec3::X, m.bounds_center());
        deform(&mut m, &Deformer::Taper { amount: 1.0 }, f);
        let far = before.iter().zip(&m.positions).filter(|(p, _)| p.x > 0.249).map(|(p, q)| q.y.abs() - p.y.abs()).fold(f32::MIN, f32::max);
        let near = before.iter().zip(&m.positions).filter(|(p, _)| p.x < -0.249).map(|(p, q)| (q.y.abs() - p.y.abs()).abs()).fold(0.0, f32::max);
        assert!(far > 0.5 && near < 1e-4, "far {far}, near {near}");

        let mut m = column();
        let before = m.positions.clone();
        assert!(m.move_to(&before[1..]).is_empty(), "wrong length");
        let mut wild = before.clone();
        wild[0] = Vec3::splat(f32::NAN);
        wild[1] = Vec3::splat(f32::INFINITY);
        wild[2] += Vec3::X;
        let u = m.move_to(&wild);
        assert_eq!(u.indices, vec![2]);
        assert!(m.positions.iter().all(|p| p.is_finite()));
    }
}
