//! The two-level hierarchy against brute force and against the same triangles flattened.

use glam::{Mat4, Quat, Vec3, Vec3A};
use proptest::prelude::*;

use crate::instance::{Affine34, Instance, InstancedBvh, MAX_INSTANCES};
use crate::{Hit, MAX_DEPTH, NO_INSTANCE, Ray, TriAccel, TriangleBvh, hit_triangle};

/// A small closed box made of triangles, from -0.5 to 0.5.
fn cube() -> Vec<[Vec3; 3]> {
    let mut tris = Vec::new();
    for axis in 0..3 {
        for side in [-0.5f32, 0.5] {
            let (u, v) = (Vec3::AXES[(axis + 1) % 3], Vec3::AXES[(axis + 2) % 3]);
            let c = Vec3::AXES[axis] * side;
            let q = [c - u * 0.5 - v * 0.5, c + u * 0.5 - v * 0.5, c + u * 0.5 + v * 0.5, c - u * 0.5 + v * 0.5];
            tris.push([q[0], q[1], q[2]]);
            tris.push([q[0], q[2], q[3]]);
        }
    }
    tris
}

/// Every instance's triangles tested one by one in the instance's space, as the two-level tree
/// must answer.
fn brute(meshes: &[Vec<[Vec3; 3]>], instances: &[Instance], ray: &Ray) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for (k, inst) in instances.iter().enumerate() {
        let local = Ray { origin: inst.to_local.point(ray.origin), dir: inst.to_local.vector(ray.dir), tmin: ray.tmin, tmax: ray.tmax };
        for (i, t) in meshes[inst.mesh as usize].iter().enumerate() {
            let p0 = Vec3A::from(t[0]);
            let acc = TriAccel { p0, e1: Vec3A::from(t[1]) - p0, e2: Vec3A::from(t[2]) - p0 };
            if let Some((t, u, v)) = hit_triangle(&acc, &local, best.map_or(ray.tmax, |h| h.t)) {
                best = Some(Hit { t, u, v, prim: i as u32, inst: k as u32 });
            }
        }
    }
    best
}

fn build(meshes: &[Vec<[Vec3; 3]>], instances: &[Instance]) -> InstancedBvh {
    InstancedBvh::build(meshes.iter().map(|m| TriangleBvh::build(m)).collect(), instances.to_vec())
}

fn v3() -> impl Strategy<Value = Vec3> {
    (-10.0f32..10.0, -10.0f32..10.0, -10.0f32..10.0).prop_map(|(x, y, z)| Vec3::new(x, y, z))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn matches_brute_force(
        placements in prop::collection::vec((v3(), v3(), 0.2f32..3.0, 0u32..2), 1..60),
        rays in prop::collection::vec((v3(), v3()), 1..40),
    ) {
        let blob: Vec<[Vec3; 3]> = (0..20).map(|i| {
            let a = Vec3::new((i as f32 * 1.7).sin(), (i as f32 * 2.3).cos(), (i as f32 * 0.7).sin()) * 0.8;
            [a, a + Vec3::new(0.3, 0.1, 0.0), a + Vec3::new(0.0, 0.2, 0.3)]
        }).collect();
        let meshes = vec![cube(), blob];
        let instances: Vec<Instance> = placements
            .iter()
            .filter_map(|(t, axis, s, mesh)| {
                let rot = Quat::from_axis_angle(axis.normalize_or(Vec3::Y), axis.length());
                Instance::new(*mesh, &Mat4::from_scale_rotation_translation(Vec3::new(*s, s * 0.5 + 0.2, 1.0), rot, *t))
            })
            .collect();
        let two = build(&meshes, &instances);
        for (o, d) in rays {
            if d.length() < 1e-3 { continue; }
            let ray = Ray::new(o, d.normalize());
            let (a, b) = (two.intersect(&ray), brute(&meshes, &instances, &ray));
            prop_assert_eq!(a.map(|h| h.t), b.map(|h| h.t));
            prop_assert_eq!(two.occluded(&ray), b.is_some());
            if let Some(h) = a {
                prop_assert!(h.inst != NO_INSTANCE && (h.inst as usize) < instances.len());
            }
        }
    }
}

