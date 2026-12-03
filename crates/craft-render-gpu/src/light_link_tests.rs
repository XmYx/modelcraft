//! Light linking and light groups on the GPU against the CPU reference.

use std::sync::Arc;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::scene::{Light, LightLink};
use craft_render_core::shapes::quad;
use craft_render_core::{Camera, Film, Material, RenderSettings, RestirMode, RestirSettings, Scene, SceneBuilder, render_image};
use glam::{Mat4, Vec3};

use crate::GpuRenderer;
use crate::tests::gpu;

const SIZE: u32 = 24;

/// Two matte walls side by side (object 0 left, object 1 right), a point light in group `a`
/// kept off the right wall, an area light above the view (object 2) in group `c` that lights only
/// the right wall, a sun in group `s` and a sky in group `k`.
fn walls() -> Scene {
    let mut b = SceneBuilder::new();
    let wall = b.add_material(Material::diffuse(Vec3::splat(0.7))).unwrap();
    b.add_mesh(&quad(Vec3::new(-2.0, -2.0, 0.0), Vec3::X * 2.0, Vec3::Y * 4.0), Mat4::IDENTITY, wall).unwrap();
    b.add_mesh(&quad(Vec3::new(0.0, -2.0, 0.0), Vec3::X * 2.0, Vec3::Y * 4.0), Mat4::IDENTITY, wall).unwrap();
    let glow = b.add_material(Material::emitter(Vec3::splat(6.0))).unwrap();
    let panel = b.add_mesh(&quad(Vec3::new(-0.6, 2.4, 1.2), Vec3::X * 1.2, Vec3::Z * 0.6), Mat4::IDENTITY, glow).unwrap();
    let (a, _) = b.light_tag("a", &LightLink::Exclude(vec![1]));
    let (c, _) = b.light_tag("c", &LightLink::Include(vec![1]));
    let (s, _) = b.light_tag("s", &LightLink::All);
    let (k, _) = b.light_tag("k", &LightLink::Exclude(vec![0]));
    b.add_tagged_light(Light::Point { position: Vec3::new(0.0, 0.0, 2.0), intensity: Vec3::splat(3.0) }, a).unwrap();
    b.set_object_light(panel, c);
    b.add_tagged_light(Light::Sun { direction: Vec3::new(0.3, 0.4, 1.0), irradiance: Vec3::splat(1.5), angular_radius: 0.05 }, s).unwrap();
    b.set_environment(Vec3::splat(0.2));
    b.set_environment_tag(k);
    b.set_camera(Camera { eye: Vec3::new(0.0, 0.0, 4.0), target: Vec3::ZERO, fov_y: 30f32.to_radians(), ..Camera::default() });
    b.build()
}

/// The sum of channel 0 over the left or right half (the two columns at the seam left out).
fn half(image: &[[f32; 3]], right: bool) -> f64 {
    let w = SIZE as usize;
    image.iter().enumerate().filter(|(i, _)| (i % w >= w / 2) == right && i % w != w / 2 - 1 && i % w != w / 2).map(|(_, p)| f64::from(p[0])).sum()
}

fn group<'a>(f: &'a Film, name: &str) -> &'a [[f32; 3]] {
    f.light_groups.iter().find(|g| g.name == name).map(|g| g.sum.as_slice()).unwrap()
}

#[test]
fn gpu_light_links_and_groups_match_the_cpu() {
    let direct = IntegratorSettings { max_depth: 1, ..IntegratorSettings::default() };
    let resampled = IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..direct };
    for (what, integrator) in [("direct", direct), ("bounces", IntegratorSettings { max_depth: 4, ..direct }), ("resampled", resampled)] {
        let Some(ctx) = gpu() else { return };
        if integrator.restir.mode != RestirMode::Off && ctx.caps.max_storage_buffers < 10 {
            eprintln!("skipped {what}: this device binds only {} storage buffers per stage", ctx.caps.max_storage_buffers);
            continue;
        }
        let settings = RenderSettings { width: SIZE, height: SIZE, integrator, seed: 9, ..RenderSettings::default() };
        let scene = walls();
        let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
        r.render(&ctx, 64).unwrap();
        let g = r.film(&ctx).unwrap();
        drop(ctx);
        let c = render_image(Arc::new(scene), settings, 64).unwrap();
        assert_eq!(g.light_groups.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["a", "c", "s", "k"], "{what}");
        // Every light is in a group, so the groups add up to the picture, pixel by pixel.
        for i in 0..g.sum.len() {
            let groups: f32 = g.light_groups.iter().map(|x| x.sum[i][1]).sum();
            assert!((groups - g.sum[i][1]).abs() <= 1e-3 * (1.0 + g.sum[i][1]), "{what}: pixel {i}: {groups} against {}", g.sum[i][1]);
        }
        if integrator.max_depth == 1 {
            // Kept off a wall, a light adds nothing to it.
            assert_eq!(half(group(&g, "a"), true), 0.0, "{what}");
            assert_eq!(half(group(&g, "c"), false), 0.0, "{what}");
            assert_eq!(half(group(&g, "k"), false), 0.0, "{what}");
        }
        for name in ["a", "c", "s", "k"] {
            for right in [false, true] {
                let (gm, cm) = (half(group(&g, name), right), half(group(&c, name), right));
                assert!((gm - cm).abs() <= 0.04 * cm.max(1e-3), "{what}: group {name}, right {right}: gpu {gm} cpu {cm}");
            }
        }
    }
}

#[test]
fn gpu_without_groups_or_links_keeps_its_film_small() {
    let Some(ctx) = gpu() else { return };
    let scene = craft_render_core::scenes::cornell_box().unwrap();
    let settings = RenderSettings { width: 8, height: 8, ..RenderSettings::default() };
    let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
    r.render(&ctx, 2).unwrap();
    let f = r.film(&ctx).unwrap();
    assert!(f.light_groups.is_empty());
    assert_eq!(r.accum.size(), 64 * std::mem::size_of::<crate::GpuPixel>() as u64, "no room set aside for groups");
}
