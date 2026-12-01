//! GPU subdivision: the CPU reference of both passes matches the CPU subdivision and its normals;
//! the GPU output matches the reference within a tolerance when a GPU is present (CI without one
//! skips those checks); bad cage input is refused.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_ops::subdivide::catmull_clark;
use modelcraft_ops::subdivide_stencil::{Stencils, stencils};

use super::*;

fn table(s: &Stencils) -> StencilTable<'_> {
    StencilTable { offsets: &s.offsets, indices: &s.indices, weights: &s.weights, cage_points: s.cage_points }
}

/// A sphere cage with a few semi-sharp creases, and its points moved off the sphere.
fn creased_cage() -> (PolyMesh, Vec<Vec3>) {
    let mut m = Primitive::Sphere { radius: 1.0, segments: 10, rings: 5 }.build().unwrap();
    let some: Vec<u32> = (0..m.edge_count() as u32).step_by(4).collect();
    m.update_edge_tags(&some, |t| t.crease = 1.5);
    let moved = m.positions().iter().enumerate().map(|(i, p)| *p * (1.0 + 0.15 * (i as f32).sin())).collect();
    (m, moved)
}

#[test]
fn the_reference_matches_the_cpu_subdivision_and_its_normals() {
    let (m, moved) = creased_cage();
    let (refined, s) = stencils(&m, 2).unwrap();
    let adj = adjacency(&refined);
    assert_eq!(adj.vertex_faces_at.len(), refined.vertex_count() + 1);
    assert_eq!(adj.face_corners_at.len(), refined.face_count() + 1);
    let (points, normals) = reference(&table(&s), &adj, &moved);
    let mut cage = m.clone();
    cage.set_positions(&moved).unwrap();
    let cpu = catmull_clark(&cage, 2).unwrap();
    let cpu_normals = cpu.vertex_normals();
    for i in 0..points.len() {
        assert!(points[i].distance(cpu.positions()[i]) < 1e-5, "point {i}");
        assert!(normals[i].dot(cpu_normals[i]) > 0.9999, "normal {i}: {} against {}", normals[i], cpu_normals[i]);
    }
}

#[test]
fn the_gpu_matches_the_reference_when_a_gpu_is_present() {
    let _turn = crate::gpu::test_turn();
    let Some((device, queue, name)) = crate::gpu::headless() else {
        eprintln!("no GPU adapter: the GPU subdivision check is skipped");
        return;
    };
    eprintln!("GPU subdivision checked on {name}");
    let (m, moved) = creased_cage();
    let (refined, s) = stencils(&m, 2).unwrap();
    let gpu = GpuSubdivision::new(&device, &refined, &table(&s)).unwrap();
    assert_eq!(gpu.mesh().vertex_count, refined.vertex_count());
    // Wrong counts and points that are not numbers are refused and leave the buffer alone.
    assert!(!gpu.update(&device, &queue, &moved[1..]));
    let mut bad = moved.clone();
    bad[0] = Vec3::NAN;
    assert!(!gpu.update(&device, &queue, &bad));
    for cage in [m.positions().to_vec(), moved] {
        assert!(gpu.update(&device, &queue, &cage));
        let got = gpu.read_vertices(&device, &queue).unwrap();
        let (points, normals) = reference(&table(&s), &adjacency(&refined), &cage);
        assert_eq!(got.len(), points.len());
        for (i, v) in got.iter().enumerate() {
            assert!(Vec3::from_array(v.pos).distance(points[i]) < 1e-4, "point {i}: {:?} against {}", v.pos, points[i]);
            assert!(Vec3::from_array(v.normal).dot(normals[i]) > 0.999, "normal {i}");
            assert_eq!(v.color, crate::buffers::WHITE, "the rest of the vertex stays as uploaded");
        }
    }
}

#[test]
fn a_table_that_does_not_fit_the_mesh_is_refused() {
    let _turn = crate::gpu::test_turn();
    let Some((device, _, _)) = crate::gpu::headless() else { return };
    let (m, _) = creased_cage();
    let (refined, _) = stencils(&m, 2).unwrap();
    let (_, fewer) = stencils(&m, 1).unwrap();
    assert!(GpuSubdivision::new(&device, &refined, &table(&fewer)).is_err());
}
