//! Instanced geometry on the GPU against the CPU reference and against the same clones copied.

use std::sync::Arc;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::{Film, RenderSettings, RestirMode, RestirSettings, Scene, mean_rgb, relative_mse, render_image, scenes};

use crate::GpuRenderer;
use crate::tests::gpu;

fn settings(integrator: IntegratorSettings, scene: &Scene) -> RenderSettings {
    let previous = Some(craft_render_core::Camera { eye: scene.camera.eye + glam::Vec3::new(0.2, 0.0, 0.0), ..scene.camera });
    RenderSettings { width: 48, height: 36, seed: 11, integrator, previous_camera: previous, ..RenderSettings::default() }
}

fn on_gpu(ctx: &crate::GpuContext, scene: &Scene, integrator: IntegratorSettings, spp: u32) -> Film {
    let mut r = GpuRenderer::new(ctx, scene, settings(integrator, scene)).unwrap();
    r.render(ctx, spp).unwrap();
    r.film(ctx).unwrap()
}

fn agree(name: &str, a: &Film, b: &Film) {
    let err = relative_mse(&a.mean(), &b.mean());
    let (ma, mb) = (mean_rgb(&a.mean()), mean_rgb(&b.mean()));
    eprintln!("{name}: relative MSE {err:.2e}, means {ma:?} {mb:?}");
    assert!(err < 2e-3, "{name}: relative MSE {err}");
    assert!(mb[0] > 0.01, "{name}: the reference is black");
    for k in 0..3 {
        assert!((ma[k] - mb[k]).abs() < 0.02 * mb[k] + 1e-4, "{name}: {ma:?} against {mb:?}");
    }
    let n = a.depth.len() as f64 * f64::from(a.samples);
    let motion = a.motion.iter().zip(&b.motion).map(|(p, q)| f64::from((p[0] - q[0]).abs() + (p[1] - q[1]).abs())).sum::<f64>() / n;
    let normal = a.normal.iter().zip(&b.normal).map(|(p, q)| (0..3).map(|k| f64::from((p[k] - q[k]).abs())).sum::<f64>()).sum::<f64>() / n;
    assert!(motion < 2e-2 && normal < 1e-2, "{name}: motion {motion}, normal {normal}");
}

/// The same clones as instances and as copies, on the GPU and on the CPU, render the same image;
/// each clone keeps its object (its motion reaches the motion image).
#[test]
fn gpu_instanced_clones_match_the_cpu_and_the_copies() {
    let Some(ctx) = gpu() else { return };
    let (inst, flat) = (scenes::clone_field(200, true).unwrap(), scenes::clone_field(200, false).unwrap());
    let integrator = IntegratorSettings::default();
    let g_inst = on_gpu(&ctx, &inst, integrator, 32);
    let g_flat = on_gpu(&ctx, &flat, integrator, 32);
    let c_inst = render_image(Arc::new(inst.clone()), settings(integrator, &inst), 32).unwrap();
    assert!(c_inst.motion.iter().any(|m| m[0].abs() > 0.5), "something moves on screen");
    agree("GPU instances against GPU copies", &g_inst, &g_flat);
    agree("GPU instances against CPU instances", &g_inst, &c_inst);
    // The 8-wide tree for the scene's own triangles leaves the instances' traversal as it was.
    let mut wide = inst.clone();
    assert!(wide.enable_wide_bvh());
    agree("GPU instances, 8-wide", &on_gpu(&ctx, &wide, integrator, 32), &c_inst);
}

#[test]
fn gpu_instanced_clones_with_resampled_light_match_the_cpu() {
    let Some(ctx) = gpu() else { return };
    let inst = scenes::clone_field(60, true).unwrap();
    let integrator = IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..IntegratorSettings::default() };
    let g = on_gpu(&ctx, &inst, integrator, 16);
    let c = render_image(Arc::new(inst.clone()), settings(integrator, &inst), 16).unwrap();
    agree("resampled", &g, &c);
}

/// 100 000 clones upload and render (`cargo test --release -p craft-render-gpu gpu_instanced_scale -- --nocapture`
/// prints the time per sample).
#[test]
fn gpu_instanced_scale_hundred_thousand_clones() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::clone_field(100_000, true).unwrap();
    let settings = RenderSettings { width: 160, height: 120, ..RenderSettings::default() };
    let t = std::time::Instant::now();
    let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
    let upload = t.elapsed();
    r.render(&ctx, 1).unwrap();
    let t = std::time::Instant::now();
    r.render(&ctx, 16).unwrap();
    let per = t.elapsed().as_secs_f64() / 16.0;
    let film = r.film(&ctx).unwrap();
    assert!(mean_rgb(&film.mean())[0] > 0.01);
    eprintln!(
        "100 000 clones on the GPU: {} triangles shown, {} stored; upload {:.0} ms, {:.1} ms per sample of 160×120 ({:.1} M paths/s)",
        scene.triangle_count(),
        scene.stored_triangle_count(),
        upload.as_secs_f64() * 1e3,
        per * 1e3,
        160.0 * 120.0 / per / 1e6
    );
}
