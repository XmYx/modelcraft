use glam::Vec3;
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::primitives::Primitive;
use modelcraft_ops::subdivide::catmull_clark;

use super::{MAX_FIT_ITERATIONS, MIN_FIT_ITERATIONS, ReconstructError, Reconstruction, fit_iterations, reconstruct};
use crate::detail::{Refine, step_down, step_up};

/// The cages are about 2 units across; an exactly subdivided mesh gives them back this closely.
const CAGE_TOLERANCE: f32 = 1e-3;

fn sub(m: &PolyMesh) -> Option<PolyMesh> {
    catmull_clark(m, 1).ok()
}

fn run(dense: &PolyMesh, max: u8) -> Result<Reconstruction, ReconstructError> {
    reconstruct(dense, max, &sub)
}

/// A square pyramid: one quad and four triangles, a valence-4 apex and valence-3 corners.
fn pyramid() -> PolyMesh {
    let p = vec![Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, -1.0), Vec3::new(1.2, 0.1, 0.9), Vec3::new(-0.8, 0.0, 1.0), Vec3::new(0.1, 1.5, 0.2)];
    PolyMesh::from_faces(p, &[vec![0, 1, 2, 3], vec![1, 0, 4], vec![2, 1, 4], vec![3, 2, 4], vec![0, 3, 4]]).unwrap()
}

fn cages() -> Vec<(&'static str, PolyMesh)> {
    vec![
        ("cube", Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()),
        ("torus", Primitive::Torus { radius: 1.0, tube: 0.4, segments: 5, sides: 3 }.build().unwrap()),
        ("open grid", Primitive::Plane { width: 2.0, depth: 2.0, segments: 3 }.build().unwrap()),
        ("pentagon prism", Primitive::Cylinder { radius: 1.0, height: 2.0, sides: 5, rings: 1, caps: true }.build().unwrap()),
        ("pyramid", pyramid()),
    ]
}

/// `cage` has the connectivity of `original` and its points within `tol`: every vertex has its
/// own nearest original vertex, and the faces are the same loops in the same direction.
fn same_cage(name: &str, cage: &PolyMesh, original: &PolyMesh, tol: f32) {
    assert_eq!((cage.vertex_count(), cage.face_count(), cage.edge_count()), (original.vertex_count(), original.face_count(), original.edge_count()), "{name}");
    let map: Vec<u32> = cage
        .positions()
        .iter()
        .map(|p| {
            let (i, d) =
                original.positions().iter().enumerate().map(|(i, q)| (i as u32, p.distance(*q))).fold((0, f32::MAX), |a, b| if b.1 < a.1 { b } else { a });
            assert!(d <= tol, "{name}: a cage point is {d} away from the original");
            i
        })
        .collect();
    let mut seen = map.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), map.len(), "{name}: two cage points share an original vertex");
    let canon = |mut f: Vec<u32>| {
        let k = f.iter().enumerate().min_by_key(|(_, v)| **v).map(|(i, _)| i).unwrap_or(0);
        f.rotate_left(k);
        f
    };
    let mut want: Vec<Vec<u32>> = (0..original.face_count() as u32).map(|f| canon(original.face_vertices(f).collect())).collect();
    let mut got: Vec<Vec<u32>> = (0..cage.face_count() as u32).map(|f| canon(cage.face_vertices(f).map(|v| map[v as usize]).collect())).collect();
    want.sort();
    got.sort();
    assert_eq!(got, want, "{name}: the faces differ");
}

/// The maps say which dense vertex and face each vertex and face of `fine` is.
fn maps_line_up(r: &Reconstruction, dense: &PolyMesh) {
    assert_eq!(r.vertex_of.len(), dense.vertex_count());
    assert_eq!(r.face_of.len(), dense.face_count());
    for f in 0..r.fine.face_count() as u32 {
        let mapped: Vec<u32> = r.fine.face_vertices(f).map(|v| r.vertex_of[v as usize]).collect();
        let d: Vec<u32> = dense.face_vertices(r.face_of[f as usize]).collect();
        let k = d.iter().position(|v| *v == mapped[0]).unwrap();
        let mut d = d;
        d.rotate_left(k);
        assert_eq!(mapped, d, "face {f}");
    }
}

