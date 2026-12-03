//! Live detail's collapses and flips: fewer triangles under a coarser stroke, valences evened
//! out, the surface kept manifold through random strokes, UVs, borders and the mask kept, exact
//! undo, and nonsense input survived.

use super::*;
use crate::{BrushKind, BrushSettings, Dab, StrokeUndo};
use modelcraft_mesh::{PolyMesh, Polygon};
use modelcraft_ops::primitives::Primitive;

fn ball(seg: u32) -> SculptMesh {
    let m = Primitive::RoundCube { radius: 1.0, segments: seg }.build().unwrap();
    SculptMesh::new(&m, None, None)
}

/// A flat `n` × `n` grid of unit quads in the XZ plane, two triangles each, facing +Y. `jack`:
/// the diagonals alternate so inside vertices have 8 or 4 neighbours instead of 6.
fn grid(n: u32, jack: bool) -> SculptMesh {
    let mut p = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            p.push(Vec3::new(i as f32, 0.0, j as f32));
        }
    }
    let id = |i: u32, j: u32| j * (n + 1) + i;
    let mut faces = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            if !jack || (i + j) % 2 == 0 {
                faces.push(vec![a, d, c]);
                faces.push(vec![a, c, b]);
            } else {
                faces.push(vec![a, d, b]);
                faces.push(vec![b, d, c]);
            }
        }
    }
    SculptMesh::new(&PolyMesh::from_faces(p, &faces).unwrap(), None, None)
}

fn live(radius: f32, edge: f32, collapse: bool, strength: f32) -> BrushSettings {
    let mut b = BrushSettings::new(BrushKind::Draw, radius);
    b.strength = strength;
    b.live_detail = Some(edge);
    b.live_collapse = collapse;
    b
}

