//! Triangles that move while the shutter is open (motion blur).
//!
//! Each moving triangle has its corners at `keys` moments spread evenly over the shutter
//! interval, which is normalised to `0..=1`; between two keys the corners move in a straight
//! line. A ray carries its own moment `time` (distributed ray tracing, Cook, Porter and Carpenter
//! 1984): the triangle it is tested against is the one at that moment. The tree is an ordinary
//! [`Bvh`] whose boxes hold every key of their triangles; since a corner moving in a straight line
//! stays inside the box of its two ends, the box of all keys bounds the triangle over the whole
//! interval (the bounding idea of motion hierarchies, e.g. Grünschloß et al., "MSBVH: An Efficient
//! Acceleration Data Structure for Ray Traced Motion Blur", 2011, without their splits).
//!
//! Static triangles stay in their own tree, untouched, so a scene with nothing moving traces
//! exactly as before.

use glam::{Vec3, Vec3A};

use crate::{Aabb, Bvh, Hit, PrimInfo, Ray, TriAccel, hit_triangle};

/// Most keys a moving triangle may have.
pub const MAX_KEYS: usize = 9;
/// Most moving triangles times keys one tree holds (each costs 36 bytes of corners).
pub const MAX_KEYED_TRIANGLES: usize = 16 << 20;

/// Moving triangles and the tree over their paths.
#[derive(Clone, Debug, Default)]
pub struct MotionBvh {
    pub bvh: Bvh,
    /// Keys per triangle (2 to [`MAX_KEYS`]).
    pub keys: usize,
    /// Corners in leaf order: slot `s`, key `k` at `s * keys + k`.
    pub corners: Vec<[Vec3A; 3]>,
}

/// Where `time` (0..=1, clamped) falls between keys: the key before it and how far towards the next.
#[inline]
pub fn key_at(time: f32, keys: usize) -> (usize, f32) {
    let segments = keys.saturating_sub(1).max(1);
    let t = if time.is_finite() { time.clamp(0.0, 1.0) } else { 0.5 } * segments as f32;
    let k = (t.floor() as usize).min(segments - 1);
    (k, t - k as f32)
}

impl MotionBvh {
    /// Build over `count` triangles given as `keys` corner sets each, triangle by triangle
    /// (`corners[i * keys + k]`). `None` when the counts do not fit (fewer than two or more than
    /// [`MAX_KEYS`] keys, a length that is not a multiple, or more than [`MAX_KEYED_TRIANGLES`]).
    /// Triangles with a corner that is not finite at any key are left out.
    pub fn build(corners: &[[Vec3; 3]], keys: usize) -> Option<MotionBvh> {
        if !(2..=MAX_KEYS).contains(&keys) || !corners.len().is_multiple_of(keys) || corners.len() > MAX_KEYED_TRIANGLES {
            return None;
        }
        let prims: Vec<PrimInfo> = corners
            .chunks_exact(keys)
            .map(|tri_keys| {
                // A corner that is not finite at any key leaves the triangle out: growing a box by
                // NaN keeps the other corners' box, so it has to be checked here.
                if !tri_keys.iter().flatten().all(|c| c.is_finite()) {
                    let nan = Vec3A::splat(f32::NAN);
                    return PrimInfo { bounds: Aabb { min: nan, max: nan }, centroid: nan };
                }
                let mut b = Aabb::EMPTY;
                for c in tri_keys.iter().flatten() {
                    b.grow(Vec3A::from(*c));
                }
                PrimInfo { bounds: b, centroid: b.centroid() }
            })
            .collect();
        let bvh = Bvh::build(&prims);
        let mut leaf = Vec::with_capacity(bvh.prim_order.len() * keys);
        for i in &bvh.prim_order {
            let at = *i as usize * keys;
            for k in 0..keys {
                let t = corners.get(at + k).copied().unwrap_or([Vec3::ZERO; 3]);
                leaf.push(t.map(Vec3A::from));
            }
        }
        Some(MotionBvh { bvh, keys, corners: leaf })
    }

    pub fn is_empty(&self) -> bool {
        self.bvh.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.bvh.prim_order.len()
    }

    /// The corners of the triangle in leaf slot `slot` at `time`.
    #[inline]
    pub fn corners_at(&self, slot: usize, time: f32) -> Option<[Vec3A; 3]> {
        let (k, f) = key_at(time, self.keys);
        let a = self.corners.get(slot * self.keys + k)?;
        let b = self.corners.get(slot * self.keys + k + 1)?;
        Some([a[0].lerp(b[0], f), a[1].lerp(b[1], f), a[2].lerp(b[2], f)])
    }