#[test]
fn subdivided_cages_come_back_with_their_connectivity_and_points() {
    for (name, cage) in cages() {
        for n in 1..=3u8 {
            let dense = catmull_clark(&cage, u32::from(n)).unwrap();
            let r = run(&dense, 8).unwrap_or_else(|e| panic!("{name} x{n}: {e}"));
            assert_eq!(r.levels, n, "{name} x{n}");
            same_cage(name, &r.cage, &cage, CAGE_TOLERANCE);
            maps_line_up(&r, &dense);
            // The subdivided cage lands on the dense points.
            for (i, d) in r.vertex_of.iter().enumerate() {
                assert!(r.fine.position(i as u32).distance(dense.position(*d)) < 2.0 * CAGE_TOLERANCE, "{name} x{n}: vertex {i}");
            }
        }
    }
}

#[test]
fn the_level_count_is_capped() {
    let cage = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let dense = catmull_clark(&cage, 3).unwrap();
    let r = run(&dense, 2).unwrap();
    assert_eq!(r.levels, 2);
    assert_eq!(r.cage.face_count(), 6 * 4);
    // Zero levels asked for still means one.
    assert_eq!(run(&dense, 0).unwrap().levels, 1);
}

#[test]
fn a_shuffled_dense_mesh_is_still_found() {
    // The dense mesh need not list its points or faces in the subdivision's order.
    let cage = Primitive::Torus { radius: 1.0, tube: 0.4, segments: 5, sides: 3 }.build().unwrap();
    let dense = catmull_clark(&cage, 2).unwrap();
    let n = dense.vertex_count() as u32;
    let perm = |v: u32| (v * 7 + 3) % n;
    let mut positions = vec![Vec3::ZERO; n as usize];
    for v in 0..n {
        positions[perm(v) as usize] = dense.position(v);
    }
    let mut faces: Vec<Vec<u32>> = (0..dense.face_count() as u32)
        .map(|f| {
            let mut l: Vec<u32> = dense.face_vertices(f).map(perm).collect();
            l.rotate_left((f % 4) as usize);
            l
        })
        .collect();
    faces.reverse();
    let shuffled = PolyMesh::from_faces(positions, &faces).unwrap();
    let r = run(&shuffled, 8).unwrap();
    assert_eq!(r.levels, 2);
    same_cage("shuffled torus", &r.cage, &cage, CAGE_TOLERANCE);
    maps_line_up(&r, &shuffled);
}

fn noisy(m: &PolyMesh, amount: f32) -> Vec<Vec3> {
    let h = |i: u32, k: u32| ((i.wrapping_mul(2654435761).wrapping_add(k.wrapping_mul(40503)) >> 8) & 0xffff) as f32 / 65535.0 - 0.5;
    m.positions().iter().enumerate().map(|(i, p)| *p + Vec3::new(h(i as u32, 1), h(i as u32, 2), h(i as u32, 3)) * amount).collect()
}

#[test]
fn a_sculpted_dense_mesh_steps_down_and_back_up_exactly() {
    let cage = pyramid();
    let mut dense = catmull_clark(&cage, 2).unwrap();
    let sculpted = noisy(&dense, 0.15);
    dense.set_positions(&sculpted).unwrap();
    let r = run(&dense, 8).unwrap();
    assert_eq!(r.levels, 2);
    let top: Vec<Vec3> = r.vertex_of.iter().map(|d| sculpted[*d as usize]).collect();
    let mid = catmull_clark(&r.cage, 1).unwrap();
    let (r1, r0) = (Refine::new(&mid), Refine::new(&r.cage));
    let (c1, d2) = step_down(&r1, &r.fine, &top).unwrap();
    let (c0, d1) = step_down(&r0, &mid, &c1).unwrap();
    let back1 = step_up(&r0, &mid, &c0, Some(&d1)).unwrap();
    let back2 = step_up(&r1, &r.fine, &back1, Some(&d2)).unwrap();
    for (a, b) in back2.iter().zip(&top) {
        assert!(a.distance(*b) < 1e-4, "{a} vs {b}");
    }
    // The sculpt is close to its cage, so the fitted cage still is.
    same_cage("sculpted pyramid", &r.cage, &cage, 0.3);
}

#[test]
fn triangles_are_refused_with_their_count() {
    let cage = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let dense = catmull_clark(&cage, 2).unwrap();
    let (tris, _) = dense.triangulate();
    let faces: Vec<Vec<u32>> = tris.iter().map(|t| t.to_vec()).collect();
    let triangulated = PolyMesh::from_faces(dense.positions().to_vec(), &faces).unwrap();
    assert_eq!(run(&triangulated, 8).unwrap_err(), ReconstructError::NotQuads { count: faces.len(), total: faces.len() });
    // A decimated mesh is triangles too.
    let decimated = modelcraft_ops::decimate::decimate(&dense, 0.5).unwrap();
    assert!(matches!(run(&decimated, 8), Err(ReconstructError::NotQuads { .. })));
}

