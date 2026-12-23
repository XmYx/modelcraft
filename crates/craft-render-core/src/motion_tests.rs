//! Motion blur: moving and deforming triangles traced at each sample's moment of the shutter.

use std::sync::Arc;

use glam::{Mat4, Vec3};

use crate::camera::Camera;
use crate::material::Material;
use crate::render::{Film, RenderSettings, relative_mse, render_image};
use crate::scene::{MeshKey, ObjectVisibility, Scene, SceneBuilder};
use crate::shapes::{MeshData, quad, uv_sphere};

const SIZE: u32 = 32;

/// A white sphere over a grey floor under a uniform sky, seen from the front; `place` adds the sphere.
fn stage(place: impl FnOnce(&mut SceneBuilder, &MeshData, u32)) -> Scene {
    let mut b = SceneBuilder::new();
    let white = b.add_material(Material::diffuse(Vec3::splat(0.8))).unwrap();
    let grey = b.add_material(Material::diffuse(Vec3::splat(0.3))).unwrap();
    b.add_mesh(&quad(Vec3::new(-4.0, -0.5, -4.0), Vec3::Z * 8.0, Vec3::X * 8.0), Mat4::IDENTITY, grey).unwrap();
    place(&mut b, &uv_sphere(Vec3::ZERO, 0.45, 24, 12), white);
    b.set_environment(Vec3::splat(1.0));
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.3, 4.0), target: Vec3::ZERO, fov_y: 40f32.to_radians(), ..Camera::default() });
    b.build()
}

fn at(x: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, 0.0, 0.0))
}

fn image(scene: Scene, seed: u32, spp: u32) -> Vec<[f32; 3]> {
    let settings = RenderSettings { width: SIZE, height: SIZE, seed, ..RenderSettings::default() };
    let film: Film = render_image(Arc::new(scene), settings, spp).unwrap();
    film.mean()
}

#[test]
fn a_moving_sphere_blurs_into_the_average_of_its_positions() {
    // The sphere slides from x = -0.8 to x = 0.8 while the shutter is open.
    let blurred = || {
        stage(|b, m, mat| {
            b.add_moving_mesh(m, &[MeshKey { transform: at(-0.8), mesh: None }, MeshKey { transform: at(0.8), mesh: None }], mat).unwrap();
        })
    };
    let spp = 256;
    let a = image(blurred(), 1, spp);
    let b = image(blurred(), 2, spp);
    // The reference: the still sphere at 32 evenly spread moments, averaged.
    let steps = 32;
    let mut reference = vec![[0.0f32; 3]; (SIZE * SIZE) as usize];
    for i in 0..steps {
        let x = -0.8 + 1.6 * (i as f32 + 0.5) / steps as f32;
        let still = image(
            stage(|b, m, mat| {
                b.add_mesh(m, at(x), mat).unwrap();
            }),
            10 + i,
            spp / 8,
        );
        for (r, s) in reference.iter_mut().zip(still) {
            for k in 0..3 {
                r[k] += s[k] / steps as f32;
            }
        }
    }
    let noise = relative_mse(&a, &b);
    let error = relative_mse(&a, &reference);
    assert!(error < 1.5 * noise + 1e-4, "blurred against the average: {error}, two seeds: {noise}");
    // And it is not the still sphere at the middle: that differs far more.
    let middle = image(
        stage(|b, m, mat| {
            b.add_mesh(m, at(0.0), mat).unwrap();
        }),
        3,
        spp,
    );
    assert!(relative_mse(&middle, &reference) > 10.0 * noise, "the blur is visible");
}

