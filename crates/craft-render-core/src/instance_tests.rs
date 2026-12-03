//! Instanced geometry renders what the same clones copied one by one render.

use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::integrator::IntegratorSettings;
use crate::material::Material;
use crate::render::{Film, RenderSettings, mean_rgb, relative_mse, render_image};
use crate::restir::{RestirMode, RestirSettings};
use crate::scene::{MeshHandle, SceneBuilder, SceneError};
use crate::scenes::clone_field;
use crate::shapes::{cuboid, uv_sphere};

fn render(scene: crate::Scene, integrator: IntegratorSettings) -> Film {
    let previous = Some(crate::Camera { eye: scene.camera.eye + Vec3::new(0.2, 0.0, 0.0), ..scene.camera });
    let settings = RenderSettings { width: 40, height: 30, integrator, seed: 3, previous_camera: previous, ..RenderSettings::default() };
    render_image(Arc::new(scene), settings, 16).unwrap()
}

fn compare(name: &str, a: &Film, b: &Film) {
    // The same samples on the same surfaces: only floating-point rounding (the instance's ray is
    // moved into the mesh's space) separates them, which can send a rare path another way.
    let err = relative_mse(&a.mean(), &b.mean());
    let (ma, mb) = (mean_rgb(&a.mean()), mean_rgb(&b.mean()));
    eprintln!("{name}: relative MSE {err:.2e}, means {ma:?} {mb:?}");
    assert!(err < 2e-3, "{name}: relative MSE {err}");
    for k in 0..3 {
        assert!((ma[k] - mb[k]).abs() < 0.01 * mb[k] + 1e-4, "{name}: {ma:?} against {mb:?}");
    }
    let n = a.depth.len() as f64 * f64::from(a.samples);
    let motion = a.motion.iter().zip(&b.motion).map(|(p, q)| f64::from((p[0] - q[0]).abs() + (p[1] - q[1]).abs())).sum::<f64>() / n;
    let normal = a.normal.iter().zip(&b.normal).map(|(p, q)| (0..3).map(|k| f64::from((p[k] - q[k]).abs())).sum::<f64>()).sum::<f64>() / n;
    let albedo = a.albedo.iter().zip(&b.albedo).map(|(p, q)| (0..3).map(|k| f64::from((p[k] - q[k]).abs())).sum::<f64>()).sum::<f64>() / n;
    assert!(motion < 2e-2 && normal < 1e-2 && albedo < 1e-2, "{name}: motion {motion}, normal {normal}, albedo {albedo}");
}

#[test]
fn instanced_clones_render_like_copies() {
    let (inst, flat) = (clone_field(200, true).unwrap(), clone_field(200, false).unwrap());
    // Two shared meshes and the glowing clones (stored flat, they are lights).
    assert_eq!(inst.triangle_count(), flat.triangle_count());
    assert!(inst.stored_triangle_count() < flat.triangle_count() / 20, "{} stored", inst.stored_triangle_count());
    assert_eq!(inst.instance_count(), 198);
    assert_eq!(inst.lights.emissive.len(), flat.lights.emissive.len());
    assert!(!inst.lights.emissive.is_empty());
    assert!((inst.bounds.min - flat.bounds.min).length() < 1e-3 && (inst.bounds.max - flat.bounds.max).length() < 1e-3);
    assert!(inst.has_cutouts);
    let motion = flat.object_motion.clone();
    assert_eq!(inst.object_motion, motion, "every clone keeps its own object and motion");
    let (a, b) = (render(inst, IntegratorSettings::default()), render(flat, IntegratorSettings::default()));
    assert!(b.motion.iter().any(|m| m[0].abs() > 0.5), "something moves on screen");
    compare("clone field", &a, &b);
}

