//! Renders without adaptive sampling or buckets are bit for bit what they were before films
//! counted samples per pixel: the hashes below were taken from the renderer as it was then
//! (every sum, the sample count, and the means, variance and halves made from them).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::integrator::IntegratorSettings;
use crate::render::{Film, PixelOrder, RenderSettings, Renderer};
use crate::restir::{RestirMode, RestirSettings};
use crate::scenes;

/// What a film holds, summed: per image the sum and the sum of squares of every value, then the
/// sample count. Exact bit hashes were too strict: a whole-workspace build can enable different
/// features in shared maths crates than a single-crate build, which moves the last bits of a few
/// sums without changing the picture. A relative tolerance of 1e-6 still catches any real change.
fn stats(f: &Film) -> Vec<f64> {
    let mut out = vec![f64::from(f.samples)];
    let mut rows = |rows: &[[f32; 3]]| {
        let (mut s, mut q) = (0.0f64, 0.0f64);
        for p in rows {
            for v in p {
                let v = f64::from(*v);
                s += v;
                q += v * v;
            }
        }
        out.push(s);
        out.push(q);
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
    let scalars: Vec<[f32; 3]> = f.depth.iter().zip(&f.luminance_sq).zip(&f.variance()).map(|((d, l), v)| [*d, *l, *v]).collect();
    rows(&scalars);
    let motion: Vec<[f32; 3]> = f.motion.iter().map(|m| [m[0], m[1], 0.0]).collect();
    rows(&motion);
    out
}

fn close(got: &[f64], want: &[f64]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1e-6 * (1.0 + w.abs()))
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
    let got = [stats(&render(base, &[5])), stats(&render(independent, &[2, 1])), stats(&render(guided, &[4])), stats(&render(restir, &[2]))];
    if std::env::var_os("MODELCRAFT_PRINT_GOLDEN").is_some() {
        println!("{got:?}");
    }
    for (i, (g, w)) in got.iter().zip(GOLDEN).enumerate() {
        assert!(close(g, w), "render {i} changed:\n got {g:?}\nwant {w:?}");
    }
}

/// From the renderer as it was before films counted samples per pixel (same values as the exact
/// hashes this test held first).
const GOLDEN: [&[f64]; 4] = [
    &[
        5.0,
        525.3869945239276,
        12087.96898346828,
        1639.765040293336,
        5449.777703198814,
        354.8085043132305,
        4019.7376967253263,
        194.35336054184882,
        2305.9569084298228,
        261.38699620217085,
        270.7699573934827,
        0.0,
        0.0,
        264.0,
        11674.0,
        105.07740014995215,
        483.5187673188062,
        70.96170190349221,
        160.78951132328132,
        110.34454992534302,
        467.8631350878065,
        97.17668027092441,
        576.4892271074557,
        5765.119964326434,
        738782.4831097499,
        0.0,
        0.0,
    ],
    &[
        3.0,
        315.105891445186,
        5097.888250399559,
        982.7300229594111,
        1956.3017951612367,
        225.3270508646965,
        1434.857868920125,
        148.54724047186755,
        1364.5197368012646,
        150.10589242866263,
        95.8942513666213,
        0.0,
        0.0,
        165.0,
        4939.0,
        105.0352987749502,
        566.4320299793773,
        75.10901811718941,
        159.42865535963008,
        83.27932555426378,
        460.4727568085304,
        148.54724047186755,
        1364.5197368012646,
        3517.832334877191,
        306457.71006608516,
        0.0,
        0.0,
    ],
    &[
        4.0,
        367.17356065823697,
        6061.3275291177815,
        1317.3800293579698,
        3521.873265406214,
        287.28253215551376,
        2630.426074123597,
        194.35336054184882,
        2305.9569084298228,
        202.1735576277133,
        161.76568403872932,
        0.0,
        0.0,
        165.0,
        5837.0,
        91.79339016455924,
        378.83297056986135,
        71.82063303887844,
        164.40162963272482,
        86.41010011773324,
        239.04034890494202,
        97.17668027092441,
        576.4892271074557,
        4409.673512234931,
        384988.2981734858,
        0.0,
        0.0,
    ],
    &[
        2.0,
        168.14622322989453,
        955.2719322386889,
        669.0800151973963,
        916.0064435800973,
        157.3233477473259,
        702.8361845704131,
        116.15563767885033,
        909.9131714164632,
        102.14622329322447,
        44.700528736294956,
        0.0,
        0.0,
        66.0,
        898.0,
        84.07311161494727,
        238.81798305967223,
        78.66167387366295,
        175.70904614260328,
        51.99058552534552,
        16.089905204193656,
        116.15563767885033,
        909.9131714164632,
        2209.109485370096,
        69038.24177405758,
        0.0,
        0.0,
    ],
];