#[test]
fn a_deforming_mesh_blurs_by_its_sliding_vertices_and_a_changed_one_stays_still() {
    // A quad facing the camera whose right edge slides out from x = 0 to x = 1: a ray at x = 0.75
    // sees it for the last quarter of the shutter.
    let narrow = quad(Vec3::new(-1.0, -0.5, 0.0), Vec3::X, Vec3::Y);
    let mut wide = narrow.clone();
    for p in &mut wide.positions {
        if p.x > -0.5 {
            p.x += 1.0;
        }
    }
    let mut b = SceneBuilder::new();
    let m = b.add_material(Material::diffuse(Vec3::ONE)).unwrap();
    b.add_moving_mesh(&narrow, &[MeshKey { transform: Mat4::IDENTITY, mesh: Some(&narrow) }, MeshKey { transform: Mat4::IDENTITY, mesh: Some(&wide) }], m)
        .unwrap();
    let scene = b.build();
    let motion = scene.motion.as_ref().unwrap();
    assert_eq!(motion.tris.len(), 2);
    let ray = craft_render_bvh::Ray::new(Vec3::new(0.25, 0.25, 3.0), -Vec3::Z);
    let n = 2000;
    let seen = (0..n).filter(|i| scene.intersect(&ray, (*i as f32 + 0.5) / n as f32).is_some()).count();
    // The edge passes x = 0.25 a quarter of the way through: the ray sees the quad 3/4 of the time
    // (the two triangles always make up the whole quad, whatever the diagonal).
    assert!((seen as f32 / n as f32 - 0.75).abs() < 0.01, "{seen} of {n}");
    // The surface at a moving hit is where the triangle is then.
    let h = scene.intersect(&ray, 0.9).unwrap();
    let sf = scene.surface_at(&h, &ray, 0.9).unwrap();
    assert!((sf.p - glam::Vec3A::new(0.25, 0.25, 0.0)).length() < 1e-4);
    assert!(scene.occluded_at(glam::Vec3A::new(0.25, 0.25, 3.0), glam::Vec3A::Z, -glam::Vec3A::Z, 10.0, 0.9));
    assert!(!scene.occluded_at(glam::Vec3A::new(0.25, 0.25, 3.0), glam::Vec3A::Z, -glam::Vec3A::Z, 10.0, 0.1));

    // A shape with other triangles cannot be interpolated: that key keeps the mesh's own shape,
    // so nothing moves and the mesh is added still.
    let other = uv_sphere(Vec3::ZERO, 1.0, 8, 4);
    let mut b = SceneBuilder::new();
    b.add_moving_mesh(&narrow, &[MeshKey { transform: Mat4::IDENTITY, mesh: None }, MeshKey { transform: Mat4::IDENTITY, mesh: Some(&other) }], m).unwrap();
    let scene = b.build();
    assert!(scene.motion.is_none() && scene.triangle_count() == 2 && !scene.has_motion());
}

#[test]
fn static_scenes_trace_as_before_and_hostile_keys_are_harmless() {
    // A still mesh added as moving makes no motion; the same scene renders bit for bit alike.
    let plain = stage(|b, m, mat| {
        b.add_mesh(m, at(0.2), mat).unwrap();
    });
    let keyed = stage(|b, m, mat| {
        b.add_moving_mesh(m, &[MeshKey { transform: at(0.2), mesh: None }; 3], mat).unwrap();
    });
    assert!(keyed.motion.is_none());
    assert_eq!(image(plain, 4, 4), image(keyed, 4, 4));
    // Keys that are not numbers, one key, and more keys than allowed.
    let mut b = SceneBuilder::new();
    let mesh = uv_sphere(Vec3::ZERO, 1.0, 8, 4);
    b.add_moving_mesh(&mesh, &[MeshKey { transform: Mat4::from_cols_array(&[f32::NAN; 16]), mesh: None }, MeshKey { transform: at(1.0), mesh: None }], 0)
        .unwrap();
    b.add_moving_mesh(&mesh, &[MeshKey { transform: at(1.0), mesh: None }], 0).unwrap();
    let many: Vec<MeshKey<'_>> = (0..40).map(|i| MeshKey { transform: at(i as f32 * 0.1), mesh: None }).collect();
    b.add_moving_mesh(&mesh, &many, 0).unwrap();
    b.add_moving_mesh(&mesh, &[], 0).unwrap();
    let scene = b.build();
    let motion = scene.motion.as_ref().unwrap();
    assert_eq!(motion.bvh.keys, craft_render_bvh::motion::MAX_KEYS);
    assert_eq!(motion.tris.len(), mesh.triangle_count() * 2);
    let film = render_image(Arc::new(scene), RenderSettings { width: 8, height: 8, ..RenderSettings::default() }, 2).unwrap();
    assert!(film.mean().iter().flatten().all(|v| v.is_finite()));
}

