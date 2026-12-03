//! Transfer attributes from one mesh to another: point positions and shading normals, either by
//! the closest point of the source's surface (the meshes may differ in topology) or by point and
//! corner order (meshes of the same topology, such as two versions of one model). UVs have their
//! own transfer (`modelcraft_uv::transfer_uvs`), which keeps faces inside one UV island.

use glam::Vec3;

use crate::bvh::TriBvh;
use crate::{OpError, PolyMesh};

/// How a target point finds its value on the source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sample {
    /// The closest point of the source's surface.
    #[default]
    Closest,
    /// The point or corner with the same number (the meshes must have as many).
    Order,
}

/// What to transfer and how; see [`transfer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransferOptions {
    pub positions: bool,
    pub normals: bool,
    pub sample: Sample,
    /// With [`Sample::Closest`], points further than this from the source keep their values.
    pub max_distance: Option<f32>,
}

/// The transferred values, in the target's point and corner order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transferred {
    /// New point positions (when positions were asked for).
    pub positions: Option<Vec<Vec3>>,
    /// New custom normals, one per corner, zero where the corner keeps automatic shading.
    pub normals: Option<Vec<Vec3>>,
    /// Points further than the distance limit, which kept their values.
    pub too_far: usize,
}

/// The shading normal of every source corner: its custom normal, or the smooth (area-weighted)
/// normal of its point.
fn corner_normals(m: &PolyMesh) -> Vec<Vec3> {
    let smooth = m.vertex_normals();
    (0..m.corner_count() as u32).map(|h| m.custom_normal(h).unwrap_or_else(|| smooth.get(m.origin(h) as usize).copied().unwrap_or(Vec3::Y))).collect()
}

/// Barycentric weights of `p` (on or near the triangle) for `a`, `b`, `c`, clamped to the
/// triangle; equal thirds for a flat triangle.
fn barycentric(p: Vec3, [a, b, c]: [Vec3; 3]) -> [f32; 3] {
    let (v0, v1, v2) = (b - a, c - a, p - a);
    let (d00, d01, d11, d20, d21) = (v0.dot(v0), v0.dot(v1), v1.dot(v1), v2.dot(v0), v2.dot(v1));
    let den = d00 * d11 - d01 * d01;
    // A flat triangle (or a not-a-number determinant) has no weights of its own.
    if den.is_nan() || den.abs() <= f32::EPSILON {
        return [1.0 / 3.0; 3];
    }
    let v = ((d11 * d20 - d01 * d21) / den).clamp(0.0, 1.0);
    let w = ((d00 * d21 - d01 * d20) / den).clamp(0.0, 1.0 - v);
    [1.0 - v - w, v, w]
}

