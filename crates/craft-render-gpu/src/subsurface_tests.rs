//! Subsurface walks on the GPU against the CPU reference: the same walks from the same random
//! numbers give the same picture.

use std::sync::Arc;

use craft_render_core::integrator::{IntegratorSettings, Strategy};
use craft_render_core::{Film, Material, RenderSettings, Scene, mean_rgb, relative_mse, render_image, scenes};

use crate::GpuRenderer;
use crate::tests::gpu;

fn both(scene: &Scene, settings: RenderSettings, spp: u32) -> Option<(Film, Film, Film)> {
    let ctx = gpu()?;
    let mut r = GpuRenderer::new(&ctx, scene, settings).unwrap();
    r.render(&ctx, spp).unwrap();
    let g = r.film(&ctx).unwrap();
    let c = render_image(Arc::new(scene.clone()), settings, spp).unwrap();
    // The same render with other random numbers: how far apart two honest pictures are.
    let other = render_image(Arc::new(scene.clone()), RenderSettings { seed: settings.seed ^ 0x5eed, ..settings }, spp).unwrap();
    Some((g, c, other))
}

/// Same means, and closer to the CPU picture than an independent render is. A walk takes many
/// steps, so single-precision differences send a share of the walks their own way.
fn agree(name: &str, g: &Film, c: &Film, other: &Film) -> f64 {
    let err = relative_mse(&g.mean(), &c.mean());
    let noise = relative_mse(&other.mean(), &c.mean());
    let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
    eprintln!("{name}: relative MSE between GPU and CPU {err:.6} (two CPU seeds: {noise:.6}), means {gm:?} {cm:?}");
    assert!(cm[1] > 0.01, "{name}: the reference is black");
    for k in 0..3 {
        assert!((gm[k] - cm[k]).abs() < 0.02 * cm[k], "{name}: means gpu {gm:?} cpu {cm:?}");
    }
    assert!(err < 0.5 * noise, "{name}: relative MSE between GPU and CPU {err}, between two CPU seeds {noise}");
    err
}

#[test]
fn gpu_walks_like_the_cpu_in_the_subsurface_scene() {
    let scene = scenes::subsurface().unwrap();
    for (strategy, max_depth) in [(Strategy::Mis, 1), (Strategy::Mis, 8), (Strategy::LightOnly, 8), (Strategy::BsdfOnly, 8)] {
        let integrator = IntegratorSettings { strategy, max_depth, ..IntegratorSettings::default() };
        let settings = RenderSettings { width: 40, height: 40, seed: 11, integrator, ..RenderSettings::default() };
        let Some((g, c, o)) = both(&scene, settings, 64) else { return };
        let err = agree(&format!("subsurface, {strategy:?}, depth {max_depth}"), &g, &c, &o);
        if max_depth == 1 {
            // Entry, walk and the light at the exit only: the two follow the same walks.
            assert!(err < 2e-3, "depth 1: relative MSE between GPU and CPU {err}");
        }
        // Light passes match too, and what leaves a walk is diffuse.
        for (what, gp, cp) in [("diffuse", &g.diffuse, &c.diffuse), ("specular", &g.specular, &c.specular)] {
            let (gm, cm) = (mean_rgb(&g.mean_of(gp)), mean_rgb(&c.mean_of(cp)));
            for k in 0..3 {
                assert!((gm[k] - cm[k]).abs() <= 0.03 * cm[k] + 1e-4, "{what}: gpu {gm:?} cpu {cm:?}");
            }
        }
    }
}

#[test]
fn gpu_white_subsurface_sphere_vanishes_in_the_furnace() {
    let material = Material {
        base_color: glam::Vec3::ONE,
        specular_roughness: 0.4,
        subsurface_weight: 1.0,
        subsurface_color: glam::Vec3::ONE,
        subsurface_radius: 0.1,
        subsurface_radius_scale: glam::Vec3::ONE,
        subsurface_anisotropy: 0.4,
        ..Material::default()
    };
    let settings =
        RenderSettings { width: 32, height: 32, seed: 5, integrator: IntegratorSettings { max_depth: 24, ..Default::default() }, ..RenderSettings::default() };
    let Some((g, c, _)) = both(&scenes::furnace(material).unwrap(), settings, 64) else { return };
    let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
    eprintln!("furnace: gpu {gm:?} cpu {cm:?}");
    for k in 0..3 {
        assert!((gm[k] - 1.0).abs() < 0.02 && (gm[k] - cm[k]).abs() < 0.01, "gpu {gm:?} cpu {cm:?}");
    }
}
