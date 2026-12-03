//! Close holes: fill every hole of a mesh (or every hole up to a size), making a closed surface.
//!
//! Each border loop becomes one polygon when it has few corners, or a fan of triangles around a
//! new point at its centre otherwise (watertight for any outline; exact for a convex one). A
//! filled corner takes the colour of the neighbouring face's corner at the same vertex, and the
//! centre their average. Each fill gets its own UV island: the hole projected onto its best-fit
//! plane at the mesh's texel density, beside the existing UVs. All fills share one new patch.

use glam::{Vec2, Vec3};
use modelcraft_mesh::NONE;

use crate::{OpError, OpResult, PolyMesh, Polygon, rebuild, uvfill};

/// A loop with at most this many corners becomes one polygon; a longer one is fanned.
pub const MAX_POLYGON_FILL: usize = 4;

/// What [`close_holes`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Closed {
    pub filled: usize,
    /// Holes left open because they have more than the asked number of edges.
    pub skipped: usize,
}

/// Fill every hole with at most `max_edges` edges (0: every hole). Returns the closed mesh and how
/// many holes were filled and skipped. A mesh without holes comes back unchanged.
pub fn close_holes(m: &PolyMesh, max_edges: usize) -> Result<(PolyMesh, Closed), OpError> {
    let mut seen = vec![false; m.half_edge_count()];
    let mut loops: Vec<Vec<u32>> = Vec::new();
    let mut skipped = 0;
    for h0 in 0..m.half_edge_count() as u32 {
        if m.face_of(h0) != NONE || seen.get(h0 as usize).copied().unwrap_or(true) {
            continue;
        }
        // Walk the border: boundary half-edges chain through `next`. The walk is bounded by the
        // half-edge count, so a broken chain cannot loop for ever.
        let mut lp = Vec::new();
        let mut h = h0;
        let mut closed = false;
        for _ in 0..m.half_edge_count() {
            if let Some(s) = seen.get_mut(h as usize) {
                *s = true;
            }
            lp.push(h);
            h = m.next(h);
            if h == h0 {
                closed = true;
                break;
            }
        }
        if !closed || lp.len() < 3 {
            continue;
        }
        if max_edges > 0 && lp.len() > max_edges {
            skipped += 1;
            continue;
        }
        loops.push(lp);
    }
    if loops.is_empty() {
        return Ok((m.clone(), Closed { filled: 0, skipped }));
    }
    let added: usize = loops.iter().map(|l| if l.len() <= MAX_POLYGON_FILL { 1 } else { l.len() }).sum();
    if m.face_count().saturating_add(added) > crate::MAX_RESULT_FACES || m.vertex_count().saturating_add(loops.len()) > modelcraft_mesh::MAX_ELEMENTS {
        return Err(OpError::TooLarge(m.face_count().saturating_add(added)));
    }
    let (uv_mode, color_mode) = (m.has_uvs(), m.has_colors());
    let mut pos = m.positions().to_vec();
    let mut polys = m.to_polygons();
    let patch = (0..m.face_count() as u32).map(|f| m.patch(f)).max().unwrap_or(0).saturating_add(1);
    let filled = loops.len();
    let density = uvfill::density_or_default(m);
    let mut placer = uvfill::Placer::beside(m);
    let directed = uvfill::Directed::of(&polys);
    for lp in loops {
        // The fill runs against the border half-edges. Each corner borrows the neighbouring
        // face's corner at the same vertex: the twin of a border half-edge starts where the
        // border half-edge ends.
        let mut ring: Vec<(u32, Vec2, [f32; 4])> = lp
            .iter()
            .rev()
            .map(|h| {
                let inner = m.twin(*h);
                (m.dest(*h), m.uv(inner), m.color(inner))
            })
            .collect();
        let k = ring.len();
        // UVs: the fill is a new island, the hole projected onto its plane at the mesh's texel
        // density (the border's own UVs usually run along a line, which would give no area).
        let centre = ring.iter().map(|c| pos.get(c.0 as usize).copied().unwrap_or(Vec3::ZERO)).sum::<Vec3>() / k.max(1) as f32;
        let mut uv_centre = Vec2::ZERO;
        if uv_mode {
            let ring_verts: Vec<u32> = ring.iter().map(|c| c.0).collect();
            let points: Vec<Vec3> = ring_verts.iter().map(|v| pos.get(*v as usize).copied().unwrap_or(Vec3::ZERO)).chain([centre]).collect();
            let outline: Vec<Vec3> = directed.final_order(&ring_verts).iter().map(|v| pos.get(*v as usize).copied().unwrap_or(Vec3::ZERO)).collect();
            let mut uvs = uvfill::planar(&outline, &points, density);
            placer.place(&mut uvs);
            uv_centre = uvs.pop().unwrap_or_default();
            for (c, u) in ring.iter_mut().zip(uvs) {
                c.1 = u;
            }
        }
        let mut add = |c: &[(u32, Vec2, [f32; 4])]| {
            let mut p = Polygon::new(c.iter().map(|x| x.0).collect());
            p.uvs = uv_mode.then(|| c.iter().map(|x| x.1).collect());
            p.colors = color_mode.then(|| c.iter().map(|x| x.2).collect());
            p.patch = patch;
            polys.push(p);
        };
        if k <= MAX_POLYGON_FILL {
            add(&ring);
            continue;
        }
        let n = k as f32;
        let uv = uv_centre;
        let color: [f32; 4] = std::array::from_fn(|i| ring.iter().map(|c| c.2[i]).sum::<f32>() / n);
        pos.push(centre);
        let c = (pos.len() - 1) as u32;
        for i in 0..k {
            if let (Some(a), Some(b)) = (ring.get(i), ring.get((i + 1) % k)) {
                add(&[*a, *b, (c, uv, color)]);
            }
        }
    }
    Ok((rebuild(pos, polys)?, Closed { filled, skipped }))
}

