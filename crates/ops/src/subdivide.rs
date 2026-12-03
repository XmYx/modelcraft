//! Smooth-cage subdivision: each level splits every n-gon into n quads and moves the points
//! towards a smooth limit surface (the Catmull–Clark rules, with boundary edges kept as curves).
//! UVs are split linearly; patches and surface-material slots are kept. Creased edges (an [`modelcraft_mesh::EdgeTag`] crease)
//! stay sharp for as many levels as their sharpness, a fraction blending the smooth and sharp
//! rules (the semi-sharp creases of DeRose, Kass and Truong, 1998); hard flags carry to the halves.

use glam::{Vec2, Vec3};
use modelcraft_mesh::NONE;

use crate::{MAX_RESULT_FACES, OpError, OpResult, PolyMesh, Polygon, rebuild};

/// Highest level accepted (each level multiplies the faces by about four).
pub const MAX_LEVELS: u32 = 8;

/// Faces after `levels` subdivisions of `m` (exact for level 1, then ×4 per level).
pub fn face_count_after(m: &PolyMesh, levels: u32) -> usize {
    if levels == 0 {
        return m.face_count();
    }
    let first: usize = (0..m.face_count() as u32).map(|f| m.face_len(f)).sum();
    (1..levels).fold(first, |n, _| n.saturating_mul(4))
}

pub fn catmull_clark(m: &PolyMesh, levels: u32) -> OpResult {
    let levels = levels.min(MAX_LEVELS);
    let n = face_count_after(m, levels);
    if n > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(n));
    }
    let mut out = m.clone();
    for _ in 0..levels {
        out = once(&out)?;
    }
    Ok(out)
}