#[test]
fn instanced_clones_render_like_copies_with_resampled_light_and_wide_trees() {
    let restir = IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..IntegratorSettings::default() };
    let (a, b) = (render(clone_field(60, true).unwrap(), restir), render(clone_field(60, false).unwrap(), restir));
    compare("resampled", &a, &b);
    let (mut inst, mut flat) = (clone_field(60, true).unwrap(), clone_field(60, false).unwrap());
    inst.enable_wide_bvh();
    flat.enable_wide_bvh();
    compare("wide", &render(inst, IntegratorSettings::default()), &render(flat, IntegratorSettings::default()));
}

#[test]
fn instance_hits_carry_their_object_and_material() {
    let mut b = SceneBuilder::new();
    let red = b.add_material(Material::diffuse(Vec3::X)).unwrap();
    let blue = b.add_material(Material::diffuse(Vec3::Z)).unwrap();
    let cube = b.add_shared_mesh(&cuboid(Vec3::splat(-0.5), Vec3::splat(0.5))).unwrap();
    let first = b.add_mesh(&uv_sphere(Vec3::new(0.0, 0.0, -10.0), 0.5, 8, 4), Mat4::IDENTITY, red).unwrap();
    let a = b.add_instance(cube, Mat4::from_translation(Vec3::new(-2.0, 0.0, 0.0)), red).unwrap();
    let c = b.add_instance(cube, Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0)) * Mat4::from_scale(Vec3::splat(2.0)), blue).unwrap();
    assert_eq!((first, a, c), (0, 1, 2));
    // Hostile placements show nothing but still number their object.
    assert_eq!(b.add_instance(cube, Mat4::from_scale(Vec3::ZERO), red).unwrap(), 3);
    assert_eq!(b.add_instance(cube, Mat4::from_translation(Vec3::NAN), red).unwrap(), 4);
    assert_eq!(b.add_instance(MeshHandle(9), Mat4::IDENTITY, red), Err(SceneError::NoSuchMesh(9)));
    let mut bad = cuboid(Vec3::ZERO, Vec3::ONE);
    bad.indices[3][1] = 99;
    assert_eq!(b.add_shared_mesh(&bad), Err(SceneError::BadIndex(99)));
    assert_eq!(b.instance_count(), 2);
    assert_eq!(b.triangle_count(), uv_sphere(Vec3::ZERO, 0.5, 8, 4).triangle_count() + 24);
    let scene = b.build();
    let ray = crate::bvh::Ray::new(Vec3::new(2.0, 0.3, 10.0), -Vec3::Z);
    let hit = scene.intersect(&ray, 0.5).unwrap();
    assert!(hit.is_instanced());
    assert!((hit.t - 9.0).abs() < 1e-4, "{hit:?}");
    assert_eq!(scene.object_of(&hit), Some(2));
    let sf = scene.surface(&hit, &ray).unwrap();
    assert_eq!(sf.material, blue);
    assert!((sf.p - glam::Vec3A::new(2.0, 0.3, 1.0)).length() < 1e-4 && sf.ng.z > 0.999 && sf.front, "{sf:?}");
    assert!(scene.emitted(&hit, true).is_none());
    assert!(scene.occluded(glam::Vec3A::new(-2.0, 0.0, 5.0), glam::Vec3A::Z, -glam::Vec3A::Z, 10.0));
    // The scene's own sphere behind is still found when no instance is in the way.
    let behind = scene.intersect(&crate::bvh::Ray::new(Vec3::new(0.0, 0.0, 10.0), -Vec3::Z), 0.5).unwrap();
    assert!(!behind.is_instanced() && scene.object_of(&behind) == Some(0));
}

