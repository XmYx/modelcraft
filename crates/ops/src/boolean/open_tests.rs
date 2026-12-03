use glam::Vec3;

use super::*;
use crate::boolean::{Limits, to_tris, volume};
use crate::primitives::Primitive;

fn moved(mut m: PolyMesh, at: Vec3) -> PolyMesh {
    m.map_positions(|_, v| v + at);
    m
}

fn cube(size: f32, at: Vec3) -> PolyMesh {
    moved(Primitive::Cube { size: Vec3::splat(size), segments: 1 }.build().unwrap(), at)
}

fn ball(r: f32, at: Vec3) -> PolyMesh {
    moved(Primitive::Sphere { radius: r, segments: 24, rings: 12 }.build().unwrap(), at)
}

/// A flat sheet facing +Y at height `y`.
fn sheet(width: f32, y: f32) -> PolyMesh {
    let m = moved(Primitive::Plane { width, depth: width, segments: 2 }.build().unwrap(), Vec3::new(0.0, y, 0.0));
    assert!(m.face_normal(0).y > 0.9, "the plane faces up");
    m
}

/// Two meshes as one.
fn join(a: &PolyMesh, b: &PolyMesh) -> PolyMesh {
    let mut pos = a.positions().to_vec();
    let mut polys = a.to_polygons();
    let n = pos.len() as u32;
    pos.extend_from_slice(b.positions());
    for mut p in b.to_polygons() {
        for v in &mut p.verts {
            *v += n;
        }
        polys.push(p);
    }
    PolyMesh::build(pos, polys).unwrap().0
}

fn vol(m: &PolyMesh) -> f64 {
    volume(&to_tris(m))
}

