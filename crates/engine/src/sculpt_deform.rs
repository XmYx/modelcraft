//! Shape deformers on the mesh being sculpted (`Command::SculptDeform`): bend, twist, taper,
//! shear, bulge and squash, the point deformers of the object deformer stack, run once on the
//! sculpt positions. The deformer works in a frame whose Y axis is the chosen axis through the
//! chosen centre, over the box that fits the mesh in that frame; the sculpt mesh then moves
//! towards the result as far as the mask allows (`SculptMesh::move_to`).

use glam::{Mat4, Quat, Vec3};
use modelcraft_ops::deform::{Context, Deformer, Limits, Time};

/// The deformer kinds a sculpt deform takes: the ones that move each point on its own.
pub const KINDS: &[&str] = &["bend", "twist", "taper", "shear", "bulge", "squash"];

/// Whether `d` is one of the [`KINDS`].
pub fn fits(d: &Deformer) -> bool {
    KINDS.contains(&d.kind())
}

/// The frame a deform works in: `axis` (any length but zero) becomes its Y axis and `center` its
/// origin. None when either is not a finite usable value.
pub fn frame(axis: Vec3, center: Vec3) -> Option<Mat4> {
    let up = axis.is_finite().then(|| axis.try_normalize()).flatten()?;
    if !center.is_finite() {
        return None;
    }
    Some(Mat4::from_quat(Quat::from_rotation_arc(up, Vec3::Y)) * Mat4::from_translation(-center))
}

/// Where `points` go under the deformer `d` in the frame `to_local`. Kinds other than the
/// [`KINDS`] leave them where they are.
pub fn targets(points: &[Vec3], d: &Deformer, to_local: Mat4) -> Vec<Vec3> {
    let mut out = points.to_vec();
    if !fits(d) {
        return out;
    }
    let d = d.sanitized();
    let weight = |_: Vec3| 1.0;
    let cx = Context { to_local, limits: Limits::default(), weight: &weight, topology: None, rest: None, target: None, time: Time::default(), curve: None };
    d.apply_points(&mut out, &cx);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_kinds() {
        assert!(frame(Vec3::ZERO, Vec3::ZERO).is_none());
        assert!(frame(Vec3::splat(f32::NAN), Vec3::ZERO).is_none());
        assert!(frame(Vec3::Y, Vec3::splat(f32::INFINITY)).is_none());
        let f = frame(Vec3::X * 3.0, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert!(f.transform_point3(Vec3::new(1.0, 2.0, 3.0)).length() < 1e-6);
        assert!(f.transform_vector3(Vec3::X).distance(Vec3::Y) < 1e-6);
        assert!(fits(&Deformer::Squash { amount: 0.5 }));
        assert!(!fits(&Deformer::Relax { iterations: 2, strength: 0.5 }));
        let p = vec![Vec3::ONE, -Vec3::ONE];
        assert_eq!(targets(&p, &Deformer::Relax { iterations: 2, strength: 0.5 }, Mat4::IDENTITY), p);
        let wild = targets(&p, &Deformer::Bend { angle: f32::INFINITY }, Mat4::IDENTITY);
        assert!(wild.iter().all(|q| q.is_finite()));
    }
}
