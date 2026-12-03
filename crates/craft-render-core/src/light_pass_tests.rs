//! The light passes: diffuse, specular and emission add up to the image whatever integrator made
//! it, and each kind of light lands in its own pass.

use std::sync::Arc;

use glam::Vec3;

use crate::integrator::IntegratorSettings;
use crate::material::Material;
use crate::restir::{RestirMode, RestirSettings};
use crate::{Film, RenderSettings, Scene, mean_rgb, render_image, scenes};

fn film(scene: Scene, integrator: IntegratorSettings, spp: u32) -> Film {
    render_image(Arc::new(scene), RenderSettings { width: 24, height: 16, integrator, ..RenderSettings::default() }, spp).unwrap()
}

/// Every pixel's three passes add up to its radiance.
fn assert_parts_add_up(f: &Film, what: &str) {
    for i in 0..f.sum.len() {
        for k in 0..3 {
            let parts = f.diffuse[i][k] + f.specular[i][k] + f.emission[i][k];
            let s = f.sum[i][k];
            assert!((parts - s).abs() <= 1e-3 * (1.0 + s.abs()), "{what}: pixel {i} channel {k}: parts {parts} against {s}");
        }
    }
}

fn mean(f: &Film, sums: &[[f32; 3]]) -> [f32; 3] {
    let m = mean_rgb(&f.mean_of(sums));
    [m[0] as f32, m[1] as f32, m[2] as f32]
}

#[test]
fn the_passes_add_up_to_the_image_in_every_integrator() {
    let plain = IntegratorSettings::default();
    let clamped = IntegratorSettings { clamp_indirect: 0.5, ..plain };
    let guided = IntegratorSettings { guiding: true, adaptive_splitting: true, ..plain };
    let resampled = IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..plain };
    for (what, scene, cfg) in [
        ("cornell", scenes::cornell_box().unwrap(), plain),
        ("showcase", scenes::showcase().unwrap(), plain),
        ("clamped showcase", scenes::showcase().unwrap(), clamped),
        ("guided cornell", scenes::cornell_box().unwrap(), guided),
        ("resampled street", scenes::night_street().unwrap(), resampled),
        ("campfire", scenes::campfire(16).unwrap(), plain),
        ("water", scenes::water().unwrap(), plain),
    ] {
        let f = film(scene, cfg, 8);
        assert_parts_add_up(&f, what);
        let d = mean(&f, &f.diffuse);
        assert!(d.iter().all(|v| v.is_finite() && *v >= 0.0), "{what}: {d:?}");
    }
}

#[test]
fn matte_light_is_diffuse_mirror_light_is_specular_and_the_sky_is_emission() {
    // A matte sphere under a white sky: what it reflects is all diffuse, the sky around it is
    // emission, and nothing is specular.
    let matte = film(scenes::furnace(Material::diffuse(Vec3::splat(0.6))).unwrap(), IntegratorSettings::default(), 16);
    assert_parts_add_up(&matte, "matte");
    let (d, s, e) = (mean(&matte, &matte.diffuse), mean(&matte, &matte.specular), mean(&matte, &matte.emission));
    assert!(d[0] > 0.1 && e[0] > 0.1, "{d:?} {e:?}");
    assert!(s[0] < 1e-6, "a matte surface has no specular light: {s:?}");
    // A polished metal sphere: what it reflects is all specular.
    let mirror = film(scenes::furnace(Material::metal(Vec3::splat(0.9), 0.05)).unwrap(), IntegratorSettings::default(), 16);
    assert_parts_add_up(&mirror, "mirror");
    let (d, s) = (mean(&mirror, &mirror.diffuse), mean(&mirror, &mirror.specular));
    assert!(s[0] > 0.1 && d[0] < 1e-6, "a metal has no diffuse light: {d:?} {s:?}");
    // The emission pass of the matte scene is the sky seen past the sphere: the pixels the
    // sphere covers hold none.
    let centre = 8 * 24 + 12;
    assert!(matte.emission[centre][0] < 1e-6 && matte.diffuse[centre][0] > 0.0);
}
