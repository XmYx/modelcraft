//! Per-object visibility, holdouts and the object-ID image on the GPU against the CPU reference.

use std::sync::Arc;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::scenes::visibility_stage;
use craft_render_core::{Film, ObjectVisibility, RenderSettings, Scene, relative_mse, render_image};

use crate::tests::gpu;
use crate::{GpuOptions, GpuRenderer};

const SIZE: u32 = 40;
const SPP: u32 = 32;

fn settings() -> RenderSettings {
    RenderSettings { width: SIZE, height: SIZE, integrator: IntegratorSettings::default(), seed: 5, ..RenderSettings::default() }
}

/// The GPU film and the CPU film of the same samples, or `None` without an adapter.
fn both(scene: Scene, first: u32) -> Option<(Film, Film)> {
    let ctx = gpu()?;
    let mut r = GpuRenderer::new(&ctx, &scene, settings()).unwrap();
    r.set_first_sample(first);
    r.render(&ctx, SPP).unwrap();
    let g = r.film(&ctx).unwrap();
    let mut cpu = craft_render_core::Renderer::new(Arc::new(scene), settings()).unwrap();
    cpu.set_first_sample(first);
    assert!(cpu.render(SPP, &std::sync::atomic::AtomicBool::new(false)));
    Some((g, cpu.film().clone()))
}

/// Share of pixels where two per-pixel values differ.
fn differing<T: PartialEq>(a: &[T], b: &[T]) -> f64 {
    a.iter().zip(b).filter(|(x, y)| x != y).count() as f64 / a.len().max(1) as f64
}

fn stage(vis: [ObjectVisibility; 4]) -> Scene {
    visibility_stage(Some(vis), Some([10, 20, 30, 40])).unwrap()
}

const DEFAULT: ObjectVisibility = ObjectVisibility { camera: true, secondary: true, shadows: true, matte: false };

#[test]
fn gpu_visibility_holdouts_and_ids_match_the_cpu() {
    let configurations = [
        // The box a holdout, the card hidden from the camera (but still shadowing).
        [ObjectVisibility { matte: true, ..DEFAULT }, DEFAULT, ObjectVisibility { camera: false, ..DEFAULT }, DEFAULT],
        // The box hidden from reflections, the card casting no shadow.
        [ObjectVisibility { secondary: false, ..DEFAULT }, DEFAULT, ObjectVisibility { shadows: false, ..DEFAULT }, DEFAULT],
        // The mirror a holdout that casts no shadow, the box seen only in the mirror.
        [ObjectVisibility { camera: false, ..DEFAULT }, ObjectVisibility { matte: true, shadows: false, ..DEFAULT }, DEFAULT, DEFAULT],
    ];
    for (k, vis) in configurations.into_iter().enumerate() {
        let Some((g, c)) = both(stage(vis), 0) else { return };
        assert_eq!(g.samples, SPP);
        let err = relative_mse(&g.mean(), &c.mean());
        assert!(err < 2e-3, "configuration {k}: relative MSE between GPU and CPU: {err}");
        let alpha_err = g.alpha.iter().zip(&c.alpha).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        let alpha_mean = |f: &Film| f.alpha.iter().sum::<f32>() / (f.alpha.len() as f32 * f.samples as f32);
        assert!(
            differing(&g.alpha, &c.alpha) < 0.01 && (alpha_mean(&g) - alpha_mean(&c)).abs() < 1e-3,
            "configuration {k}: alpha differs by up to {alpha_err}"
        );
        assert!(
            differing(&g.object_id, &c.object_id) < 0.01,
            "configuration {k}: object IDs differ in {} of the pixels",
            differing(&g.object_id, &c.object_id)
        );
        assert!(g.object_id.contains(&40) && g.object_id.contains(&0), "configuration {k}: the wall's ID and the sky");
        if k == 0 {
            assert!(g.alpha.contains(&0.0), "the holdout clears alpha on the GPU too");
        }
    }
}

#[test]
fn gpu_object_ids_come_from_sample_zero_only() {
    let vis = [ObjectVisibility { matte: true, ..DEFAULT }, DEFAULT, DEFAULT, DEFAULT];
    // A range that does not start at sample 0 writes no IDs.
    let Some((g, c)) = both(stage(vis), 4) else { return };
    assert!(g.object_id.iter().all(|id| *id == 0) && c.object_id.iter().all(|id| *id == 0));
    assert!(differing(&g.alpha, &c.alpha) < 0.01);
}

#[test]
fn gpu_default_visibility_set_explicitly_changes_nothing() {
    let Some(ctx) = gpu() else { return };
    let run = |scene: &Scene| {
        let mut r = GpuRenderer::with_options(&ctx, scene, settings(), GpuOptions::default()).unwrap();
        r.render(&ctx, 8).unwrap();
        r.film(&ctx).unwrap()
    };
    let plain = run(&visibility_stage(None, None).unwrap());
    let explicit = run(&visibility_stage(Some([DEFAULT; 4]), Some([1, 2, 3, 4])).unwrap());
    assert_eq!(plain.sum, explicit.sum);
    assert_eq!(plain.object_id, explicit.object_id);
    assert!(plain.alpha.iter().all(|a| *a == 8.0));
    // And the object IDs without any set are the CPU's (index plus one).
    let cpu = render_image(Arc::new(visibility_stage(None, None).unwrap()), settings(), 8).unwrap();
    assert!(differing(&plain.object_id, &cpu.object_id) < 0.01);
}

/// Hardware ray queries honour camera and reflection visibility and holdouts (they live in the
/// path loop), and fall back to software for objects that cast no shadow (the opaque hardware
/// query cannot skip them).
#[cfg(feature = "hw-ray-query")]
#[test]
fn hardware_rays_honour_visibility_or_fall_back() {
    let Some(ctx) = crate::GpuContext::new_hardware() else {
        eprintln!("skipped: no adapter with ray query support on this machine");
        return;
    };
    let _turn = crate::tests::gpu_turn();
    let run = |scene: &Scene, hardware: bool| {
        let mut r = GpuRenderer::with_options(&ctx, scene, settings(), GpuOptions { hardware_rays: hardware }).unwrap();
        let used = r.uses_hardware();
        r.render(&ctx, 8).unwrap();
        (used, r.film(&ctx).unwrap())
    };
    let shown = stage([
        ObjectVisibility { matte: true, ..DEFAULT },
        DEFAULT,
        ObjectVisibility { camera: false, ..DEFAULT },
        ObjectVisibility { secondary: false, ..DEFAULT },
    ]);
    let ((used, hard), (_, soft)) = (run(&shown, true), run(&shown, false));
    assert!(used);
    let err = relative_mse(&hard.mean(), &soft.mean());
    assert!(err < 2e-3, "relative MSE between hardware and software: {err}");
    assert!(differing(&hard.object_id, &soft.object_id) < 0.01 && differing(&hard.alpha, &soft.alpha) < 0.01);
    let no_shadow = stage([DEFAULT, DEFAULT, ObjectVisibility { shadows: false, ..DEFAULT }, DEFAULT]);
    assert!(!run(&no_shadow, true).0, "falls back to software");
}