fn once(m: &PolyMesh) -> OpResult {
    let (nv, ne, nf) = (m.vertex_count(), m.edge_count(), m.face_count());
    let tagged = m.has_edge_tags();
    // Sharpness of each edge: creases from the tags, borders sharp at every level.
    let sharp: Vec<f32> = (0..ne as u32)
        .map(|e| {
            let h = m.edge_half_edge(e);
            if m.face_of(h) == NONE || m.face_of(m.twin(h)) == NONE {
                f32::INFINITY
            } else if tagged {
                m.edge_crease(e)
            } else {
                0.0
            }
        })
        .collect();
    let sharpness = |e: u32| sharp.get(e as usize).copied().unwrap_or(0.0);
    let face_pts: Vec<Vec3> = (0..nf as u32).map(|f| m.face_center(f)).collect();
    let fp = |f: u32| face_pts.get(f as usize).copied().unwrap_or_default();
    let edge_pts: Vec<Vec3> = (0..ne as u32)
        .map(|e| {
            let h = m.edge_half_edge(e);
            let (a, b) = (m.position(m.origin(h)), m.position(m.dest(h)));
            let (f1, f2) = (m.face_of(h), m.face_of(m.twin(h)));
            let mid = (a + b) * 0.5;
            let s = sharpness(e);
            if f1 == NONE || f2 == NONE || s >= 1.0 {
                mid
            } else {
                let smooth = (a + b + fp(f1) + fp(f2)) * 0.25;
                // A semi-sharp edge (sharpness between 0 and 1) blends the two rules.
                smooth.lerp(mid, s.max(0.0))
            }
        })
        .collect();
    let mut pos = Vec::with_capacity(nv + ne + nf);
    for v in 0..nv as u32 {
        let p = m.position(v);
        let mut q = Vec3::ZERO;
        let mut r = Vec3::ZERO;
        let mut k = 0.0f32;
        // The far ends of the sharp edges around the vertex (borders and creases), and how sharp
        // the creases are on average.
        let mut ends: Vec<Vec3> = Vec::new();
        let (mut crease_sum, mut creases) = (0.0f32, 0u32);
        let mut on_border = false;
        for h in m.vertex_out(v) {
            let w = m.position(m.dest(h));
            r += (p + w) * 0.5;
            k += 1.0;
            let f = m.face_of(h);
            if f != NONE {
                q += fp(f);
            }
            let s = sharpness(m.edge_of(h));
            if s.is_infinite() {
                on_border = true;
                ends.push(w);
            } else if s > 0.0 {
                ends.push(w);
                crease_sum += s;
                creases += 1;
            }
        }
        let smooth = if k == 0.0 || on_border { p } else { (q / k + r / k * 2.0 + p * (k - 3.0)) / k };
        let sharp_rule = match ends.as_slice() {
            [a, b] => (*a + *b + p * 6.0) / 8.0,
            _ => p,
        };
        let np = if k == 0.0 {
            p
        } else if on_border {
            // A border vertex follows its border curve; with more sharp edges it is a corner.
            if ends.len() == 2 { sharp_rule } else { p }
        } else if ends.len() < 2 {
            // A dart (one crease) or no crease: the smooth rule.
            smooth
        } else {
            // A crease (two) or a corner (more), blended in while the creases are under 1.
            let vs = (crease_sum / creases.max(1) as f32).min(1.0);
            smooth.lerp(sharp_rule, vs)
        };
        pos.push(np);
    }
    pos.extend(edge_pts);
    pos.extend(face_pts.iter().copied());
    let uv_mode = m.has_uvs();
    // The halves of a split edge keep its hard flag and one level less of its crease.
    let child = |h: u32| {
        let t = m.edge_tag(m.edge_of(h));
        modelcraft_mesh::EdgeTag { crease: (t.crease - 1.0).max(0.0), hard: t.hard }
    };
    let mut polys = Vec::with_capacity(nf * 4);
    for f in 0..nf as u32 {
        let hs: Vec<u32> = m.face_half_edges(f).collect();
        let k = hs.len();
        let centre = (nv + ne) as u32 + f;
        let uvs: Vec<Vec2> = hs.iter().map(|h| m.uv(*h)).collect();
        let uvc = uvs.iter().copied().sum::<Vec2>() / k.max(1) as f32;
        let g = |i: usize| uvs.get(i % k.max(1)).copied().unwrap_or_default();
        for i in 0..k {
            let (Some(&h), Some(&hp)) = (hs.get(i), hs.get((i + k - 1) % k)) else { continue };
            let eo = nv as u32 + m.edge_of(h);
            let ei = nv as u32 + m.edge_of(hp);
            let mut p = Polygon::new(vec![m.origin(h), eo, centre, ei]);
            if uv_mode {
                p.uvs = Some(vec![g(i), (g(i) + g(i + 1)) * 0.5, uvc, (g(i + k - 1) + g(i)) * 0.5]);
            }
            if tagged {
                let plain = modelcraft_mesh::EdgeTag::default();
                p.edges = Some(vec![child(h), plain, plain, child(hp)]);
            }
            p.patch = m.patch(f);
            p.material = m.material(f);
            polys.push(p);
        }
    }
    rebuild(pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::*;

    #[test]
    fn cube_converges_towards_a_sphere() {
        let c = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        let s = catmull_clark(&c, 3).unwrap();
        assert_eq!(s.face_count(), 6 * 64);
        assert!(closed(&s));
        assert_eq!(euler(&s), 2);
        let r: Vec<f32> = s.positions().iter().map(|p| p.length()).collect();
        let (lo, hi) = r.iter().fold((f32::MAX, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(hi / lo < 1.25, "not round: {lo}..{hi}");
        assert!(s.has_uvs());
    }

    #[test]
    fn open_grid_keeps_its_border_and_count() {
        let g = Primitive::Plane { width: 2.0, depth: 2.0, segments: 1 }.build().unwrap();
        let s = catmull_clark(&g, 2).unwrap();
        assert_eq!(s.face_count(), 16);
        // The corner stays at the corner of a single quad (boundary vertex rule with 2 boundary neighbours).
        assert!(s.positions().iter().all(|p| p.y.abs() < 1e-6));
    }

    #[test]
    fn too_many_levels_is_an_error_not_an_allocation() {
        let c = Primitive::Cube { size: Vec3::ONE, segments: 8 }.build().unwrap();
        assert!(matches!(catmull_clark(&c, 8), Err(OpError::TooLarge(_))));
    }

    #[test]
    fn fully_creased_cube_stays_a_cube_and_half_creases_land_between() {
        let c = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        let mut sharp = c.clone();
        let all: Vec<u32> = (0..c.edge_count() as u32).collect();
        sharp.update_edge_tags(&all, |t| t.crease = 10.0);
        let s = catmull_clark(&sharp, 3).unwrap();
        s.validate().unwrap();
        for p in s.positions() {
            assert!((p.abs().max_element() - 1.0).abs() < 1e-5, "{p} left the cube's surface");
        }
        // The children keep the crease, one level less per level.
        assert!((0..s.edge_count() as u32).any(|e| (s.edge_crease(e) - 7.0).abs() < 1e-6));
        // A crease of 1 is sharp for one level only; the corner ends up between the smooth and the sharp result.
        let mut one = c.clone();
        one.update_edge_tags(&all, |t| t.crease = 1.0);
        let corner = |m: &PolyMesh| m.positions().iter().map(|p| p.length()).fold(0.0f32, f32::max);
        let (smooth, half, full) = (corner(&catmull_clark(&c, 3).unwrap()), corner(&catmull_clark(&one, 3).unwrap()), corner(&s));
        assert!(smooth < half && half < full, "{smooth} < {half} < {full}");
    }

    #[test]
    fn one_creased_ring_keeps_its_edge_sharp_and_hard_flags_carry() {
        let c = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        // The four edges around the top face.
        let top: Vec<u32> = (0..c.edge_count() as u32)
            .filter(|e| {
                let (a, b) = c.edge_vertices(*e);
                c.position(a).y > 0.5 && c.position(b).y > 0.5
            })
            .collect();
        assert_eq!(top.len(), 4);
        let mut m = c.clone();
        m.update_edge_tags(&top, |t| {
            t.crease = 10.0;
            t.hard = true;
        });
        let s = catmull_clark(&m, 2).unwrap();
        // The creased ring stays in the plane of the top face (a crease curve); without the crease
        // the top sinks.
        let top_y = |m: &PolyMesh| m.positions().iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!((top_y(&s) - 1.0).abs() < 1e-5, "{}", top_y(&s));
        let on_top = s.positions().iter().filter(|p| (p.y - 1.0).abs() < 1e-5).count();
        assert!(on_top >= 16, "the ring's vertices stay up: {on_top}");
        assert!(top_y(&catmull_clark(&c, 2).unwrap()) < 0.95);
        let hard = (0..s.edge_count() as u32).filter(|e| s.edge_hard(*e)).count();
        assert_eq!(hard, 4 * 4, "each hard edge became four");
        assert!(!catmull_clark(&c, 2).unwrap().has_edge_tags());
    }
}
