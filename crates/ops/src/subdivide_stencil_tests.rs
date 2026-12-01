//! The stencils reproduce `catmull_clark` point for point on closed, open, creased, semi-sharp
//! and mixed meshes, follow a moved cage exactly, and are bounded.

use glam::Vec3;

use super::*;
use crate::primitives::Primitive;

/// The largest distance between the stencils' points and `catmull_clark`'s, after `levels`.
fn worst(m: &PolyMesh, levels: u32) -> f32 {
    let (mesh, s) = stencils(m, levels).unwrap();
    let cpu = catmull_clark(m, levels).unwrap();
    assert_eq!(mesh.vertex_count(), cpu.vertex_count());
    assert_eq!(mesh.face_count(), cpu.face_count());
    assert_eq!(s.len(), cpu.vertex_count());
    assert_eq!(s.cage_points, m.vertex_count());
    let got = apply(&s, m.positions());
    got.iter().zip(cpu.positions()).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max)
}

fn cube() -> PolyMesh {
    Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
}

#[test]
fn stencils_match_the_cpu_subdivision_on_plain_meshes() {
    let shapes = [
        cube(),
        Primitive::Plane { width: 2.0, depth: 2.0, segments: 3 }.build().unwrap(),
        Primitive::Sphere { radius: 1.0, segments: 12, rings: 6 }.build().unwrap(),
        Primitive::Cone { radius: 1.0, height: 2.0, sides: 9, caps: true }.build().unwrap(),
        Primitive::Torus { radius: 1.0, tube: 0.35, segments: 10, sides: 6 }.build().unwrap(),
    ];
    for (i, m) in shapes.iter().enumerate() {
        for levels in 0..=3 {
            let w = worst(m, levels);
            assert!(w < 1e-5, "shape {i} at {levels} levels: {w}");
        }
    }
}

#[test]
fn stencils_match_creases_semi_sharp_edges_and_corners() {
    let c = cube();
    let all: Vec<u32> = (0..c.edge_count() as u32).collect();
    for crease in [10.0, 2.5, 1.0, 0.5, 0.25] {
        let mut m = c.clone();
        m.update_edge_tags(&all, |t| t.crease = crease);
        let w = worst(&m, 3);
        assert!(w < 1e-5, "crease {crease}: {w}");
    }
    // A single creased ring (two creases per vertex), and one crease alone (a dart at each end).
    let top: Vec<u32> = all
        .iter()
        .copied()
        .filter(|e| {
            let (a, b) = c.edge_vertices(*e);
            c.position(a).y > 0.5 && c.position(b).y > 0.5
        })
        .collect();
    let mut ring = c.clone();
    ring.update_edge_tags(&top, |t| t.crease = 1.5);
    assert!(worst(&ring, 3) < 1e-5);
    let mut dart = c.clone();
    dart.update_edge_tags(&top[..1], |t| t.crease = 3.0);
    assert!(worst(&dart, 3) < 1e-5);
}

#[test]
fn the_stencils_of_a_cage_follow_it_when_it_moves() {
    // Built once from the cage's topology, evaluated for moved points: the same as subdividing
    // the moved cage.
    let mut m = Primitive::Sphere { radius: 1.0, segments: 10, rings: 5 }.build().unwrap();
    let all: Vec<u32> = (0..m.edge_count() as u32).step_by(3).collect();
    m.update_edge_tags(&all, |t| t.crease = 0.75);
    let (_, s) = stencils(&m, 2).unwrap();
    let moved: Vec<Vec3> =
        m.positions().iter().enumerate().map(|(i, p)| *p * (1.0 + 0.1 * (i as f32 * 0.7).sin()) + Vec3::Y * (i as f32 * 0.3).cos() * 0.2).collect();
    let mut cage = m.clone();
    cage.set_positions(&moved).unwrap();
    let cpu = catmull_clark(&cage, 2).unwrap();
    let got = apply(&s, &moved);
    let w = got.iter().zip(cpu.positions()).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
    assert!(w < 1e-5, "{w}");
    // Every row's weights add up to one (subdivision reproduces a constant).
    for i in 0..s.len() {
        let sum: f32 = s.row(i).map(|(_, w)| w).sum();
        assert!((sum - 1.0).abs() < 1e-5, "row {i} sums to {sum}");
    }
}

#[test]
fn stencils_are_bounded_like_the_subdivision() {
    let big = Primitive::Cube { size: Vec3::ONE, segments: 8 }.build().unwrap();
    assert!(stencils(&big, 8).is_err());
    // Zero levels is the identity.
    let (mesh, s) = stencils(&cube(), 0).unwrap();
    assert_eq!((mesh.vertex_count(), s.len(), s.indices.len()), (8, 8, 8));
    // Missing cage points count as the origin rather than failing.
    let (_, s) = stencils(&cube(), 1).unwrap();
    assert_eq!(apply(&s, &[]).len(), s.len());
}
