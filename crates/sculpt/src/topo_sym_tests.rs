use super::*;
use crate::{BrushKind, BrushSettings, Dab, SculptMesh};
use glam::Vec3;
use modelcraft_mesh::PolyMesh;

/// A flat sheet of `n × n` quads in the XY plane from −1 to 1, facing +Z. Vertex `i + j·(n+1)`
/// sits at column `i`, row `j`; the middle column (n even) is the seam x = 0.
fn sheet(n: u32) -> PolyMesh {
    let k = n + 1;
    let mut pos = Vec::new();
    for j in 0..k {
        for i in 0..k {
            pos.push(Vec3::new(-1.0 + 2.0 * i as f32 / n as f32, -1.0 + 2.0 * j as f32 / n as f32, 0.0));
        }
    }
    let mut faces = Vec::new();
    for j in 0..n {
        for i in 0..n {
            let v = i + j * k;
            faces.push(vec![v, v + 1, v + 1 + k, v + k]);
        }
    }
    PolyMesh::from_faces(pos, &faces).unwrap()
}

fn vid(n: u32, i: u32, j: u32) -> u32 {
    i + j * (n + 1)
}

/// The seam edge between rows 1 and 2 of the middle column.
fn seam_seed(n: u32) -> TopoSeed {
    TopoSeed { a: vid(n, n / 2, 1), b: vid(n, n / 2, 2), across: false }
}

#[test]
fn a_symmetric_sheet_pairs_column_i_with_column_n_minus_i() {
    let n = 8;
    let m = sheet(n);
    let p = find_pairs(&m, seam_seed(n)).unwrap();
    assert_eq!(p.len(), m.vertex_count());
    for j in 0..=n {
        for i in 0..=n {
            assert_eq!(p.pair(vid(n, i, j)), Some(vid(n, n - i, j)), "vertex at column {i} row {j}");
        }
    }
    // The seam maps to itself.
    assert_eq!(p.seam_count(), (n + 1) as usize);
    assert_eq!(p.pair(vid(n, n / 2, 5)), Some(vid(n, n / 2, 5)));
}

#[test]
fn the_pairing_ignores_positions() {
    // Scramble every position: the connectivity alone decides.
    let n = 6;
    let mut m = sheet(n);
    m.map_positions(|v, _| Vec3::new((v as f32 * 1.7).sin(), (v as f32 * 0.3).cos(), v as f32 * 0.01));
    let p = find_pairs(&m, seam_seed(n)).unwrap();
    assert_eq!(p.pair(vid(n, 0, 3)), Some(vid(n, n, 3)));
}

#[test]
fn a_crossing_seed_pairs_a_mesh_with_no_edge_on_the_plane() {
    // Odd columns: the plane x = 0 runs through the middle of a column of quads.
    let n = 5;
    let m = sheet(n);
    let p = find_pairs(&m, TopoSeed { a: vid(n, 2, 1), b: vid(n, 3, 1), across: true }).unwrap();
    assert_eq!(p.pair(vid(n, 0, 4)), Some(vid(n, 5, 4)));
    assert_eq!(p.seam_count(), 0);
    // The edge does not lie on the plane, so as an on-plane seed it fails; from_edge finds it.
    assert!(find_pairs(&m, TopoSeed { a: vid(n, 2, 1), b: vid(n, 3, 1), across: false }).is_err());
    assert!(find_pairs_from_edge(&m, vid(n, 2, 1), vid(n, 3, 1)).unwrap().seed().across);
}