/// Transfer from `source` (already in the target's space) onto `target`. With
/// [`Sample::Order`] the point counts (positions) or corner counts (normals) must match. Work is
/// one closest-point query per target point, on a hierarchy of at most
/// [`crate::bvh::MAX_TRIANGLES`] source triangles.
pub fn transfer(source: &PolyMesh, target: &PolyMesh, opts: &TransferOptions) -> Result<Transferred, OpError> {
    if !opts.positions && !opts.normals {
        return Err(OpError::Invalid("choose positions, normals or both to transfer".into()));
    }
    if source.face_count() == 0 {
        return Err(OpError::Invalid("the source has no faces".into()));
    }
    if let Some(d) = opts.max_distance
        && !(d.is_finite() && d >= 0.0)
    {
        return Err(OpError::Invalid("the distance limit must be a number, zero or more".into()));
    }
    let mut out = Transferred::default();
    match opts.sample {
        Sample::Order => {
            if opts.positions {
                if source.vertex_count() != target.vertex_count() {
                    return Err(OpError::Invalid(format!(
                        "the source has {} points and the target {}: copying by order needs the same number",
                        source.vertex_count(),
                        target.vertex_count()
                    )));
                }
                out.positions = Some(source.positions().to_vec());
            }
            if opts.normals {
                if source.corner_count() != target.corner_count() {
                    return Err(OpError::Invalid(format!(
                        "the source has {} face corners and the target {}: copying by order needs the same number",
                        source.corner_count(),
                        target.corner_count()
                    )));
                }
                out.normals = Some(corner_normals(source));
            }
        }
        Sample::Closest => {
            // Fan triangles with the corners they came from, so values interpolate per corner.
            let mut tris = Vec::with_capacity(source.corner_count());
            let mut corners: Vec<[u32; 3]> = Vec::with_capacity(source.corner_count());
            for f in 0..source.face_count() as u32 {
                let hs: Vec<u32> = source.face_half_edges(f).collect();
                let Some(&h0) = hs.first() else { continue };
                for w in hs.get(1..).unwrap_or_default().windows(2) {
                    if let [h1, h2] = *w {
                        corners.push([h0, h1, h2]);
                        tris.push([h0, h1, h2].map(|h| source.position(source.origin(h))));
                    }
                }
            }
            let bvh = TriBvh::build(tris);
            let limit = opts.max_distance.unwrap_or(f32::INFINITY);
            let src_normals = if opts.normals { corner_normals(source) } else { Vec::new() };
            let mut positions = target.positions().to_vec();
            let mut point_normal = vec![Vec3::ZERO; target.vertex_count()];
            for (v, p) in positions.iter_mut().enumerate() {
                let Some(hit) = bvh.closest(*p) else { continue };
                if hit.distance > limit {
                    out.too_far += 1;
                    continue;
                }
                if opts.positions {
                    *p = hit.point;
                }
                if opts.normals
                    && let (Some(tri), Some(cs)) = (bvh.triangle(hit.tri), corners.get(hit.tri as usize))
                {
                    let w = barycentric(hit.point, tri);
                    let n: Vec3 = (0..3).map(|i| src_normals.get(cs[i] as usize).copied().unwrap_or(Vec3::ZERO) * w[i]).sum();
                    if let Some(slot) = point_normal.get_mut(v) {
                        *slot = n.normalize_or_zero();
                    }
                }
            }
            if opts.positions {
                out.positions = Some(positions);
            }
            if opts.normals {
                // Every corner at a point takes that point's normal; points too far keep theirs.
                let own = target.corner_normals();
                out.normals = Some(
                    (0..target.corner_count() as u32)
                        .map(|h| {
                            let n = point_normal.get(target.origin(h) as usize).copied().unwrap_or(Vec3::ZERO);
                            if n == Vec3::ZERO { own.get(h as usize).copied().unwrap_or(Vec3::ZERO) } else { n }
                        })
                        .collect(),
                );
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn sphere(radius: f32, segments: u32) -> PolyMesh {
        Primitive::Sphere { radius, segments, rings: segments / 2 }.build().unwrap()
    }

    fn opts(positions: bool, normals: bool, sample: Sample) -> TransferOptions {
        TransferOptions { positions, normals, sample, max_distance: None }
    }

    #[test]
    fn closest_positions_put_the_points_on_the_source_surface() {
        // A coarse cube shrink-wrapped onto a fine sphere: every point lands on the sphere.
        let cube = Primitive::Cube { size: Vec3::splat(3.0), segments: 4 }.build().unwrap();
        let s = sphere(1.0, 48);
        let t = transfer(&s, &cube, &opts(true, false, Sample::Closest)).unwrap();
        let ps = t.positions.unwrap();
        assert_eq!(ps.len(), cube.vertex_count());
        assert!(ps.iter().all(|p| (p.length() - 1.0).abs() < 0.01), "on the sphere");
        assert!(t.normals.is_none());
        // A distance limit keeps the far points where they were.
        let near = TransferOptions { max_distance: Some(0.1), ..opts(true, false, Sample::Closest) };
        let kept = transfer(&s, &cube, &near).unwrap();
        assert_eq!(kept.too_far, cube.vertex_count());
        assert_eq!(kept.positions.unwrap(), cube.positions());
    }

    #[test]
    fn closest_normals_point_away_from_the_centre_of_a_sphere() {
        let target = sphere(1.0, 12);
        let source = sphere(1.0, 64);
        let t = transfer(&source, &target, &opts(false, true, Sample::Closest)).unwrap();
        let ns = t.normals.unwrap();
        assert_eq!(ns.len(), target.corner_count());
        for (h, n) in ns.iter().enumerate() {
            let p = target.position(target.origin(h as u32)).normalize();
            assert!(n.dot(p) > 0.999, "corner {h}: {n} vs {p}");
        }
    }

    #[test]
    fn order_copies_by_number_and_refuses_other_counts() {
        let a = sphere(1.0, 16);
        let b = sphere(2.0, 16);
        let t = transfer(&b, &a, &opts(true, true, Sample::Order)).unwrap();
        assert_eq!(t.positions.unwrap(), b.positions());
        assert_eq!(t.normals.unwrap().len(), a.corner_count());
        let other = sphere(1.0, 20);
        assert!(transfer(&other, &a, &opts(true, false, Sample::Order)).is_err());
        assert!(transfer(&other, &a, &opts(false, true, Sample::Order)).is_err());
    }

    #[test]
    fn nothing_asked_an_empty_source_and_bad_limits_are_errors() {
        let a = sphere(1.0, 8);
        assert!(transfer(&a, &a, &opts(false, false, Sample::Closest)).is_err());
        assert!(transfer(&PolyMesh::default(), &a, &opts(true, false, Sample::Closest)).is_err());
        for d in [f32::NAN, -1.0, f32::INFINITY] {
            let o = TransferOptions { max_distance: Some(d), ..opts(true, false, Sample::Closest) };
            assert!(transfer(&a, &a, &o).is_err(), "{d}");
        }
    }
}