    /// The closest hit at `time` that `accept` takes; `Hit::prim` is the triangle's index in the
    /// build input.
    #[inline]
    pub fn intersect_with(&self, ray: &Ray, time: f32, mut accept: impl FnMut(&Hit) -> bool) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        self.bvh.traverse(ray, |first, count, tmax| {
            for slot in first as usize..(first + count) as usize {
                let Some(c) = self.corners_at(slot, time) else { break };
                let tri = TriAccel { p0: c[0], e1: c[1] - c[0], e2: c[2] - c[0] };
                if let Some((t, u, v)) = hit_triangle(&tri, ray, *tmax) {
                    let hit = Hit { t, u, v, prim: self.bvh.prim_order.get(slot).copied().unwrap_or(0), inst: crate::NO_INSTANCE };
                    if accept(&hit) {
                        *tmax = t;
                        best = Some(hit);
                    }
                }
            }
            false
        });
        best
    }

    /// Whether a triangle accepted by `blocks` lies inside the ray's interval at `time`.
    #[inline]
    pub fn occluded_with(&self, ray: &Ray, time: f32, mut blocks: impl FnMut(&Hit) -> bool) -> bool {
        let mut found = false;
        self.bvh.traverse(ray, |first, count, tmax| {
            for slot in first as usize..(first + count) as usize {
                let Some(c) = self.corners_at(slot, time) else { break };
                let tri = TriAccel { p0: c[0], e1: c[1] - c[0], e2: c[2] - c[0] };
                if let Some((t, u, v)) = hit_triangle(&tri, ray, *tmax) {
                    let hit = Hit { t, u, v, prim: self.bvh.prim_order.get(slot).copied().unwrap_or(0), inst: crate::NO_INSTANCE };
                    if blocks(&hit) {
                        found = true;
                        return true;
                    }
                }
            }
            false
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri_at(x: f32) -> [Vec3; 3] {
        [Vec3::new(x - 0.5, -0.5, 0.0), Vec3::new(x + 0.5, -0.5, 0.0), Vec3::new(x, 0.5, 0.0)]
    }

    #[test]
    fn a_sliding_triangle_is_hit_where_it_is_at_the_rays_time() {
        // One triangle sliding from x = 0 to x = 4 over the shutter, seen along -z at x = 2.
        let m = MotionBvh::build(&[tri_at(0.0), tri_at(4.0)], 2).unwrap();
        let ray = Ray::new(Vec3::new(2.0, 0.0, 5.0), -Vec3::Z);
        assert!(m.intersect_with(&ray, 0.0, |_| true).is_none());
        assert!(m.intersect_with(&ray, 1.0, |_| true).is_none());
        let h = m.intersect_with(&ray, 0.5, |_| true).unwrap();
        assert!((h.t - 5.0).abs() < 1e-5 && h.prim == 0);
        assert!(m.occluded_with(&ray, 0.45, |_| true) && !m.occluded_with(&ray, 0.1, |_| true));
        // The fraction of times at which it is hit is the fraction of the path it covers: the
        // triangle is half a unit wide at y = 0 and travels 4, so the ray sees it for 1/8 of it.
        let n = 4000;
        let hits = (0..n).filter(|i| m.occluded_with(&ray, (*i as f32 + 0.5) / n as f32, |_| true)).count();
        assert!((hits as f32 / n as f32 - 0.125).abs() < 0.01, "{hits}");
    }

    #[test]
    fn several_keys_follow_a_bent_path() {
        // Three keys: out to x = 4 and back to 0; at the middle of the shutter it is at x = 4.
        let m = MotionBvh::build(&[tri_at(0.0), tri_at(4.0), tri_at(0.0)], 3).unwrap();
        let at = |x: f32, t: f32| m.occluded_with(&Ray::new(Vec3::new(x, 0.0, 5.0), -Vec3::Z), t, |_| true);
        assert!(at(4.0, 0.5) && !at(0.0, 0.5) && at(0.0, 0.0) && at(0.0, 1.0) && at(2.0, 0.25) && at(2.0, 0.75));
        assert_eq!(key_at(0.75, 3), (1, 0.5));
        assert_eq!(key_at(1.0, 3), (1, 1.0));
        assert_eq!(key_at(f32::NAN, 2), (0, 0.5));
    }

    #[test]
    fn hostile_input_is_refused_or_left_out() {
        assert!(MotionBvh::build(&[tri_at(0.0)], 1).is_none());
        assert!(MotionBvh::build(&[tri_at(0.0), tri_at(1.0), tri_at(2.0)], 2).is_none());
        assert!(MotionBvh::build(&vec![tri_at(0.0); MAX_KEYS + 1], MAX_KEYS + 1).is_none());
        let bad = [[Vec3::splat(f32::NAN); 3], tri_at(1.0), tri_at(0.0), tri_at(0.0)];
        let m = MotionBvh::build(&bad, 2).unwrap();
        assert_eq!(m.triangle_count(), 1);
        let h = m.intersect_with(&Ray::new(Vec3::new(0.0, 0.0, 5.0), -Vec3::Z), 0.3, |_| true).unwrap();
        assert_eq!(h.prim, 1);
        assert!(m.intersect_with(&Ray::new(Vec3::ZERO, Vec3::splat(f32::NAN)), 0.5, |_| true).is_none());
        assert!(MotionBvh::default().intersect_with(&Ray::new(Vec3::ZERO, Vec3::X), 0.5, |_| true).is_none());
    }
}