#[test]
fn a_moving_object_that_casts_no_shadow_blocks_no_shadow_ray() {
    // A card sliding sideways while the shutter is open, always over the point below it.
    let card = quad(Vec3::new(-1.0, -1.0, 0.0), Vec3::X * 2.0, Vec3::Y * 2.0);
    let keys = [MeshKey { transform: at(-0.2), mesh: None }, MeshKey { transform: at(0.2), mesh: None }];
    let build = |shadows: bool| {
        let mut b = SceneBuilder::new();
        let m = b.add_material(Material::diffuse(Vec3::ONE)).unwrap();
        let o = b.add_moving_mesh(&card, &keys, m).unwrap();
        b.set_object_visibility(o, ObjectVisibility { shadows, ..ObjectVisibility::default() });
        b.build()
    };
    let (p, ng, dir) = (glam::Vec3A::new(0.0, 0.0, 3.0), glam::Vec3A::Z, -glam::Vec3A::Z);
    let casts = build(true);
    assert!(casts.motion.is_some() && !casts.has_shadow_skips);
    let skips = build(false);
    assert!(skips.motion.is_some() && skips.has_shadow_skips);
    // The card's triangles are only in the moving tree, so this is the moving path's skip.
    assert!(skips.accel.intersect(&craft_render_bvh::Ray::new(Vec3::new(0.0, 0.0, 3.0), -Vec3::Z)).is_none());
    for i in 0..8 {
        let time = (i as f32 + 0.5) / 8.0;
        assert!(casts.occluded_at(p, ng, dir, 10.0, time), "the card casts a shadow at {time}");
        assert!(!skips.occluded_at(p, ng, dir, 10.0, time), "the card casts no shadow at {time}");
        assert!(!skips.occluded_from_point_at(p, dir, 10.0, time));
        // Camera and other rays still hit it.
        assert!(skips.intersect(&craft_render_bvh::Ray::new(Vec3::new(0.0, 0.0, 3.0), -Vec3::Z), time).is_some());
    }
}

#[test]
fn a_moving_camera_blurs_a_still_scene() {
    let mut b = SceneBuilder::new();
    let m = b.add_material(Material::diffuse(Vec3::splat(0.3))).unwrap();
    b.add_mesh(&uv_sphere(Vec3::ZERO, 0.4, 16, 8), Mat4::IDENTITY, m).unwrap();
    b.set_environment(Vec3::ONE);
    let cam = Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, ..Camera::default() };
    b.set_camera(cam);
    let still = b.clone().build();
    b.set_shutter_cameras(
        Camera { eye: Vec3::new(-0.6, 0.0, 4.0), target: Vec3::new(-0.6, 0.0, 0.0), ..cam },
        Camera { eye: Vec3::new(0.6, 0.0, 4.0), target: Vec3::new(0.6, 0.0, 0.0), ..cam },
    );
    let moving = b.build();
    assert!(moving.has_motion() && !still.has_motion());
    let (a, c) = (image(still, 5, 64), image(moving, 5, 64));
    // The sphere's centre pixel row: a sharp edge against a smear.
    let row = (SIZE / 2) as usize * SIZE as usize;
    let lit = |img: &[[f32; 3]]| img[row..row + SIZE as usize].iter().filter(|p| p[0] < 0.9).count();
    assert!(lit(&c) > lit(&a), "the moving camera spreads the sphere over more pixels: {} against {}", lit(&c), lit(&a));
}

/// A timing, not a check: `cargo test --release -p craft-render-core -- --ignored --nocapture bench_motion`.
/// The showcase scene still, then with one sphere moving, at 128² and 16 samples.
#[test]
#[ignore = "benchmark"]
fn bench_motion_blur_cost() {
    let time = |scene: Scene| {
        let t = std::time::Instant::now();
        let settings = RenderSettings { width: 128, height: 128, ..RenderSettings::default() };
        render_image(Arc::new(scene), settings, 16).unwrap();
        t.elapsed().as_secs_f64()
    };
    let still = || {
        stage(|b, m, mat| {
            b.add_mesh(m, at(0.0), mat).unwrap();
        })
    };
    let moving = || {
        stage(|b, m, mat| {
            b.add_moving_mesh(m, &[MeshKey { transform: at(-0.8), mesh: None }, MeshKey { transform: at(0.8), mesh: None }], mat).unwrap();
        })
    };
    let showcase = || crate::scenes::showcase().unwrap();
    // Warm up, then the best of three of each.
    time(still());
    let best = |f: &dyn Fn() -> Scene| (0..3).map(|_| time(f())).fold(f64::INFINITY, f64::min);
    let (a, b, c) = (best(&still), best(&moving), best(&showcase));
    eprintln!("sphere still {:.3} s, sphere moving {:.3} s ({:.2}×), showcase {:.3} s", a, b, b / a, c);
}

#[test]
fn a_heavy_moving_scene_gets_fewer_keys_and_a_light_one_keeps_them() {
    use crate::scene::keys_for;
    assert_eq!(keys_for(5, 100_000), 5);
    assert_eq!(keys_for(5, 2_500_000), 3);
    assert_eq!(keys_for(5, 6_000_000), 2, "never below the shutter's two ends");
    assert_eq!(keys_for(0, 0), 2);
}