fn closed(m: &PolyMesh) -> bool {
    (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
}

/// Number of separate pieces (connected through shared vertices).
fn shells(m: &PolyMesh) -> usize {
    let mut parent: Vec<usize> = (0..m.vertex_count()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for f in 0..m.face_count() as u32 {
        let vs: Vec<u32> = m.face_vertices(f).collect();
        for w in vs.windows(2) {
            let (a, b) = (find(&mut parent, w[0] as usize), find(&mut parent, w[1] as usize));
            parent[a] = b;
        }
    }
    let mut roots: Vec<usize> = (0..m.face_count() as u32).filter_map(|f| m.face_vertices(f).next()).map(|v| find(&mut parent, v as usize)).collect();
    roots.sort_unstable();
    roots.dedup();
    roots.len()
}

fn lim() -> Limits {
    Limits::interactive()
}

#[test]
fn selected_shell_unions_subtracts_and_intersects_the_rest() {
    let a = cube(2.0, Vec3::ZERO);
    let b = cube(2.0, Vec3::new(1.0, 0.5, 0.25));
    let m = join(&a, &b);
    let sel: Vec<u32> = (a.face_count() as u32..m.face_count() as u32).collect();
    let overlap = 1.0 * 1.5 * 1.75;
    for (op, want) in [(CutOp::Union, 16.0 - overlap), (CutOp::Difference, 8.0 - overlap), (CutOp::Intersect, overlap)] {
        let r = boolean_faces(&m, &sel, op, true, &lim()).unwrap();
        r.mesh.validate().unwrap();
        assert!(closed(&r.mesh), "{op:?}");
        assert!((vol(&r.mesh) - want).abs() < 1e-3, "{op:?}: {} against {want}", vol(&r.mesh));
        let edges = r.cut_edge_ids();
        assert!(edges.len() >= 6, "{op:?}: the intersection edges are known ({})", edges.len());
        for e in edges {
            let (p, q) = r.mesh.edge_vertices(e);
            // Every cut edge lies on a face of both boxes.
            for v in [p, q] {
                let x = r.mesh.position(v);
                let on_a = x.abs().max_element() > 0.999;
                let on_b = (x - Vec3::new(1.0, 0.5, 0.25)).abs().max_element() > 0.999;
                assert!(on_a && on_b, "{op:?}: {x}");
            }
        }
    }
}

/// A unit cube with its top inset and pushed down through the bottom: a well that comes out
/// below. Its faces face into the well, so they stand for the material around it.
fn cube_with_well() -> (PolyMesh, Vec<u32>) {
    let c = cube(1.0, Vec3::ZERO);
    let top = (0..c.face_count() as u32).find(|f| c.face_normal(*f).y > 0.9).unwrap();
    let inset = crate::edit::inset_faces(&c, &[top], 0.5).unwrap();
    let well = crate::edit::extrude_faces(&inset, &[top], -1.5).unwrap();
    let sel: Vec<u32> =
        (0..well.face_count() as u32).filter(|f| well.face_vertices(*f).all(|v| well.position(v).x.abs() < 0.26 && well.position(v).z.abs() < 0.26)).collect();
    assert_eq!(sel.len(), 5, "four walls and the floor");
    assert!(closed(&well));
    (well, sel)
}

#[test]
fn an_extruded_region_through_the_mesh_cuts_the_rest() {
    let (m, sel) = cube_with_well();
    // Intersect keeps the material around the well: a cube with a square hole through it.
    let r = boolean_faces(&m, &sel, CutOp::Intersect, true, &lim()).unwrap();
    r.mesh.validate().unwrap();
    assert!(closed(&r.mesh));
    assert!((vol(&r.mesh) - 0.75).abs() < 1e-3, "{}", vol(&r.mesh));
    let cut = r.cut_edge_ids();
    assert!(cut.len() >= 4, "the square where the well leaves the bottom");
    for e in cut {
        let (p, q) = r.mesh.edge_vertices(e);
        for x in [r.mesh.position(p), r.mesh.position(q)] {
            assert!((x.y + 0.5).abs() < 1e-4 && (x.x.abs() - 0.25).abs().min((x.z.abs() - 0.25).abs()) < 1e-4, "{x}");
        }
    }
    assert!(r.mesh.positions().iter().all(|p| p.y > -0.5 - 1e-4), "nothing below the bottom");
    // A union with faces that face into the well would be everything but the part of the well
    // below the cube, inside out: refused.
    let e = boolean_faces(&m, &sel, CutOp::Union, true, &lim()).unwrap_err();
    assert!(e.to_string().contains("inside out"), "{e}");
    // Difference would leave the top open: refused, nothing half-made.
    let e = boolean_faces(&m, &sel, CutOp::Difference, true, &lim()).unwrap_err();
    assert!(e.to_string().contains("holes"), "{e}");
}

#[test]
fn a_plane_slices_a_sphere_into_two_closed_parts_with_caps_and_two_open_parts_without() {
    let s = ball(1.0, Vec3::ZERO);
    let p = sheet(4.0, 0.1);
    let full = vol(&s);
    let r = combine_open(&s, &p, CutOp::Slice, true, &lim()).unwrap();
    r.mesh.validate().unwrap();
    assert!(closed(&r.mesh));
    assert_eq!(shells(&r.mesh), 2);
    assert!((vol(&r.mesh) - full).abs() < 1e-3 * full, "the two halves make the ball: {} against {full}", vol(&r.mesh));
    assert!(!r.cut_edge_ids().is_empty());
    let open = combine_open(&s, &p, CutOp::Slice, false, &lim()).unwrap();
    open.mesh.validate().unwrap();
    assert_eq!(shells(&open.mesh), 2);
    assert!(!closed(&open.mesh));
    // No cap: every point of the open result is on the sphere.
    assert!(open.mesh.positions().iter().all(|q| (q.length() - 1.0).abs() < 0.05));
    let rim = (0..open.mesh.edge_count() as u32).filter(|e| open.mesh.is_boundary_edge(*e)).count();
    assert_eq!(rim, open.cut_edge_ids().len(), "the open edges are exactly the cut");
}

#[test]
fn an_open_sheet_difference_removes_the_side_its_normals_point_to() {
    let c = cube(2.0, Vec3::ZERO);
    let p = sheet(4.0, 0.3);
    let d = combine_open(&c, &p, CutOp::Difference, true, &lim()).unwrap();
    assert!(closed(&d.mesh));
    assert!((vol(&d.mesh) - 2.0 * 2.0 * 1.3).abs() < 1e-3, "{}", vol(&d.mesh));
    assert!(d.mesh.positions().iter().all(|q| q.y < 0.3 + 1e-4));
    let i = combine_open(&c, &p, CutOp::Intersect, true, &lim()).unwrap();
    assert!((vol(&i.mesh) - 2.0 * 2.0 * 0.7).abs() < 1e-3, "{}", vol(&i.mesh));
    // A union with a sheet has no meaning: refused.
    assert!(combine_open(&c, &p, CutOp::Union, true, &lim()).is_err());
}

#[test]
fn a_sheet_that_does_not_cross_is_refused_saying_which() {
    let c = cube(2.0, Vec3::ZERO);
    // Half in, half out: its edge at x = 0.5 is inside the cube.
    let half = moved(sheet(4.0, 0.0), Vec3::new(2.5, 0.0, 0.0));
    let e = combine_open(&c, &half, CutOp::Difference, true, &lim()).unwrap_err().to_string();
    assert!(e.contains("open edge of the cutter ends inside the target"), "{e}");
    // Wholly inside: it touches nothing.
    let e = combine_open(&c, &sheet(1.0, 0.0), CutOp::Difference, true, &lim()).unwrap_err().to_string();
    assert!(e.contains("does not cross"), "{e}");
    let e = combine_open(&c, &sheet(4.0, 5.0), CutOp::Slice, true, &lim()).unwrap_err().to_string();
    assert!(e.contains("the cutter does not cross the target"), "{e}");
}

#[test]
fn an_open_target_keeps_its_open_edges_and_gets_a_hole() {
    let p = sheet(4.0, 0.0);
    let b = ball(1.0, Vec3::ZERO);
    let d = combine_open(&p, &b, CutOp::Difference, true, &lim()).unwrap();
    d.mesh.validate().unwrap();
    assert!(d.mesh.positions().iter().all(|q| q.y.abs() < 1e-5), "only the sheet, trimmed");
    let border = (0..d.mesh.edge_count() as u32).filter(|e| d.mesh.is_boundary_edge(*e)).count();
    assert!(border > 8 + 20, "the sheet's own edges and the hole's: {border}");
    let i = combine_open(&p, &b, CutOp::Intersect, true, &lim()).unwrap();
    assert!(i.mesh.positions().iter().all(|q| q.length() < 1.0 + 1e-4), "the disc inside the ball");
    assert!(combine_open(&p, &b, CutOp::Union, true, &lim()).is_err());
}

#[test]
fn a_cutter_acts_on_the_selected_faces_only() {
    let c = cube(2.0, Vec3::ZERO);
    let top = (0..c.face_count() as u32).find(|f| c.face_normal(*f).y > 0.9).unwrap();
    let b = ball(0.5, Vec3::new(0.0, 1.0, 0.0));
    let r = boolean_faces_with(&c, &[top], &b, CutOp::Difference, true, &lim()).unwrap();
    r.mesh.validate().unwrap();
    assert!(closed(&r.mesh));
    let dent = 8.0 - vol(&r.mesh);
    assert!(dent > 0.2 && dent < 0.27, "half a ball taken out: {dent}");
    assert!(!r.cut_edge_ids().is_empty());
    // A cutter across the selection's border cannot be capped.
    let big = ball(1.3, Vec3::new(0.0, 1.0, 0.0));
    assert!(boolean_faces_with(&c, &[top], &big, CutOp::Difference, true, &lim()).is_err());
}

#[test]
fn hostile_input_is_refused_without_panicking() {
    let c = cube(2.0, Vec3::ZERO);
    let s = ball(1.0, Vec3::ZERO);
    let all: Vec<u32> = (0..c.face_count() as u32).collect();
    assert!(boolean_faces(&c, &[], CutOp::Union, true, &lim()).is_err(), "empty selection");
    assert!(boolean_faces(&c, &[99], CutOp::Union, true, &lim()).is_err(), "face out of range");
    assert!(boolean_faces(&c, &all, CutOp::Union, true, &lim()).is_err(), "nothing left to act on");
    assert!(boolean_faces_with(&c, &[], &s, CutOp::Union, true, &lim()).is_err());
    // A selected face that crosses nothing.
    assert!(boolean_faces(&c, &[0], CutOp::Difference, true, &lim()).is_err());
    // Not-a-number positions.
    let mut nan = sheet(4.0, 0.0);
    nan.map_positions(|i, v| if i == 0 { Vec3::NAN } else { v });
    if let Ok(r) = combine_open(&c, &nan, CutOp::Slice, true, &lim()) {
        r.mesh.validate().unwrap();
        assert!(r.mesh.positions().iter().all(|p| p.is_finite()));
    }
    // A sheet with no area.
    let mut flat = sheet(4.0, 0.0);
    flat.map_positions(|_, v| Vec3::new(v.x, 0.0, 0.0));
    assert!(combine_open(&c, &flat, CutOp::Slice, true, &lim()).is_err());
    let mut point = sheet(4.0, 0.0);
    point.map_positions(|_, _| Vec3::ZERO);
    assert!(combine_open(&c, &point, CutOp::Difference, false, &lim()).is_err());
    // Larger than the limits: an error, not a long wait.
    let fine = Primitive::Sphere { radius: 1.0, segments: 64, rings: 32 }.build().unwrap();
    let tight = Limits { max_triangles: 1000, ..Limits::interactive() };
    let e = combine_open(&fine, &sheet(4.0, 0.0), CutOp::Slice, true, &tight).unwrap_err();
    assert!(matches!(e, OpError::TooLarge(_)), "{e}");
    // Huge coordinates.
    let far = moved(sheet(4.0, 0.0), Vec3::splat(1e30));
    assert!(combine_open(&c, &far, CutOp::Slice, true, &lim()).is_err());
}
