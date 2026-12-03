//! Renders without adaptive sampling or buckets are bit for bit what they were before films
//! counted samples per pixel: the hashes below were taken from the renderer as it was then
//! (every sum, the sample count, and the means, variance and halves made from them).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::integrator::IntegratorSettings;
use crate::render::{Film, PixelOrder, RenderSettings, Renderer};
use crate::restir::{RestirMode, RestirSettings};
use crate::scenes;

fn mix(h: &mut u64, v: u32) {
    *h = (*h ^ u64::from(v)).wrapping_mul(0x0000_0100_0000_01b3);
}

fn hash_film(f: &Film) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut h, f.samples);
    let mut rows = |rows: &[[f32; 3]]| {
        for p in rows {
            for v in p {
                mix(&mut h, v.to_bits());
            }
        }
    };
    for image in [&f.sum, &f.albedo, &f.normal, &f.odd, &f.diffuse, &f.specular, &f.emission] {
        rows(image);
    }
    rows(&f.mean());
    rows(&f.mean_of(&f.normal));
    if let Some((a, b)) = f.halves() {
        rows(&a);
        rows(&b);
    }
    for v in f.depth.iter().chain(&f.luminance_sq).chain(&f.variance()) {
        mix(&mut h, v.to_bits());
    }
    for m in &f.motion {
        mix(&mut h, m[0].to_bits());
        mix(&mut h, m[1].to_bits());
    }
    h
}

fn render(settings: RenderSettings, passes: &[u32]) -> Film {
    let mut r = Renderer::new(Arc::new(scenes::cornell_box().unwrap()), settings).unwrap();
    for n in passes {
        assert!(r.render(*n, &AtomicBool::new(false)));
    }
    r.film().clone()
}

#[test]
fn uniform_renders_are_unchanged() {
    let base = RenderSettings { width: 24, height: 16, seed: 3, ..RenderSettings::default() };
    let independent = RenderSettings { pixel_order: PixelOrder::Independent, ..base };
    let guided = RenderSettings { integrator: IntegratorSettings { guiding: true, adaptive_splitting: true, ..IntegratorSettings::default() }, ..base };
    let restir = RenderSettings {
        integrator: IntegratorSettings { restir: RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() }, ..IntegratorSettings::default() },
        ..base
    };
    let got = [hash_film(&render(base, &[5])), hash_film(&render(independent, &[2, 1])), hash_film(&render(guided, &[4])), hash_film(&render(restir, &[2]))];
    assert_eq!(got, [13811311720977430968, 5782295447080105607, 7596971270338316665, 17283016984040307334]);
}
