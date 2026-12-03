//! The smoothing tag's work: shading normals by a per-object angle.
//!
//! Every corner gets the average normal of the faces around its vertex that bend less than the
//! angle from its own face, the same rule the viewport's automatic smoothing uses with its fixed
//! angle. The result is written as the mesh's custom normals, so the viewport and the path tracer
//! both draw it without knowing about tags. Corners that already have a custom normal keep it,
//! and hard edges still split the shading.

use glam::Vec3;
use modelcraft_mesh::{MAX_POLYGON_CORNERS, NONE, PolyMesh};

/// Most corners a smoothing tag works out; past this the mesh keeps its automatic shading (it is
/// dense enough to look smooth whatever the angle).
pub const MAX_SMOOTHED_CORNERS: usize = 8_000_000;

/// The faces sharing the corner `h`'s vertex without crossing a hard edge, starting with its own.
fn fan(m: &PolyMesh, h: u32) -> Vec<u32> {
    let f0 = m.face_of(h);
    let mut out = vec![f0];
    // One way round: across the edge `h` itself, then on.
    let mut cur = h;
    for _ in 0..MAX_POLYGON_CORNERS {
        if m.edge_hard(m.edge_of(cur)) {
            break;
        }
        let t = m.twin(cur);
        let g = m.face_of(t);
        if g == NONE || g == f0 {
            break;
        }
        out.push(g);
        cur = m.next(t);
    }
    // The other way: across the edge that arrives at the corner.
    let mut cur = m.prev(h);
    for _ in 0..MAX_POLYGON_CORNERS {
        if m.edge_hard(m.edge_of(cur)) {
            break;
        }
        let t = m.twin(cur);
        let g = m.face_of(t);
        if g == NONE || out.contains(&g) {
            break;
        }
        out.push(g);
        cur = m.prev(t);
    }
    out
}

/// `m` with every automatic corner normal worked out for a smoothing angle of `angle_deg`
/// (clamped to 0..=180), or `None` when there is nothing to do (no faces, or too many corners).
pub fn smoothed(m: &PolyMesh, angle_deg: f32) -> Option<PolyMesh> {
    let corners = m.corner_count();
    if corners == 0 || corners > MAX_SMOOTHED_CORNERS {
        return None;
    }
    let angle = if angle_deg.is_finite() { angle_deg.clamp(0.0, 180.0) } else { 40.0 };
    // A hair under the angle, so faces at exactly the angle still blend.
    let cos = angle.to_radians().cos() - 1e-5;
    let fnorm: Vec<Vec3> = (0..m.face_count() as u32).map(|f| m.face_normal(f)).collect();
    let hard = m.has_edge_tags();
    let mut normals = vec![Vec3::ZERO; corners];
    for f in 0..m.face_count() as u32 {
        let nf = fnorm.get(f as usize).copied().unwrap_or(Vec3::Y);
        for h in m.face_half_edges(f) {
            let custom = m.custom_normal(h);
            let Some(slot) = normals.get_mut(h as usize) else { continue };
            if let Some(c) = custom {
                *slot = c;
                continue;
            }
            let mut sum = Vec3::ZERO;
            let mut add = |g: u32| {
                let ng = fnorm.get(g as usize).copied().unwrap_or(Vec3::ZERO);
                if ng.dot(nf) >= cos {
                    sum += ng;
                }
            };
            if hard {
                fan(m, h).into_iter().for_each(&mut add);
            } else {
                m.vertex_faces(m.origin(h)).for_each(&mut add);
            }
            *slot = sum.normalize_or(nf);
        }
    }
    let mut out = m.clone();
    out.set_custom_normals(&normals).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two quads meeting at `deg` degrees along x = 0.
    fn fold(deg: f32) -> PolyMesh {
        let a = deg.to_radians();
        let p = vec![
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
            Vec3::new(a.cos(), a.sin(), 0.0),
            Vec3::new(a.cos(), a.sin(), 1.0),
        ];
        PolyMesh::from_faces(p, &[vec![0, 3, 2, 1], vec![1, 2, 5, 4]]).unwrap()
    }

    /// The normal of the corner of face `f` at vertex `v`.
    fn corner(m: &PolyMesh, f: u32, v: u32) -> Vec3 {
        let h = m.face_half_edges(f).find(|h| m.origin(*h) == v).unwrap();
        m.custom_normal(h).unwrap()
    }

    #[test]
    fn faces_under_the_angle_share_a_normal_and_steeper_ones_keep_the_edge() {
        let m = fold(30.0);
        // 60 degrees: a 30 degree fold is smooth, the two sides of the seam match.
        let s = smoothed(&m, 60.0).unwrap();
        assert!((corner(&s, 0, 1) - corner(&s, 1, 1)).length() < 1e-5);
        // 20 degrees: the fold stays sharp, each side keeps its face's normal.
        let s = smoothed(&m, 20.0).unwrap();
        assert!((corner(&s, 0, 1) - m.face_normal(0)).length() < 1e-5);
        assert!((corner(&s, 1, 1) - m.face_normal(1)).length() < 1e-5);
        // 180 smooths everything, even a fold of 170 degrees.
        let s = smoothed(&fold(170.0), 180.0).unwrap();
        assert!((corner(&s, 0, 1) - corner(&s, 1, 1)).length() < 1e-5);
    }

    #[test]
    fn custom_normals_stay_and_hostile_angles_are_clamped() {
        let mut m = fold(30.0);
        let mut custom = vec![Vec3::ZERO; m.corner_count()];
        custom[0] = Vec3::X;
        m.set_custom_normals(&custom).unwrap();
        let s = smoothed(&m, 60.0).unwrap();
        assert_eq!(s.custom_normal(0), Some(Vec3::X), "a custom normal is kept");
        for a in [f32::NAN, f32::INFINITY, -5.0, 1e9] {
            let s = smoothed(&fold(30.0), a).unwrap();
            assert!(s.corner_normals().iter().all(|n| n.is_finite() && (n.length() - 1.0).abs() < 1e-4));
        }
        assert!(smoothed(&PolyMesh::default(), 40.0).is_none(), "nothing to do for an empty mesh");
    }
}