#[test]
fn an_asymmetric_topology_fails_with_a_count() {
    // Split one quad on the right into two triangles: no mirror for the diagonal.
    let n = 4;
    let k = n + 1;
    let base = sheet(n);
    let mut faces: Vec<Vec<u32>> = (0..base.face_count() as u32).map(|f| base.face_vertices(f).collect()).collect();
    let v = vid(n, 3, 1);
    let at = faces.iter().position(|f| f.first() == Some(&v)).unwrap();
    faces.remove(at);
    faces.push(vec![v, v + 1, v + 1 + k]);
    faces.push(vec![v, v + 1 + k, v + k]);
    let m = PolyMesh::from_faces(base.positions().to_vec(), &faces).unwrap();
    match find_pairs(&m, seam_seed(n)) {
        Err(TopoSymError::Asymmetric { unmatched, total }) => {
            assert!(unmatched > 0 && unmatched <= total, "{unmatched} of {total}");
            assert_eq!(total, m.vertex_count());
        }
        other => panic!("expected an asymmetry, got {other:?}"),
    }
    // A second piece that is not mirrored is reported too.
    let mut pos = sheet(2).positions().to_vec();
    pos.extend([Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0), Vec3::new(5.0, 1.0, 0.0)]);
    let mut faces: Vec<Vec<u32>> = (0..4).map(|f| sheet(2).face_vertices(f).collect()).collect();
    faces.push(vec![9, 10, 11]);
    let m = PolyMesh::from_faces(pos, &faces).unwrap();
    assert_eq!(find_pairs(&m, seam_seed(2)), Err(TopoSymError::Asymmetric { unmatched: 3, total: 12 }));
}

#[test]
fn hostile_seeds_are_refused() {
    let n = 4;
    let m = sheet(n);
    // Out of range.
    assert_eq!(find_pairs(&m, TopoSeed { a: 0, b: u32::MAX, across: false }), Err(TopoSymError::OutOfRange { vertex: u32::MAX, count: 25 }));
    assert!(matches!(find_pairs(&m, TopoSeed { a: 99, b: 0, across: true }), Err(TopoSymError::OutOfRange { .. })));
    // Not an edge, or the same vertex twice.
    assert_eq!(find_pairs(&m, TopoSeed { a: 0, b: 24, across: false }), Err(TopoSymError::NoEdge { a: 0, b: 24 }));
    assert_eq!(find_pairs(&m, TopoSeed { a: 3, b: 3, across: false }), Err(TopoSymError::NoEdge { a: 3, b: 3 }));
    // A border edge lying "on the plane" has a face on one side only.
    let (a, b) = (vid(n, n / 2, 0), vid(n, n / 2 + 1, 0));
    assert_eq!(find_pairs(&m, TopoSeed { a, b, across: false }), Err(TopoSymError::BoundaryEdge { a, b }));
    // An edge that is not a mirror line at all fails with a count, never a guess.
    assert!(matches!(find_pairs(&m, TopoSeed { a: vid(n, 1, 1), b: vid(n, 1, 2), across: false }), Err(TopoSymError::Asymmetric { .. })));
    // An empty mesh.
    assert_eq!(find_pairs(&PolyMesh::default(), TopoSeed { a: 0, b: 1, across: false }), Err(TopoSymError::Empty));
    // The plane search with positions that do not fit.
    assert!(matches!(find_pairs_on_plane(&m, &[], 0), Err(TopoSymError::Mesh(_))));
}

#[test]
fn the_walk_is_bounded_and_flat_on_a_long_strip() {
    // 2 × 60 000 quads: a recursive walk would overflow the stack; this one is a queue.
    let (w, h) = (2u32, 60_000u32);
    let k = w + 1;
    let pos: Vec<Vec3> = (0..=h).flat_map(|j| (0..k).map(move |i| Vec3::new(i as f32 - 1.0, j as f32, 0.0))).collect();
    let faces: Vec<Vec<u32>> = (0..h).flat_map(|j| (0..w).map(move |i| i + j * k)).map(|v| vec![v, v + 1, v + 1 + k, v + k]).collect();
    let m = PolyMesh::from_faces(pos, &faces).unwrap();
    let p = find_pairs(&m, TopoSeed { a: 1 + 5 * k, b: 1 + 6 * k, across: false }).unwrap();
    assert_eq!(p.pair(0), Some(2));
    assert_eq!(p.seam_count(), (h + 1) as usize);
}