#[test]
fn instanced_hits_match_the_flattened_triangles() {
    // 400 rotated, scaled cubes against the same cubes copied into world space.
    let mesh = cube();
    let mut instances = Vec::new();
    let mut flat = Vec::new();
    for k in 0..400 {
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(0.5 + (k % 7) as f32 * 0.1, 0.6, 0.4 + (k % 3) as f32 * 0.2),
            Quat::from_euler(glam::EulerRot::XYZ, k as f32 * 0.37, k as f32 * 0.11, 0.2),
            Vec3::new((k % 20) as f32 * 1.3, (k / 20) as f32 * 1.3, (k % 5) as f32 * 0.3),
        );
        instances.push(Instance::new(0, &m).unwrap());
        flat.extend(mesh.iter().map(|t| t.map(|p| m.transform_point3(p))));
    }
    let two = build(std::slice::from_ref(&mesh), &instances);
    let one = TriangleBvh::build(&flat);
    assert_eq!(two.instanced_triangle_count(), flat.len());
    assert_eq!(two.stored_triangle_count(), mesh.len());
    let (mut hits, mut differ) = (0, 0);
    for i in 0..4000 {
        let o = Vec3::new((i % 63) as f32 * 0.41 - 2.0, (i / 63) as f32 * 0.41 - 2.0, 20.0);
        let ray = Ray::new(o, Vec3::new(0.05, 0.03, -1.0).normalize());
        match (two.intersect(&ray), one.intersect(&ray)) {
            (Some(a), Some(b)) => {
                hits += 1;
                assert!((a.t - b.t).abs() <= 1e-4 * b.t, "{a:?} {b:?}");
                // The same cube and face, unless the ray crosses a shared edge exactly.
                if (a.inst, a.prim) != (b.prim / 12, b.prim % 12) {
                    differ += 1;
                }
            }
            (None, None) => {}
            _ => differ += 1,
        }
    }
    assert!(hits > 1000, "{hits}");
    // Rays grazing an edge may fall either way in floating point.
    assert!(differ <= 4, "{differ} rays disagree");
}

#[test]
fn hostile_transforms_are_refused_and_bad_meshes_left_out() {
    assert!(Instance::new(0, &Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0))).is_none(), "singular");
    assert!(Instance::new(0, &Mat4::from_translation(Vec3::splat(f32::NAN))).is_none(), "not finite");
    assert!(Instance::new(0, &Mat4::from_scale(Vec3::splat(1e-30))).is_none(), "inverse overflows");
    let i = Instance::new(0, &Mat4::from_scale_rotation_translation(Vec3::new(2.0, -1.0, 0.5), Quat::from_rotation_y(0.4), Vec3::X)).unwrap();
    let p = Vec3A::new(0.3, -0.7, 1.1);
    assert!((i.to_local.point(i.to_world.point(p)) - p).length() < 1e-5);
    assert!((i.to_world.to_mat4().transform_point3(p.into()) - Vec3::from(i.to_world.point(p))).length() < 1e-6);
    assert_eq!(Affine34::from_mat4(&Mat4::IDENTITY), Some(Affine34::IDENTITY));
    // An instance of a mesh that does not exist, and one of an empty mesh, are never hit.
    let two = InstancedBvh::build(vec![TriangleBvh::build(&cube()), TriangleBvh::build(&[])], vec![Instance { mesh: 7, ..i }, Instance { mesh: 1, ..i }]);
    assert!(two.is_empty());
    assert!(two.intersect(&Ray::new(Vec3::new(1.0, 0.0, 5.0), -Vec3::Z)).is_none());
    assert!(!two.occluded(&Ray::new(Vec3::new(1.0, 0.0, 5.0), -Vec3::Z)));
    // A NaN ray finds nothing and does not hang.
    let two = build(&[cube()], &[i]);
    assert!(two.intersect(&Ray::new(Vec3::ZERO, Vec3::splat(f32::NAN))).is_none());
    const { assert!(MAX_INSTANCES >= 4_000_000) };
}

