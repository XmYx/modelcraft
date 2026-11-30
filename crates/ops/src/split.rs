//! Split by plane: cut a mesh with a plane and keep both sides, either joined along the cut with
//! the far side in patches of its own, or apart as two shells (each optionally capped).
//!
//! The joined form is [`crate::cut::slice`] followed by moving the patches of every face on the
//! normal's side past the mesh's highest patch; the apart form is [`crate::trim::trim_plane`] on
//! each side, put together into one mesh.

use glam::Vec3;

use crate::{OpError, OpResult, PolyMesh, Polygon, rebuild};

/// Signed distances closer to the plane than this share of the mesh size count as on it.
const ON_PLANE: f32 = 1e-6;

/// Cut `m` along the plane through `point` with `normal`, keeping both sides; see the module
/// documentation. `cap` only matters when `apart` is set. A plane that does not cross the mesh is
/// an error.
pub fn split_plane(m: &PolyMesh, point: Vec3, normal: Vec3, apart: bool, cap: bool) -> OpResult {
    let n = normal.normalize_or_zero();
    if !point.is_finite() || !normal.is_finite() || n == Vec3::ZERO {
        return Err(OpError::Invalid("the plane needs a finite point and a normal with a length".into()));
    }
    let (lo, hi) = m.bounds();
    let eps = (hi - lo).length().max(1e-12) * ON_PLANE;
    let (mut above, mut below) = (false, false);
    for p in m.positions() {
        let d = (*p - point).dot(n);
        above |= d > eps;
        below |= d < -eps;
    }
    if !(above && below) {
        return Err(OpError::Invalid("the plane does not cross the mesh".into()));
    }
    let shift = (0..m.face_count() as u32).map(|f| m.patch(f)).max().unwrap_or(0).saturating_add(1);
    if apart {
        let near = crate::trim::trim_plane(m, point, n, cap)?;
        let far = crate::trim::trim_plane(m, point, -n, cap)?;
        let faces = near.face_count().saturating_add(far.face_count());
        if near.vertex_count().saturating_add(far.vertex_count()) > modelcraft_mesh::MAX_ELEMENTS || faces > crate::MAX_RESULT_FACES {
            return Err(OpError::TooLarge(faces));
        }
        let uv_mode = near.has_uvs() || far.has_uvs();
        let mut pos = near.positions().to_vec();
        let mut polys = Vec::with_capacity(faces);
        let mut take = |part: &PolyMesh, base: u32, patch_shift: u32| {
            for f in 0..part.face_count() as u32 {
                let hs: Vec<u32> = part.face_half_edges(f).collect();
                let mut p = Polygon::new(hs.iter().map(|h| part.origin(*h).saturating_add(base)).collect());
                p.uvs = uv_mode.then(|| hs.iter().map(|h| part.uv(*h)).collect());
                p.patch = part.patch(f).saturating_add(patch_shift);
                polys.push(p);
            }
        };
        take(&near, 0, 0);
        let base = pos.len() as u32;
        pos.extend_from_slice(far.positions());
        // Each side's cap is numbered one past the mesh's patches; moving the whole far side by
        // one more than that keeps the two caps apart from each other and from the near side.
        take(&far, base, shift.saturating_add(1));
        return rebuild(pos, polys);
    }
    let cut = crate::cut::slice(m, &crate::cut::Slice::plane(point, n))?;
    let (pos, mut polys) = crate::edit::polys_of(&cut);
    for p in &mut polys {
        let k = p.verts.len().max(1) as f32;
        let centre = p.verts.iter().map(|v| pos.get(*v as usize).copied().unwrap_or_default()).sum::<Vec3>() / k;
        if (centre - point).dot(n) > 0.0 {
            p.patch = p.patch.saturating_add(shift);
        }
    }
    rebuild(pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};

    fn ball() -> PolyMesh {
        Primitive::default_of("round_cube").unwrap().build().unwrap()
    }

    fn volume(m: &PolyMesh) -> f32 {
        let (tris, _) = m.triangulate();
        tris.iter().map(|t| m.position(t[0]).dot(m.position(t[1]).cross(m.position(t[2]))) / 6.0).sum()
    }

    fn centre(m: &PolyMesh, f: u32) -> Vec3 {
        let k = m.face_half_edges(f).count() as f32;
        m.face_half_edges(f).map(|h| m.position(m.origin(h))).sum::<Vec3>() / k
    }

    #[test]
    fn a_joined_split_keeps_the_surface_and_gives_the_far_side_its_own_patches() {
        let m = ball();
        let (point, normal) = (Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.2, 1.0, 0.1));
        let out = split_plane(&m, point, normal, false, true).unwrap();
        out.validate().unwrap();
        assert!(closed(&out), "a joined split leaves no hole");
        assert_eq!(euler(&out), 2);
        assert!((volume(&out) - volume(&m)).abs() < 1e-3 * volume(&m).abs(), "the shape does not move");
        assert!(out.face_count() > m.face_count(), "faces on the cut were split");
        let most = (0..m.face_count() as u32).map(|f| m.patch(f)).max().unwrap();
        let n = normal.normalize();
        for f in 0..out.face_count() as u32 {
            let far = (centre(&out, f) - point).dot(n) > 0.0;
            assert_eq!(out.patch(f) > most, far, "face {f}");
        }
    }

    #[test]
    fn an_apart_split_makes_two_closed_shells_with_their_own_caps() {
        let m = ball();
        let out = split_plane(&m, Vec3::ZERO, Vec3::X, true, true).unwrap();
        out.validate().unwrap();
        assert!(closed(&out));
        assert_eq!(euler(&out), 4, "two spheres");
        assert!((volume(&out) - volume(&m)).abs() < 1e-3 * volume(&m).abs());
        assert_eq!(out.has_uvs(), m.has_uvs());
        let caps: std::collections::BTreeSet<u32> = (0..out.face_count() as u32).filter(|f| centre(&out, *f).x.abs() < 1e-4).map(|f| out.patch(f)).collect();
        assert_eq!(caps.len(), 2, "{caps:?}");
        let open = split_plane(&m, Vec3::ZERO, Vec3::X, true, false).unwrap();
        open.validate().unwrap();
        assert!(!closed(&open));
        assert_eq!(euler(&open), 2, "two discs");
    }

    #[test]
    fn planes_that_miss_or_are_bad() {
        let m = ball();
        assert!(split_plane(&m, Vec3::new(0.0, 50.0, 0.0), Vec3::Y, false, true).is_err());
        assert!(split_plane(&m, Vec3::new(0.0, -50.0, 0.0), Vec3::Y, true, true).is_err());
        assert!(split_plane(&m, Vec3::ZERO, Vec3::ZERO, false, true).is_err());
        assert!(split_plane(&m, Vec3::splat(f32::INFINITY), Vec3::Y, true, true).is_err());
        assert!(split_plane(&m, Vec3::ZERO, Vec3::new(f32::NAN, 1.0, 0.0), true, true).is_err());
    }
}