fn stroke(s: &mut SculptMesh, b: BrushSettings, centers: &[Vec3]) -> StrokeUndo {
    s.begin_stroke(b);
    for c in centers {
        s.dab(Dab { center: *c, view_dir: -c.normalize_or(Vec3::Y), pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
    }
    s.end_stroke().map(|(u, _)| u).unwrap_or_default()
}

/// The triangles that show, built as a mesh that needed no repair.
fn clean(s: &SculptMesh) -> PolyMesh {
    let polys = s.triangles().iter().filter(|t| !is_dead(t)).map(|t| Polygon::new(t.to_vec())).collect();
    let (m, report) = PolyMesh::build(s.positions.clone(), polys).unwrap();
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(m.vertex_count(), s.vertex_count());
    assert_eq!(m.face_count(), s.live_triangle_count());
    m
}

fn closed(m: &PolyMesh) -> bool {
    (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

/// Used vertices − edges + faces.
fn euler(s: &SculptMesh, m: &PolyMesh) -> i64 {
    let mut used = vec![false; s.vertex_count()];
    for t in s.triangles().iter().filter(|t| !is_dead(t)) {
        for v in t {
            used[*v as usize] = true;
        }
    }
    used.iter().filter(|u| **u).count() as i64 - m.edge_count() as i64 + m.face_count() as i64
}

type Snapshot = (Vec<Vec3>, Vec<f32>, Vec<[u32; 3]>);

fn snapshot(s: &SculptMesh) -> Snapshot {
    (s.positions.clone(), s.mask.clone(), s.triangles().to_vec())
}

#[test]
fn a_coarser_stroke_collapses_what_a_finer_one_split() {
    let mut s = ball(6);
    stroke(&mut s, live(0.5, 0.03, false, 0.0), &[Vec3::Y; 3]);
    let split = s.live_triangle_count();
    let before = snapshot(&s);
    let _ = s.take_dirty_triangles();
    let u = stroke(&mut s, live(0.5, 0.3, true, 0.0), &[Vec3::Y; 4]);
    let after = s.live_triangle_count();
    assert!(after < split, "{split} -> {after}");
    assert!(s.triangle_count() > after, "collapsed slots stay, so indices never move");
    let m = clean(&s);
    assert!(closed(&m), "no cracks");
    assert_eq!(euler(&s, &m), 2, "still a sphere");
    assert!(s.normals.iter().all(|n| (n.length() - 1.0).abs() < 1e-3));
    // The renderer is told which triangles changed, once.
    assert!(!s.take_dirty_triangles().is_empty());
    assert!(s.take_dirty_triangles().is_empty());
    // Picking still finds the surface over the collapsed area.
    let (_, p, t) = s.raycast(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y).unwrap();
    assert!(p.y > 0.9 && !is_dead(&s.triangles()[t as usize]));
    // One undo record: exactly back, exactly forward.
    let done = snapshot(&s);
    s.apply_undo(&u, false);
    assert_eq!(snapshot(&s), before);
    assert_eq!(s.live_triangle_count(), split);
    s.apply_undo(&u, true);
    assert_eq!(snapshot(&s), done);
    assert_eq!(s.live_triangle_count(), after);
    // Faces and their patches follow the triangles that show.
    assert_eq!(s.face_count(), after);
    assert_eq!(s.face_patches().len(), after);
    assert_eq!(s.to_poly_mesh().unwrap().face_count(), after);
}

#[test]
fn a_replayed_stroke_collapses_and_flips_the_same_way() {
    let mut a = ball(6);
    stroke(&mut a, live(0.5, 0.03, false, 0.2), &[Vec3::Y; 2]);
    let mut b = ball(6);
    stroke(&mut b, live(0.5, 0.03, false, 0.2), &[Vec3::Y; 2]);
    let coarse = live(0.5, 0.25, true, 0.3);
    let dabs = [Vec3::Y, Vec3::new(0.1, 1.0, 0.0).normalize(), Vec3::new(0.2, 1.0, 0.1).normalize()];
    a.begin_stroke(coarse);
    for c in dabs {
        a.dab(Dab { center: c, view_dir: -c, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 });
    }
    let (_, recorded) = a.end_stroke().unwrap();
    b.replay(&recorded);
    assert_eq!(snapshot(&a), snapshot(&b));
    assert_eq!(a.normals, b.normals);
}

#[test]
fn flips_bring_valences_towards_the_regular_ones() {
    let mut s = grid(6, true);
    // Squared distance of every used vertex's valence from 6 (4 on the border).
    let deviation = |s: &SculptMesh| -> i64 {
        (0..s.vertex_count() as u32)
            .filter(|v| !s.vertex_tris(*v).is_empty())
            .map(|v| {
                let target = if s.on_border(v) { 4 } else { 6 };
                let d = s.neighbors(v).len() as i64 - target;
                d * d
            })
            .sum()
    };
    let start = snapshot(&s);
    s.begin_stroke(live(10.0, 2.0, true, 0.0));
    let mut st = s.stroke.take().unwrap();
    s.begin_topology(&mut st);
    let before = deviation(&s);
    let flips = s.flip_sphere(&mut st, Vec3::new(3.0, 0.0, 3.0), 10.0, 2.0);
    let after = deviation(&s);
    s.stroke = Some(st);
    let (u, _) = s.end_stroke().unwrap();
    assert!(flips > 0);
    assert!(after < before, "{before} -> {after}");
    // Same triangle count, still one clean flat sheet facing up.
    assert_eq!(s.live_triangle_count(), 72);
    let m = clean(&s);
    assert_eq!(euler(&s, &m), 1);
    assert!(s.normals.iter().all(|n| n.dot(Vec3::Y) > 0.999));
    assert!(s.positions.iter().zip(&start.0).all(|(a, b)| a == b), "a flip moves no vertex");
    s.apply_undo(&u, false);
    assert_eq!(snapshot(&s), start);
}

#[test]
fn random_strokes_keep_the_surface_manifold_and_undo_exactly() {
    for seed in 1..=6u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u64 << 24) as f32
        };
        let mut s = ball(5);
        let start = snapshot(&s);
        let mut undos = Vec::new();
        for k in 0..6 {
            let c = Vec3::new(next() * 2.0 - 1.0, next() * 2.0 - 1.0, next() * 2.0 - 1.0).normalize_or(Vec3::Y);
            let mut b = live(0.2 + next() * 0.5, 0.01 + next() * 0.3, k % 3 != 0, next() * 0.5);
            b.kind = [BrushKind::Draw, BrushKind::Smooth, BrushKind::Inflate, BrushKind::Pinch][(next() * 3.99) as usize];
            b.invert = next() > 0.5;
            let dabs: Vec<Vec3> = (0..4).map(|i| (c + Vec3::splat(i as f32 * 0.03)).normalize_or(Vec3::Y)).collect();
            undos.push(stroke(&mut s, b, &dabs));
            let m = clean(&s);
            assert!(closed(&m), "seed {seed}, stroke {k}");
            assert_eq!(euler(&s, &m), 2, "seed {seed}, stroke {k}");
            assert!(s.normals.iter().all(|n| n.is_finite()), "seed {seed}, stroke {k}");
        }
        for u in undos.iter().rev() {
            s.apply_undo(u, false);
        }
        assert_eq!(snapshot(&s), start, "seed {seed}");
    }
}

/// UV area over model area of every face of `m`.
fn ratios(m: &PolyMesh) -> Vec<f32> {
    (0..m.face_count() as u32)
        .map(|f| {
            let uv: Vec<glam::Vec2> = m.face_half_edges(f).map(|h| m.uv(h)).collect();
            let p: Vec<Vec3> = m.face_vertices(f).map(|v| m.position(v)).collect();
            let a_uv = (uv[1] - uv[0]).perp_dot(uv[2] - uv[0]).abs() * 0.5;
            let a = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
            a_uv / a.max(1e-12)
        })
        .collect()
}

#[test]
fn uvs_survive_collapses_and_flips() {
    // A cube: every side is its own UV island, so every edge between sides is a seam.
    let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let mut s = SculptMesh::new(&cube, None, None);
    assert!(s.has_uvs());
    let want = ratios(&s.to_poly_mesh().unwrap());
    let (lo, hi) = want.iter().fold((f32::MAX, 0.0f32), |(l, h), r| (l.min(*r), h.max(*r)));
    // Strength 0: nothing moves but the collapses, so each side stays flat and keeps its ratio.
    stroke(&mut s, live(1.5, 0.1, false, 0.0), &[Vec3::Y; 2]);
    let split = s.live_triangle_count();
    let u = stroke(&mut s, live(1.5, 0.6, true, 0.0), &[Vec3::Y; 3]);
    assert!(s.live_triangle_count() < split, "{split} -> {}", s.live_triangle_count());
    let m = s.to_poly_mesh().unwrap();
    assert!(m.has_uvs(), "collapses kept the UVs");
    assert!(m.corner_uvs().iter().all(|uv| uv.is_finite()));
    for (f, r) in ratios(&m).iter().enumerate() {
        assert!(*r > lo * 0.999 && *r < hi * 1.001, "triangle {f}: ratio {r} outside {lo}..{hi}: UVs mixed across a seam");
    }
    let after = m.corner_uvs().to_vec();
    s.apply_undo(&u, false);
    s.apply_undo(&u, true);
    assert_eq!(s.to_poly_mesh().unwrap().corner_uvs(), after.as_slice());
}

#[test]
fn collapses_keep_borders_and_masked_vertices_where_they_are() {
    let mut s = grid(4, false);
    stroke(&mut s, live(1.5, 0.1, false, 0.0), &[Vec3::new(2.0, 0.0, 0.0); 2]);
    // Mask everything right of x = 2.
    for (m, p) in s.mask.iter_mut().zip(&s.positions) {
        *m = if p.x > 2.0 + 1e-4 { 1.0 } else { 0.0 };
    }
    let border = |s: &SculptMesh| {
        let m = clean(s);
        (0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count()
    };
    let (edges_before, positions, split) = (border(&s), s.positions.clone(), s.live_triangle_count());
    stroke(&mut s, live(1.5, 1.0, true, 0.0), &[Vec3::new(2.0, 0.0, 0.0); 3]);
    assert!(s.live_triangle_count() < split, "{split} -> {}", s.live_triangle_count());
    assert_eq!(border(&s), edges_before, "the outline keeps every edge");
    for (v, (p, q)) in positions.iter().zip(&s.positions).enumerate() {
        if p.z.abs() < 1e-6 || p.x > 2.0 + 1e-4 {
            assert_eq!(p, q, "vertex {v} on the border or under the mask moved");
        }
    }
}

#[test]
fn hostile_sizes_and_positions_neither_crash_nor_run_away() {
    for edge in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::MAX, f32::MIN_POSITIVE, 1e-30] {
        let mut s = ball(4);
        let start = snapshot(&s);
        let u = stroke(&mut s, live(0.6, edge, true, 0.3), &[Vec3::Y, Vec3::X]);
        let m = clean(&s);
        assert!(closed(&m), "detail size {edge}");
        assert_eq!(euler(&s, &m), 2, "detail size {edge}");
        s.apply_undo(&u, false);
        assert_eq!(snapshot(&s), start, "detail size {edge}");
    }
    // A vertex that is not a number is left alone; the rest still works.
    let mut s = ball(4);
    s.positions[0] = Vec3::NAN;
    let _ = stroke(&mut s, live(3.0, 0.05, true, 0.3), &[Vec3::Y, Vec3::NAN, Vec3::splat(f32::INFINITY), -Vec3::Y]);
    assert!(s.live_triangle_count() > 0);
    // The pieces called directly with nonsense do nothing.
    s.begin_stroke(live(0.5, 0.1, true, 0.0));
    let mut st = s.stroke.take().unwrap();
    assert_eq!(s.tidy_sphere(&mut st, Vec3::NAN, 0.5, 0.1), 0);
    assert_eq!(s.tidy_sphere(&mut st, Vec3::Y, f32::INFINITY, 0.1), 0);
    assert_eq!(s.tidy_sphere(&mut st, Vec3::Y, 0.5, f32::NAN), 0);
    assert_eq!(s.tidy_sphere(&mut st, Vec3::Y, -1.0, 0.1), 0);
    assert_eq!(s.collapse_sphere(&mut st, Vec3::Y, 0.5, f32::NAN, 1.0), 0);
    assert_eq!(s.flip_sphere(&mut st, Vec3::Y, 0.5, -1.0), 0);
    s.stroke = Some(st);
    let _ = s.end_stroke();
    // A dense patch: every dab stays within its caps.
    let mut s = ball(4);
    stroke(&mut s, live(0.6, 1e-3, false, 0.0), &[Vec3::Y; 4]);
    let dense = s.live_triangle_count();
    stroke(&mut s, live(0.6, 10.0, true, 0.0), &[Vec3::Y]);
    assert!(dense - s.live_triangle_count() <= 2 * MAX_COLLAPSES);
}