#[test]
fn the_plane_search_finds_the_seam_of_a_closed_mesh() {
    let m = modelcraft_ops::primitives::Primitive::RoundCube { radius: 1.0, segments: 8 }.build().unwrap();
    let p = find_pairs_on_plane(&m, m.positions(), 0).unwrap();
    for v in 0..m.vertex_count() as u32 {
        let (a, b) = (m.position(v), m.position(p.pair(v).unwrap()));
        assert!((a.x + b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4, "{v}: {a} vs {b}");
    }
}

#[test]
fn mirroring_a_displacement_flips_the_third_axis() {
    let frame = (Vec3::Z, Vec3::Y);
    let d = Vec3::new(0.3, 0.2, 0.5);
    // Same frame: the component across (x here, since z × y = −x) flips.
    assert!((mirror_displacement(d, frame, frame) - Vec3::new(-0.3, 0.2, 0.5)).length() < 1e-6);
    // Degenerate frames give no move rather than garbage.
    assert_eq!(mirror_displacement(d, (Vec3::ZERO, Vec3::Y), frame), Vec3::ZERO);
    assert_eq!(mirror_displacement(d, (Vec3::Z, Vec3::Z), frame), Vec3::ZERO);
}

/// The sheet with its right half (x > 0) bent back about the seam by `angle` radians.
fn bent(n: u32, angle: f32) -> (PolyMesh, Vec<Vec3>) {
    let m = sheet(n);
    let (s, c) = angle.sin_cos();
    let posed = m.positions().iter().map(|p| if p.x > 0.0 { Vec3::new(p.x * c, p.y, -p.x * s) } else { *p }).collect();
    (m, posed)
}

fn draw(seed: Option<TopoSeed>) -> BrushSettings {
    let mut b = BrushSettings::new(BrushKind::Draw, 0.35);
    b.symmetry.topo = seed;
    b
}

fn dab(center: Vec3) -> Dab {
    Dab { center, view_dir: -Vec3::Z, pressure: 1.0, grab_delta: Vec3::ZERO, scale: 1.0 }
}

#[test]
fn a_stroke_on_the_left_raises_the_partners_on_the_bent_right() {
    let n = 16;
    let (m, posed) = bent(n, 1.0);
    let mut s = SculptMesh::new(&m, Some(&posed), None);
    let before = s.positions.clone();
    let normals = s.normals.clone();
    s.begin_stroke(draw(Some(seam_seed(n))));
    s.dab(dab(Vec3::new(-0.5, 0.0, 0.0)));
    let (undo, stroke) = s.end_stroke().unwrap();
    assert!(!undo.is_empty());
    let left = vid(n, 4, n / 2); // x = −0.5, y = 0
    let right = vid(n, n - 4, n / 2);
    let dl = s.positions[left as usize] - before[left as usize];
    let dr = s.positions[right as usize] - before[right as usize];
    assert!(dl.length() > 1e-3, "the stroke moved the left vertex");
    // The partner rose by as much, along its own (bent) normal.
    assert!((dr.length() - dl.length()).abs() < 1e-4, "{} vs {}", dr.length(), dl.length());
    assert!(dr.normalize().dot(normals[right as usize]) > 0.999);
    // A position mirror would have aimed at x = +0.5 on the unbent plane, which the bent side
    // does not pass through: nothing there moved except the partners.
    for (v, (a, b)) in before.iter().zip(&s.positions).enumerate() {
        if a != b && a.x > 0.0 {
            // Every vertex moved on the right is the partner of one moved on the left.
            let (i, j) = (v as u32 % (n + 1), v as u32 / (n + 1));
            let w = vid(n, n - i, j) as usize;
            assert!(before[w] != s.positions[w], "vertex {v} moved without its partner");
        }
    }
    // The stroke keeps its seed, so a replay on the same mesh is bit for bit the same.
    assert_eq!(stroke.brush.symmetry.topo, Some(seam_seed(n)));
    let json = serde_json::to_string(&stroke).unwrap();
    let back: crate::Stroke = serde_json::from_str(&json).unwrap();
    let mut again = SculptMesh::new(&m, Some(&posed), None);
    again.replay(&back);
    assert!(again.positions.iter().zip(&s.positions).all(|(a, b)| a.to_array().map(f32::to_bits) == b.to_array().map(f32::to_bits)));
}

#[test]
fn seam_vertices_move_once_for_each_side() {
    let n = 8;
    let mut s = SculptMesh::new(&sheet(n), None, None);
    let before = s.positions.clone();
    s.begin_stroke(draw(Some(seam_seed(n))));
    s.dab(dab(Vec3::new(0.0, 0.0, 0.0)));
    s.end_stroke().unwrap();
    let seam = vid(n, n / 2, n / 2);
    let d = s.positions[seam as usize] - before[seam as usize];
    // Straight up: the sideways parts of the two moves cancel on the seam.
    assert!(d.z > 0.0 && d.x.abs() < 1e-5, "{d}");
    // And the two sides stay mirror images.
    for j in 0..=n {
        for i in 0..=n {
            let (a, b) = (s.positions[vid(n, i, j) as usize], s.positions[vid(n, n - i, j) as usize]);
            assert!((a.x + b.x).abs() < 1e-5 && (a.z - b.z).abs() < 1e-5, "{i},{j}: {a} {b}");
        }
    }
}

#[test]
fn without_a_pairing_the_stroke_falls_back_to_the_mirrors() {
    let n = 8;
    let mut s = SculptMesh::new(&sheet(n), None, None);
    // A seed that is not an edge: no pairing, so the stroke runs as if there were none.
    let mut b = draw(Some(TopoSeed { a: 0, b: 80, across: false }));
    b.symmetry.x = true;
    assert!(s.topo_pairs(TopoSeed { a: 0, b: 80, across: false }).is_err());
    s.begin_stroke(b);
    s.dab(dab(Vec3::new(-0.5, 0.0, 0.0)));
    s.end_stroke().unwrap();
    let (l, r) = (s.positions[vid(n, 2, 4) as usize], s.positions[vid(n, 6, 4) as usize]);
    assert!(l.z > 0.0 && (l.z - r.z).abs() < 1e-6, "the X mirror applied: {l} {r}");
}

#[test]
fn the_mask_is_mirrored_and_live_detail_waits() {
    let n = 8;
    let mut s = SculptMesh::new(&sheet(n), None, None);
    let mut b = BrushSettings::new(BrushKind::Mask, 0.3);
    b.symmetry.topo = Some(seam_seed(n));
    b.live_detail = Some(0.01);
    s.begin_stroke(b);
    s.dab(dab(Vec3::new(-0.5, 0.0, 0.0)));
    let (_, stroke) = s.end_stroke().unwrap();
    assert!(stroke.brush.live_detail.is_none(), "live detail is off while the pairing is used");
    assert!(!s.topology_changed());
    let (l, r) = (s.mask[vid(n, 2, 4) as usize], s.mask[vid(n, 6, 4) as usize]);
    assert!(l > 0.0 && l == r, "{l} {r}");
}

#[test]
fn the_pairing_is_found_again_after_the_triangles_change() {
    let n = 8;
    let mut s = SculptMesh::new(&sheet(n), None, None);
    let seed = seam_seed(n);
    assert!(s.topo_pairs(seed).is_ok());
    // Live detail on one side only: the faces are triangles now and not symmetric.
    let mut b = BrushSettings::new(BrushKind::Draw, 0.3);
    b.live_detail = Some(0.02);
    s.begin_stroke(b);
    s.dab(dab(Vec3::new(-0.5, 0.0, 0.0)));
    s.end_stroke().unwrap();
    assert!(s.topology_changed());
    assert!(matches!(s.topo_pairs(seed), Err(TopoSymError::Asymmetric { .. })));
}
