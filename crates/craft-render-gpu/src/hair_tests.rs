//! Hair fibres on the GPU against the CPU reference: the same strands, the same fibre model and
//! the same samples give the same picture and the same feature images.

use std::sync::Arc;

use craft_render_core::integrator::{IntegratorSettings, Strategy};
use craft_render_core::{Film, RenderSettings, Scene, mean_rgb, relative_mse, render_image, scenes};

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

/// The GPU follows the CPU's samples: same means, and much closer to the CPU picture than an
/// independent render is. (Fibres are thin and the paths bounce among thousands of them, so
/// single-precision intersection and the GPU's transcendentals send a share of the paths their
/// own way after a few bounces; triangle scenes stay closer, see the tests in lib.rs.)
fn agree(name: &str, g: &Film, c: &Film, other: &Film) {
    let err = relative_mse(&g.mean(), &c.mean());
    let noise = relative_mse(&other.mean(), &c.mean());
    let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
    eprintln!("{name}: relative MSE between GPU and CPU {err:.6} (two CPU seeds: {noise:.6}), means {gm:?} {cm:?}");
    assert!(cm[1] > 0.01, "{name}: the reference is black");
    for k in 0..3 {
        assert!((gm[k] - cm[k]).abs() < 0.02 * cm[k], "{name}: means gpu {gm:?} cpu {cm:?}");
    }
    assert!(err < 0.5 * noise, "{name}: relative MSE between GPU and CPU {err}, between two CPU seeds {noise}");
}

#[test]
fn gpu_renders_hair_like_the_cpu() {
    let scene = scenes::fur(3000).unwrap();
    assert_eq!(scene.curve_segment_count(), 3000 * 5);
    let settings = RenderSettings { width: 48, height: 48, seed: 5, ..RenderSettings::default() };
    let Some((g, c, o)) = both(&scene, settings, 64) else { return };
    agree("fur", &g, &c, &o);
    // Without the hair the picture is a different one: the fibres are really there.
    let mut bald = scene.clone();
    bald.curves.clear();
    let Some((g_bald, _, _)) = both(&bald, settings, 8) else { return };
    let (a, b) = (mean_rgb(&g.mean()), mean_rgb(&g_bald.mean()));
    assert!((a[0] - b[0]).abs() > 0.01 * b[0], "hair changes the image: {a:?} vs {b:?}");
}

#[test]
fn gpu_hair_estimators_and_settings_match_the_cpu() {
    let scene = scenes::fur(1500).unwrap();
    // Direct light alone and one bounce among the fibres, then each estimator on its own.
    for (strategy, max_depth) in [(Strategy::Mis, 1), (Strategy::Mis, 2), (Strategy::LightOnly, 12), (Strategy::BsdfOnly, 12)] {
        let integrator = IntegratorSettings { strategy, max_depth, ..IntegratorSettings::default() };
        let settings = RenderSettings { width: 32, height: 32, seed: 7, integrator, ..RenderSettings::default() };
        let Some((g, c, o)) = both(&scene, settings, 64) else { return };
        agree(&format!("fur, {strategy:?}, depth {max_depth}"), &g, &c, &o);
        if max_depth <= 2 {
            // Before paths have bounced among the fibres, the two follow the very same paths.
            let err = relative_mse(&g.mean(), &c.mean());
            assert!(err < 2e-4, "depth {max_depth}: relative MSE between GPU and CPU {err}");
        }
    }
    // A scene with hair uses the plain estimator on both devices whatever the settings ask for
    // (resampled lighting, guiding and splitting do not trace fibres), so the GPU renders it.
    let integrator = IntegratorSettings {
        restir: craft_render_core::restir::RestirSettings { mode: craft_render_core::restir::RestirMode::Unbiased, ..Default::default() },
        guiding: true,
        ..IntegratorSettings::default()
    };
    let settings = RenderSettings { width: 32, height: 32, seed: 7, integrator, ..RenderSettings::default() };
    let Some((g, c, o)) = both(&scene, settings, 32) else { return };
    agree("fur, learned settings", &g, &c, &o);
}

#[test]
fn gpu_hair_fills_the_feature_images_like_the_cpu() {
    let scene = scenes::fur(3000).unwrap();
    let settings = RenderSettings { width: 40, height: 40, seed: 9, ..RenderSettings::default() };
    let Some((g, c, _)) = both(&scene, settings, 16) else { return };
    let mean_abs = |a: &[[f32; 3]], b: &[[f32; 3]]| {
        a.iter().zip(b).map(|(p, q)| (0..3).map(|k| f64::from((p[k] - q[k]).abs())).sum::<f64>()).sum::<f64>() / (a.len() * 3) as f64
    };
    let albedo = mean_abs(&g.mean_of(&g.albedo), &c.mean_of(&c.albedo));
    let normal = mean_abs(&g.mean_of(&g.normal), &c.mean_of(&c.normal));
    let n = g.depth.len() as f64;
    let depth = g.depth.iter().zip(&c.depth).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>() / n / 16.0;
    eprintln!("fur features: albedo {albedo}, normal {normal}, depth {depth}");
    assert!(albedo < 2e-3 && normal < 5e-3 && depth < 2e-2, "albedo {albedo}, normal {normal}, depth {depth}");
    // The fibres' brown is in the albedo image where they cover the floor's grey.
    assert!(c.mean_of(&c.albedo).iter().any(|a| a[0] > a[2] * 1.5), "no hair in the albedo image");
}

/// Times the built-in fur scene on both devices (run with `--ignored --nocapture`).
#[test]
#[ignore = "a measurement, not a check"]
fn measure_fur_on_both_devices() {
    let scene = scenes::fur(20_000).unwrap();
    let settings = RenderSettings { width: 320, height: 240, seed: 1, ..RenderSettings::default() };
    let spp = 64;
    let Some(ctx) = gpu() else { return };
    let t = std::time::Instant::now();
    let mut r = GpuRenderer::new(&ctx, &scene, settings).unwrap();
    r.render(&ctx, 1).unwrap();
    let setup = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    r.render(&ctx, spp).unwrap();
    let g = r.film(&ctx).unwrap();
    let gpu_s = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let c = render_image(Arc::new(scene), settings, spp + 1).unwrap();
    let cpu_s = t.elapsed().as_secs_f64();
    eprintln!(
        "fur 20000 strands (100000 segments), {}x{}, {spp} spp: GPU {gpu_s:.3} s (+{setup:.3} s set-up and first sample) on {}, CPU {cpu_s:.3} s for {} spp on {} threads; relative MSE {:.6}",
        settings.width,
        settings.height,
        ctx.caps.adapter,
        spp + 1,
        std::thread::available_parallelism().map_or(1, usize::from),
        relative_mse(&g.mean(), &c.mean()),
    );
}
