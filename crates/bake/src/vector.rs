//! Vector displacement from detail levels: how far each point of a sculpted surface lies from the
//! smooth surface it was sculpted on, as a full 3D offset (not only along the normal), so
//! overhangs and undercuts survive. The two shapes share one mesh: `smooth` is the mesh before
//! sculpting (the base subdivided to the detail level) and `detailed` the sculpted positions of
//! its vertices. The offsets are laid out on `smooth`'s UVs, in its tangent frame (x along the
//! tangent, y along the bitangent, z along the normal, as the normal maps use) or in object space,
//! as signed values for a float picture.

use glam::{Vec2, Vec3};
use modelcraft_mesh::PolyMesh;

use crate::{BakeError, Baked, MAX_BYTES, MAX_SIDE, MAX_TEXELS, MapKind, frame, pad, rasterize};

/// The frame the offsets are written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VectorSpace {
    /// Along the smooth surface's tangent, bitangent and normal: follows the surface when it
    /// bends or is posed.
    #[default]
    Tangent,
    /// The object's own X, Y and Z.
    Object,
}

/// Bake the offsets from `smooth` to `detailed` (one position per vertex of `smooth`) into a
/// `width` × `height` picture through `smooth`'s UVs, spread `padding` texels past the islands.
pub fn vector_displacement_map(smooth: &PolyMesh, detailed: &[Vec3], width: u32, height: u32, padding: u32, space: VectorSpace) -> Result<Baked, BakeError> {
    if !smooth.has_uvs() {
        return Err(BakeError::NoUvs);
    }
    if detailed.len() != smooth.vertex_count() {
        return Err(BakeError::Mismatch(detailed.len(), smooth.vertex_count()));
    }
    let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
    let texels = u64::from(width) * u64::from(height);
    if texels > MAX_TEXELS {
        return Err(BakeError::TooManyTexels(texels));
    }
    // Texel values plus the cover list.
    if texels * 32 > MAX_BYTES {
        return Err(BakeError::TooLarge((texels * 32) >> 20));
    }
    let normals = smooth.vertex_normals();
    let mut uvs: Vec<[Vec2; 3]> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for f in 0..smooth.face_count() as u32 {
        let hs: Vec<u32> = smooth.face_half_edges(f).collect();
        let Some(&h0) = hs.first() else { continue };
        for w in hs.windows(2).skip(1) {
            let corners = [h0, w[0], w[1]];
            uvs.push(corners.map(|h| {
                let uv = smooth.uv(h);
                Vec2::new(uv.x, 1.0 - uv.y)
            }));
            tris.push(corners.map(|h| smooth.origin(h)));
        }
    }
    let offset = |v: u32| -> Vec3 {
        let Some(d) = detailed.get(v as usize) else { return Vec3::ZERO };
        let o = *d - smooth.position(v);
        if o.is_finite() { o } else { Vec3::ZERO }
    };
    let cover = rasterize(&uvs, width, height);
    let mut rgba = vec![[0.0f32; 4]; cover.len()];
    let mut mask = vec![false; cover.len()];
    for (i, c) in cover.iter().enumerate() {
        let (Some(t), Some(uv)) = (tris.get(c.tri as usize), uvs.get(c.tri as usize)) else { continue };
        let w = [1.0 - c.u - c.v, c.u, c.v];
        let off = offset(t[0]) * w[0] + offset(t[1]) * w[1] + offset(t[2]) * w[2];
        let value = match space {
            VectorSpace::Object => off,
            VectorSpace::Tangent => {
                let pos = t.map(|v| smooth.position(v));
                let geo = (pos[1] - pos[0]).cross(pos[2] - pos[0]).try_normalize().unwrap_or(Vec3::Y);
                let nv = |v: u32| normals.get(v as usize).copied().unwrap_or(geo);
                let n = (nv(t[0]) * w[0] + nv(t[1]) * w[1] + nv(t[2]) * w[2]).try_normalize().unwrap_or(geo);
                let (tan, bit) = frame(&pos, uv, n);
                Vec3::new(off.dot(tan), off.dot(bit), off.dot(n))
            }
        };
        if let (Some(px), Some(m)) = (rgba.get_mut(i), mask.get_mut(i)) {
            *px = [value.x, value.y, value.z, 1.0];
            *m = true;
        }
    }
    pad(&mut rgba, &mask, width as usize, height as usize, padding);
    Ok(Baked { kind: MapKind::Displacement, width, height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_mesh::Polygon;

    /// A unit square in XZ facing +Y, its UVs filling the picture (U along X), in `n` × `n` quads.
    fn sheet(n: usize) -> PolyMesh {
        let (mut pos, mut polys) = (Vec::new(), Vec::new());
        for j in 0..=n {
            for i in 0..=n {
                pos.push(Vec3::new(i as f32 / n as f32, 0.0, j as f32 / n as f32));
            }
        }
        let uv = |i: usize, j: usize| Vec2::new(i as f32 / n as f32, 1.0 - j as f32 / n as f32);
        for j in 0..n {
            for i in 0..n {
                let a = (j * (n + 1) + i) as u32;
                let (b, c, d) = (a + 1, a + 1 + (n as u32 + 1), a + (n as u32 + 1));
                polys.push(Polygon::with_uvs(vec![a, d, c, b], vec![uv(i, j), uv(i, j + 1), uv(i + 1, j + 1), uv(i + 1, j)]));
            }
        }
        PolyMesh::build(pos, polys).unwrap().0
    }

    #[test]
    fn a_sideways_and_upward_offset_comes_out_in_the_tangent_frame_and_in_object_space() {
        let m = sheet(4);
        // Every point moves up 0.2 and along X by 0.1: an overhang no height map can hold.
        let detailed: Vec<Vec3> = m.positions().iter().map(|p| *p + Vec3::new(0.1, 0.2, 0.0)).collect();
        let obj = vector_displacement_map(&m, &detailed, 16, 16, 0, VectorSpace::Object).unwrap();
        let px = obj.at(8, 8);
        assert!((px[0] - 0.1).abs() < 1e-5 && (px[1] - 0.2).abs() < 1e-5 && px[2].abs() < 1e-5, "{px:?}");
        let tan = vector_displacement_map(&m, &detailed, 16, 16, 0, VectorSpace::Tangent).unwrap();
        let px = tan.at(8, 8);
        // The normal is +Y, so the upward part is z; the tangent runs along +U, which is +X.
        assert!((px[2] - 0.2).abs() < 1e-5, "{px:?}");
        assert!((px[0] - 0.1).abs() < 1e-5 && px[1].abs() < 1e-5, "{px:?}");
    }

    #[test]
    fn no_offset_is_zero_and_bad_input_is_refused() {
        let m = sheet(3);
        let same: Vec<Vec3> = m.positions().to_vec();
        let map = vector_displacement_map(&m, &same, 8, 8, 2, VectorSpace::Tangent).unwrap();
        assert!(map.rgba.iter().all(|p| p[0].abs() < 1e-6 && p[1].abs() < 1e-6 && p[2].abs() < 1e-6));
        assert_eq!(vector_displacement_map(&m, &same[1..], 8, 8, 0, VectorSpace::Tangent), Err(BakeError::Mismatch(same.len() - 1, same.len())));
        let mut wild = same.clone();
        wild[0] = Vec3::splat(f32::NAN);
        let map = vector_displacement_map(&m, &wild, 8, 8, 0, VectorSpace::Object).unwrap();
        assert!(map.rgba.iter().all(|p| p.iter().all(|v| v.is_finite())));
        let bare = PolyMesh::build(vec![Vec3::ZERO, Vec3::X, Vec3::Z], vec![Polygon::new(vec![0, 2, 1])]).unwrap().0;
        assert_eq!(vector_displacement_map(&bare, &[Vec3::ZERO; 3], 8, 8, 0, VectorSpace::Tangent), Err(BakeError::NoUvs));
    }
}