#[test]
fn quads_that_are_no_subdivision_are_refused_with_the_misfits_counted() {
    // An odd grid has no coarser grid under it.
    let grid = Primitive::Plane { width: 2.0, depth: 2.0, segments: 3 }.build().unwrap();
    let e = run(&grid, 8).unwrap_err();
    assert!(matches!(e, ReconstructError::Misfit { count, total: 9 } if count > 0), "{e:?}");
    assert!(e.to_string().contains("of the 9 quads do not fit"), "{e}");
    // A subdivided cube with one loose quad beside it: the quad is the one misfit.
    let cube = catmull_clark(&Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap(), 1).unwrap();
    let mut positions = cube.positions().to_vec();
    let base = positions.len() as u32;
    positions.extend([Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0), Vec3::new(6.0, 1.0, 0.0), Vec3::new(5.0, 1.0, 0.0)]);
    let mut faces: Vec<Vec<u32>> = (0..cube.face_count() as u32).map(|f| cube.face_vertices(f).collect()).collect();
    faces.push(vec![base, base + 1, base + 2, base + 3]);
    let with_quad = PolyMesh::from_faces(positions, &faces).unwrap();
    assert_eq!(run(&with_quad, 8).unwrap_err(), ReconstructError::Misfit { count: 1, total: 25 });
    // A subdivided torus with one quad taken out: only the quads around the hole misfit.
    let torus = catmull_clark(&Primitive::Torus { radius: 1.0, tube: 0.4, segments: 5, sides: 3 }.build().unwrap(), 1).unwrap();
    let mut faces: Vec<Vec<u32>> = (0..torus.face_count() as u32).map(|f| torus.face_vertices(f).collect()).collect();
    faces.swap_remove(0);
    let open = PolyMesh::from_faces(torus.positions().to_vec(), &faces).unwrap();
    let e = run(&open, 8).unwrap_err();
    assert!(matches!(e, ReconstructError::Misfit { count, .. } if count > 0 && count < faces.len()), "{e:?}");
}

#[test]
fn hostile_meshes_are_errors_not_crashes() {
    let empty = PolyMesh::from_faces(Vec::new(), &[]).unwrap();
    assert_eq!(run(&empty, 8).unwrap_err(), ReconstructError::Empty);
    // A point on no face.
    let cube = catmull_clark(&Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap(), 1).unwrap();
    let mut positions = cube.positions().to_vec();
    positions.push(Vec3::splat(9.0));
    let faces: Vec<Vec<u32>> = (0..cube.face_count() as u32).map(|f| cube.face_vertices(f).collect()).collect();
    if let Ok(loose) = PolyMesh::from_faces(positions, &faces)
        && loose.vertex_count() > cube.vertex_count()
    {
        assert_eq!(run(&loose, 8).unwrap_err(), ReconstructError::LoosePoints(1));
    }
    // A lone quad, and a strip of quads with open borders all round.
    let quad = PolyMesh::from_faces(vec![Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::Y], &[vec![0, 1, 2, 3]]).unwrap();
    assert_eq!(run(&quad, 8).unwrap_err(), ReconstructError::Misfit { count: 1, total: 1 });
    let strip_points: Vec<Vec3> = (0..10).map(|i| Vec3::new((i / 2) as f32, (i % 2) as f32, 0.0)).collect();
    let strip: Vec<Vec<u32>> = (0..4u32).map(|i| vec![2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1]).collect();
    let strip = PolyMesh::from_faces(strip_points, &strip).unwrap();
    assert!(matches!(run(&strip, 8), Err(ReconstructError::Misfit { .. })));
    // Points that are not numbers, and a subdivision that gives up: still an answer, no panic.
    let mut bad = cube.clone();
    bad.map_positions(|v, p| if v % 3 == 0 { Vec3::NAN } else { p });
    let _ = run(&bad, 8);
    let never = |_: &PolyMesh| None;
    assert!(matches!(reconstruct(&cube, 8, &never), Err(ReconstructError::Misfit { .. })));
    // The fit's work is bounded whatever the size.
    assert_eq!(fit_iterations(usize::MAX), MIN_FIT_ITERATIONS);
    assert_eq!(fit_iterations(0), MAX_FIT_ITERATIONS);
}
