//! Adaptive sampling, per-pixel counts and buckets on the GPU against the CPU reference.

use std::sync::Arc;

use craft_render_core::sampling::{AdaptiveSampling, BucketOrder, buckets};
use craft_render_core::{RenderSettings, relative_mse, render_image, scenes};

use crate::GpuRenderer;
use crate::tests::gpu;

fn settings(adaptive: AdaptiveSampling) -> RenderSettings {
    RenderSettings { width: 40, height: 32, seed: 11, adaptive, ..RenderSettings::default() }
}

#[test]
fn a_uniform_gpu_film_keeps_its_counts_implied() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::cornell_box().unwrap();
    let mut r = GpuRenderer::new(&ctx, &scene, settings(AdaptiveSampling::OFF)).unwrap();
    r.render(&ctx, 5).unwrap();
    r.render(&ctx, 3).unwrap();
    let f = r.film(&ctx).unwrap();
    assert_eq!(f.samples, 8);
    assert!(f.counts.is_empty() && f.odd_counts.is_empty(), "every pixel holds every sample, four of them odd");
}

#[test]
fn gpu_adaptive_sampling_stops_the_pixels_the_cpu_stops() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::cornell_box().unwrap();
    let s = settings(AdaptiveSampling::new(0.1, 8));
    let mut r = GpuRenderer::new(&ctx, &scene, s).unwrap();
    assert!(r.adaptive().active());
    r.render(&ctx, 256).unwrap();
    let g = r.film(&ctx).unwrap();
    let c = render_image(Arc::new(scene.clone()), s, 256).unwrap();
    assert_eq!((g.samples, g.counts.len()), (256, g.sum.len()));
    // Each pixel's counts follow from its own samples, so the two devices stop the same pixels
    // at nearly the same counts (floating-point order differs).
    let total = |f: &craft_render_core::Film| f.total_samples() as f64;
    let (tg, tc) = (total(&g), total(&c));
    assert!((tg - tc).abs() < 0.03 * tc, "GPU {tg} CPU {tc} samples");
    assert!(tg < 0.9 * 256.0 * g.sum.len() as f64, "adaptive sampling saved samples: {tg}");
    for i in 0..g.sum.len() {
        assert!(g.count(i) >= 8 && g.odd_count(i) == g.count(i) / 2, "pixel {i}: {} {}", g.count(i), g.odd_count(i));
    }
    let err = relative_mse(&g.mean(), &c.mean());
    assert!(err < 2e-3, "relative MSE between GPU and CPU: {err}");
    assert_eq!(r.converged(&ctx).unwrap(), g.unconverged(&r.adaptive()) == 0);
    // More passes add nothing to a converged pixel.
    let before = g.total_samples();
    let stopped: Vec<usize> = (0..g.sum.len()).filter(|&i| g.count(i) < 256).collect();
    assert!(!stopped.is_empty());
    r.render(&ctx, 16).unwrap();
    let after = r.film(&ctx).unwrap();
    assert!(after.total_samples() >= before);
    assert!(stopped.iter().all(|&i| after.count(i) == g.count(i)), "stopped pixels stay stopped");
}

#[test]
fn gpu_buckets_render_the_film_one_call_renders() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::cornell_box().unwrap();
    for adaptive in [AdaptiveSampling::OFF, AdaptiveSampling::new(0.2, 4)] {
        let s = settings(adaptive);
        let mut whole = GpuRenderer::new(&ctx, &scene, s).unwrap();
        whole.render(&ctx, 12).unwrap();
        let expected = whole.film(&ctx).unwrap();
        for order in BucketOrder::ALL {
            let tiles = buckets(40, 32, 16, order);
            let mut r = GpuRenderer::new(&ctx, &scene, s).unwrap();
            assert!(r.renders_buckets());
            let mut seen = 0;
            let done = r
                .render_buckets(&ctx, 12, &tiles, &mut |r, ctx, k| {
                    // After each bucket the film has samples in that bucket.
                    let f = r.film(ctx).unwrap();
                    let t = tiles[k];
                    assert!(f.count((t.y * 40 + t.x) as usize) > 0);
                    seen += 1;
                    true
                })
                .unwrap();
            assert!(done && seen == tiles.len());
            assert_eq!(r.film(&ctx).unwrap(), expected, "{order:?}, adaptive {}", adaptive.active());
        }
    }
    // Stopped after the first bucket: only its pixels have samples.
    let tiles = buckets(40, 32, 16, BucketOrder::Rows);
    let mut r = GpuRenderer::new(&ctx, &scene, settings(AdaptiveSampling::OFF)).unwrap();
    assert!(!r.render_buckets(&ctx, 4, &tiles, &mut |_, _, _| false).unwrap());
    let f = r.film(&ctx).unwrap();
    assert_eq!((f.samples, f.total_samples()), (4, 16 * 16 * 4));
}

#[test]
fn a_gpu_region_render_runs_only_the_regions_pixels() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::cornell_box().unwrap();
    let s = settings(AdaptiveSampling::OFF);
    let region = craft_render_core::sampling::Tile { x: 6, y: 5, width: 19, height: 13 };
    let mut r = GpuRenderer::new(&ctx, &scene, s).unwrap();
    r.render_region(&ctx, 3, region).unwrap();
    r.render_region(&ctx, 5, region).unwrap();
    let g = r.film(&ctx).unwrap();
    assert_eq!(g.samples, 8);
    let mut whole = GpuRenderer::new(&ctx, &scene, s).unwrap();
    whole.render(&ctx, 8).unwrap();
    let w = whole.film(&ctx).unwrap();
    let (gm, wm) = (g.mean(), w.mean());
    for y in 0..s.height {
        for x in 0..s.width {
            let i = (y * s.width + x) as usize;
            if region.contains(x, y) {
                assert_eq!(g.count(i), 8, "{x},{y}");
                for k in 0..3 {
                    assert!((gm[i][k] - wm[i][k]).abs() <= 1e-3 * wm[i][k].abs().max(1.0), "{x},{y}: {:?} {:?}", gm[i], wm[i]);
                }
            } else {
                assert_eq!((g.count(i), gm[i]), (0, [0.0; 3]), "{x},{y} lies outside the region");
            }
        }
    }
    assert_eq!(g.total_samples(), 8 * 19 * 13);
}