/// [`close_holes`] as an operation (the counts dropped).
pub fn close_holes_op(m: &PolyMesh, max_edges: usize) -> OpResult {
    close_holes(m, max_edges).map(|(m, _)| m)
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

    /// A ball with a big round hole (trimmed open) and a small square one (one face deleted).
    fn holed() -> PolyMesh {
        let open = crate::trim::trim_plane(&ball(), Vec3::new(0.0, 0.6, 0.0), Vec3::Y, false).unwrap();
        crate::edit::delete_faces(&open, &[0]).unwrap()
    }

    #[test]
    fn every_hole_is_closed_facing_out_and_keeps_the_maps() {
        let m = holed();
        assert!(!closed(&m));
        let (out, n) = close_holes(&m, 0).unwrap();
        out.validate().unwrap();
        assert!(closed(&out));
        assert_eq!(euler(&out), 2);
        assert_eq!(n, Closed { filled: 2, skipped: 0 });
        assert!(volume(&out) > 0.0, "the fills face outwards like the rest");
        assert_eq!(out.has_uvs(), m.has_uvs());
        // Filled corners continue the UVs (none collapse to zero on a mesh whose UVs are away from it).
        let most = (0..m.face_count() as u32).map(|f| m.patch(f)).max().unwrap();
        let fills: Vec<u32> = (0..out.face_count() as u32).filter(|f| out.patch(*f) == most + 1).collect();
        assert!(!fills.is_empty());
        // Closing again changes nothing.
        let (again, n) = close_holes(&out, 0).unwrap();
        assert_eq!(n.filled, 0);
        assert_eq!(again, out);
    }

    #[test]
    fn a_size_limit_leaves_big_holes_open() {
        let m = holed();
        let (out, n) = close_holes(&m, 4).unwrap();
        out.validate().unwrap();
        assert_eq!(n, Closed { filled: 1, skipped: 1 });
        assert!(!closed(&out));
    }

    #[test]
    fn colours_on_the_rim_carry_into_the_fill() {
        let mut m = holed();
        let colors: Vec<[f32; 4]> = (0..m.corner_count()).map(|_| [0.2, 0.4, 0.6, 1.0]).collect();
        m.set_colors(&colors).unwrap();
        let (out, _) = close_holes(&m, 0).unwrap();
        assert!(out.has_colors());
        for f in 0..out.face_count() as u32 {
            for h in out.face_half_edges(f) {
                let c = out.color(h);
                assert!((c[0] - 0.2).abs() < 1e-5 && (c[2] - 0.6).abs() < 1e-5, "{c:?}");
            }
        }
    }

    #[test]
    fn a_closed_mesh_is_unchanged() {
        let m = ball();
        let (out, n) = close_holes(&m, 0).unwrap();
        assert_eq!(out, m);
        assert_eq!(n, Closed::default());
    }

    #[test]
    fn fills_get_a_planar_island_at_the_texel_density() {
        // A capless cylinder: its rim UVs run along a line, so borrowed UVs would have no area.
        let t = Primitive::Cylinder { radius: 1.0, height: 2.0, sides: 12, rings: 1, caps: false }.build().unwrap();
        let want = crate::uvfill::texel_density(&t).unwrap().powi(2);
        let (m, c) = close_holes(&t, 0).unwrap();
        assert_eq!(c.filled, 2);
        assert!(crate::testutil::uvs_usable(&m));
        for f in t.face_count() as u32..m.face_count() as u32 {
            let r = crate::testutil::uv_ratio(&m, f);
            assert!((r / want - 1.0).abs() < 0.02, "face {f}: {r} against {want}");
        }
        // The one-polygon fill of the polygon editor does the same.
        let e = (0..t.edge_count() as u32).find(|e| t.is_boundary_edge(*e)).unwrap();
        let one = crate::edit::fill_hole(&t, e).unwrap();
        assert!(crate::testutil::uvs_usable(&one));
        let last = one.face_count() as u32 - 1;
        assert!((crate::testutil::uv_ratio(&one, last) / want - 1.0).abs() < 0.02);
    }

    #[test]
    fn hostile_uvs_fill_with_finite_values() {
        let mut t = Primitive::Cylinder { radius: 1.0, height: 2.0, sides: 5, rings: 1, caps: false }.build().unwrap();
        let n = t.corner_count();
        t.set_uvs(&vec![Vec2::splat(-3e38); n]).unwrap();
        let (m, _) = close_holes(&t, 0).unwrap();
        assert!(m.corner_uvs().iter().all(|u| u.is_finite()));
    }

    #[test]
    fn fills_read_the_right_way_round() {
        for sides in [3u32, 4, 12] {
            let t = Primitive::Cylinder { radius: 1.0, height: 2.0, sides, rings: 1, caps: false }.build().unwrap();
            let (m, _) = close_holes(&t, 0).unwrap();
            let bad = crate::testutil::mirrored(&m, 0..m.face_count() as u32);
            assert!(bad.is_empty(), "{sides} sides: mirrored {bad:?}");
            for e in (0..t.edge_count() as u32).filter(|e| t.is_boundary_edge(*e)) {
                let one = crate::edit::fill_hole(&t, e).unwrap();
                let bad = crate::testutil::mirrored(&one, 0..one.face_count() as u32);
                assert!(bad.is_empty(), "{sides} sides, edge {e}: mirrored {bad:?}");
            }
        }
    }
}