/// 100 000 clones build and render with a small fraction of the copies' memory; the numbers
/// are printed (`cargo test --release -p craft-render-core instanced_scale -- --nocapture`).
#[test]
fn instanced_scale_hundred_thousand_clones() {
    let t = std::time::Instant::now();
    let inst = clone_field(100_000, true).unwrap();
    let build = t.elapsed();
    assert_eq!(inst.triangle_count(), clone_field_triangles(100_000));
    let stored = inst.stored_triangle_count();
    // Stored: the floor, each shared mesh once, and the clones that glow, which are copied into
    // the world so their light can be sampled per triangle (one clone in 97 here).
    let (sphere, cube) = (uv_sphere(Vec3::ZERO, 0.5, 16, 8).triangle_count(), cuboid(Vec3::ZERO, Vec3::ONE).triangle_count());
    let glowing: usize = (0..100_000).filter(|k| k % 97 == 50).map(|k| if (k / 3) % 2 == 0 { sphere } else { cube }).sum();
    assert!(stored >= 2 + glowing && stored <= 2 + sphere + cube + glowing, "{stored}: the floor, the two shared meshes and the {glowing} glowing copies");
    assert!(stored * 50 < inst.triangle_count(), "{stored} of {}", inst.triangle_count());
    let bytes = instanced_bytes(&inst);
    let film = render_image(Arc::new(inst), RenderSettings { width: 32, height: 24, ..RenderSettings::default() }, 2).unwrap();
    assert!(mean_rgb(&film.mean())[0] > 0.01);
    eprintln!("100 000 clones: {stored} stored triangles, {:.1} MB of geometry and trees, built in {:.0} ms", bytes as f64 / 1e6, build.as_secs_f64() * 1e3);
}

fn clone_field_triangles(count: usize) -> usize {
    let (sphere, cube) = (uv_sphere(Vec3::ZERO, 0.5, 16, 8).triangle_count(), cuboid(Vec3::ZERO, Vec3::ONE).triangle_count());
    2 + (0..count).map(|k| if (k / 3) % 2 == 0 { sphere } else { cube }).sum::<usize>()
}

/// Bytes of triangles, attributes and trees a scene holds (indicative).
pub(crate) fn instanced_bytes(s: &crate::Scene) -> usize {
    let per_tri = 36 + 36 + 24 + 4 + 4;
    let tree = |t: &crate::bvh::TriangleBvh| t.tris.len() * std::mem::size_of::<crate::bvh::TriAccel>() + t.bvh.nodes.len() * 32 + t.bvh.prim_order.len() * 4;
    s.positions.len() * per_tri
        + tree(&s.accel)
        + s.shared.iter().map(|m| m.positions.len() * per_tri).sum::<usize>()
        + s.instanced.meshes.iter().map(tree).sum::<usize>()
        + s.instanced.instances.len() * (std::mem::size_of::<crate::bvh::instance::Instance>() + 8)
        + s.instanced.tlas.nodes.len() * 32
        + s.instanced.tlas.prim_order.len() * 4
}

/// Copies against instances for a clone field: build time, memory and trace speed
/// (`cargo test --release -p craft-render-core bench_clone_field -- --ignored --nocapture`).
#[test]
#[ignore = "benchmark"]
fn bench_clone_field_flattened_against_instanced() {
    for count in [100_000usize, 1_000_000] {
        for instanced in [false, true] {
            let t = std::time::Instant::now();
            let scene = match clone_field(count, instanced) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{count} clones, instanced {instanced}: {e}");
                    continue;
                }
            };
            let build = t.elapsed();
            let (tris, stored, bytes) = (scene.triangle_count(), scene.stored_triangle_count(), instanced_bytes(&scene));
            let settings = RenderSettings {
                width: 160,
                height: 120,
                integrator: IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() },
                ..RenderSettings::default()
            };
            let t = std::time::Instant::now();
            let samples = 8;
            render_image(Arc::new(scene), settings, samples).unwrap();
            let paths = f64::from(160 * 120 * samples) / t.elapsed().as_secs_f64() / 1e6;
            eprintln!(
                "{count} clones, instanced {instanced}: {tris} triangles shown, {stored} stored, {:.1} MB, build {:.0} ms, {paths:.2} M paths/s (depth 1, all threads)",
                bytes as f64 / 1e6,
                build.as_secs_f64() * 1e3
            );
        }
    }
}