#[test]
fn deep_and_coincident_top_trees_stay_bounded() {
    let mesh = cube();
    // 100 000 instances in the same place: no plane separates them, the tree halves by count.
    let same = vec![Instance::new(0, &Mat4::IDENTITY).unwrap(); 100_000];
    let two = build(std::slice::from_ref(&mesh), &same);
    let s = two.tlas.stats();
    assert!(s.max_depth <= 24, "{s:?}");
    let ray = Ray::new(Vec3::new(0.1, 0.2, 5.0), -Vec3::Z);
    assert!((two.intersect(&ray).unwrap().t - 4.5).abs() < 1e-5);
    assert!(two.occluded(&ray));
    // Instances spaced geometrically along a line make the deepest tree the builder allows; a
    // ray along the line still finds the nearest one, as brute force does.
    let line: Vec<Instance> = (0..300).map(|k| Instance::new(0, &Mat4::from_translation(Vec3::new(1.12f32.powi(k), 0.0, 0.0))).unwrap()).collect();
    let two = build(std::slice::from_ref(&mesh), &line);
    assert!(two.tlas.stats().max_depth <= MAX_DEPTH + 1);
    for x in [-5.0f32, 3.3, 100.0, 1e6, 1e14] {
        let ray = Ray::new(Vec3::new(x, 0.1, 0.05), Vec3::X);
        assert_eq!(two.intersect(&ray).map(|h| h.t), brute(std::slice::from_ref(&mesh), &line, &ray).map(|h| h.t), "{x}");
    }
}

/// A timing, not a check: `cargo test --release -p craft-render-bvh -- --ignored --nocapture bench_instanced`.
#[test]
#[ignore = "benchmark"]
fn bench_instanced_against_flattened() {
    let mesh = cube();
    let n = 1_000_000usize;
    let side = (n as f64).cbrt().ceil() as usize;
    let mats: Vec<Mat4> = (0..n)
        .map(|k| {
            let (x, y, z) = (k % side, k / side % side, k / side / side);
            Mat4::from_scale_rotation_translation(Vec3::splat(0.6), Quat::from_rotation_y(k as f32), Vec3::new(x as f32, y as f32, z as f32))
        })
        .collect();
    let t = std::time::Instant::now();
    let instances: Vec<Instance> = mats.iter().filter_map(|m| Instance::new(0, m)).collect();
    let two = build(std::slice::from_ref(&mesh), &instances);
    let build_two = t.elapsed();
    let t = std::time::Instant::now();
    let flat: Vec<[Vec3; 3]> = mats.iter().flat_map(|m| mesh.iter().map(move |t| t.map(|p| m.transform_point3(p)))).collect();
    let one = TriangleBvh::build(&flat);
    let build_one = t.elapsed();
    let bytes_two = two.instances.len() * std::mem::size_of::<Instance>() + two.tlas.nodes.len() * 32 + two.tlas.prim_order.len() * 4;
    let bytes_one = one.tris.len() * std::mem::size_of::<TriAccel>() + one.bvh.nodes.len() * 32 + one.bvh.prim_order.len() * 4;
    let rays = 1_000_000;
    let time = |f: &dyn Fn(&Ray) -> bool| {
        let t = std::time::Instant::now();
        let mut hits = 0;
        for i in 0..rays {
            let o = Vec3::new((i % 1000) as f32 * side as f32 / 1000.0, (i / 1000) as f32 * side as f32 / 1000.0, -5.0);
            hits += usize::from(f(&Ray::new(o, Vec3::new(0.11, 0.07, 1.0).normalize())));
        }
        (rays as f64 / t.elapsed().as_secs_f64() / 1e6, hits)
    };
    let (r2, h2) = time(&|r: &Ray| two.intersect(r).is_some());
    let (r1, h1) = time(&|r: &Ray| one.intersect(r).is_some());
    eprintln!(
        "{n} cubes: instanced {} stored triangles, {:.1} MB, build {:.0} ms, {r2:.2} M rays/s ({h2} hits); flattened {} triangles, {:.1} MB, build {:.0} ms, {r1:.2} M rays/s ({h1} hits)",
        two.stored_triangle_count(),
        bytes_two as f64 / 1e6,
        build_two.as_secs_f64() * 1e3,
        flat.len(),
        bytes_one as f64 / 1e6,
        build_one.as_secs_f64() * 1e3,
    );
}
