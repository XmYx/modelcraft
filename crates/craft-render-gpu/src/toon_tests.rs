//! The cel-shading style on the GPU against the CPU reference.

use std::sync::Arc;

use craft_render_core::integrator::IntegratorSettings;
use craft_render_core::{ContourSettings, Film, RenderSettings, Scene, ToonSettings, mean_rgb, relative_mse, render_image, scenes};

use crate::GpuRenderer;
use crate::tests::gpu;

fn settings(integrator: IntegratorSettings) -> RenderSettings {
    RenderSettings { width: 40, height: 32, integrator, seed: 11, ..RenderSettings::default() }
}

fn both(scene: &Scene, s: RenderSettings, spp: u32) -> Option<(Film, Film)> {
    let ctx = gpu()?;
    let mut r = GpuRenderer::new(&ctx, scene, s).unwrap();
    r.render(&ctx, spp).unwrap();
    let g = r.film(&ctx).unwrap();
    let c = render_image(Arc::new(scene.clone()), s, spp).unwrap();
    Some((g, c))
}

fn toon(t: ToonSettings) -> IntegratorSettings {
    IntegratorSettings { toon: Some(t), ..IntegratorSettings::default() }
}

#[test]
fn gpu_toon_matches_the_cpu() {
    let styles = [ToonSettings::default(), ToonSettings { bands: 5, softness: 0.4, shadow: 0.1, rim: 0.5 }];
    let cases = [
        ("cornell", scenes::cornell_box().unwrap()),
        ("materials", scenes::material_row().unwrap()),
        ("showcase", scenes::showcase().unwrap()),
        ("studio", scenes::studio().unwrap()),
        ("fur", scenes::fur(3_000).unwrap()),
    ];
    for (name, scene) in &cases {
        for style in styles {
            let Some((g, c)) = both(scene, settings(toon(style)), 32) else { return };
            let err = relative_mse(&g.mean(), &c.mean());
            let (gm, cm) = (mean_rgb(&g.mean()), mean_rgb(&c.mean()));
            eprintln!("{name} {style:?}: relative MSE between GPU and CPU {err:.6}, means {gm:?} {cm:?}");
            assert!(cm[1] > 0.01, "{name}: the reference is black");
            assert!(err < 2e-3, "{name}: relative MSE between GPU and CPU {err}");
            for (a, b) in [(&g.diffuse, &c.diffuse), (&g.emission, &c.emission)] {
                let e = relative_mse(&g.mean_of(a), &c.mean_of(b));
                assert!(e < 2e-3, "{name}: light pass {e}");
            }
            // The features agree, so the contour lines drawn from them do as well.
            let (gl, cl) = (g.contours(&ContourSettings::default()), c.contours(&ContourSettings::default()));
            let diff = gl.iter().zip(&cl).map(|(a, b)| f64::from((a - b).abs())).sum::<f64>() / cl.len() as f64;
            assert!(diff < 0.02, "{name}: contours differ by {diff} a pixel");
        }
    }
}

#[test]
fn gpu_physically_based_style_is_untouched() {
    let Some(ctx) = gpu() else { return };
    let scene = scenes::cornell_box().unwrap();
    let plain = settings(IntegratorSettings::default());
    let mut a = GpuRenderer::new(&ctx, &scene, plain).unwrap();
    assert_eq!(a.params.toon, [0.0; 4], "the kernel's style switch is off by default");
    a.render(&ctx, 8).unwrap();
    let first = a.film(&ctx).unwrap();
    let mut t = GpuRenderer::new(&ctx, &scene, settings(toon(ToonSettings::default()))).unwrap();
    t.render(&ctx, 8).unwrap();
    let styled = t.film(&ctx).unwrap();
    let mut b = GpuRenderer::new(&ctx, &scene, plain).unwrap();
    b.render(&ctx, 8).unwrap();
    let second = b.film(&ctx).unwrap();
    assert_eq!(first, second, "a physically based render is the same before and after a styled one");
    assert_ne!(first.sum, styled.sum);
    // Guiding is declined on the GPU, but the style does not use it: the style renders.
    let guided = IntegratorSettings { guiding: true, ..toon(ToonSettings::default()) };
    assert!(GpuRenderer::new(&ctx, &scene, settings(guided)).is_ok());
}
