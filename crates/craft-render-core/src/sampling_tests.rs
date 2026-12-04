//! Adaptive sampling, per-pixel sample counts and bucket rendering on the CPU.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::render::{Film, PixelOrder, RenderSettings, Renderer, mse, relative_mse, render_image};
use crate::sampling::{AdaptiveSampling, BucketOrder, Tile, buckets};
use crate::scenes;

fn cornell() -> Arc<crate::Scene> {
    Arc::new(scenes::cornell_box().unwrap())
}

fn adaptive(threshold: f32, min: u32) -> RenderSettings {
    RenderSettings { width: 32, height: 24, seed: 5, adaptive: AdaptiveSampling::new(threshold, min), ..RenderSettings::default() }
}

#[test]
fn adaptive_sampling_stops_quiet_pixels_and_keeps_the_picture() {
    let scene = cornell();
    let go = AtomicBool::new(false);
    let mut r = Renderer::new(scene.clone(), adaptive(0.08, 8)).unwrap();
    assert!(r.render(256, &go));
    let f = r.film().clone();
    assert_eq!(f.samples, 256, "the cap the render reached");
    assert_eq!(f.counts.len(), f.sum.len(), "pixels hold their own counts");
    let (lo, hi) = (f.counts.iter().min().copied().unwrap(), f.counts.iter().max().copied().unwrap());
    assert!(lo >= 8 && hi <= 256 && lo < hi, "{lo}..{hi}");
    assert!(f.total_samples() < 256 * f.sum.len() as u64 / 2, "most of the work is saved: {}", f.total_samples());
    // Each pixel's odd count is the number of odd indices among its first samples.
    for (c, o) in f.counts.iter().zip(&f.odd_counts) {
        assert_eq!(*o, c / 2);
    }
    // The image is the one uniform sampling converges to (the walls are quiet, the light's edge is not).
    let reference = render_image(scene.clone(), RenderSettings { adaptive: AdaptiveSampling::OFF, ..adaptive(0.0, 8) }, 512).unwrap();
    let e = relative_mse(&f.mean(), &reference.mean());
    assert!(e < 0.01, "relative error {e}");
    // Every stopped pixel is below the threshold, every other one reached the cap.
    let a = r.adaptive();
    for i in 0..f.sum.len() {
        let ok = a.converged(f.count(i), f.odd_count(i), f.sum[i], f.odd[i], f.luminance_sq[i]);
        assert!(ok || f.count(i) == 256, "pixel {i}");
    }
    // More passes add nothing once every pixel has converged.
    let mut loose = Renderer::new(scene, adaptive(0.5, 4)).unwrap();
    let mut passes = 0;
    while !loose.converged() && passes < 64 {
        assert!(loose.render(4, &go));
        passes += 1;
    }
    assert!(loose.converged() && loose.unconverged() == 0, "after {passes} passes");
    let before = loose.film().total_samples();
    assert!(loose.render(16, &go));
    assert_eq!(loose.film().total_samples(), before);
}

#[test]
fn the_noise_threshold_trades_samples_for_error() {
    let scene = cornell();
    let reference = render_image(scene.clone(), RenderSettings { width: 32, height: 24, seed: 99, ..RenderSettings::default() }, 1024).unwrap().mean();
    let run = |threshold: f32| {
        let f = render_image(scene.clone(), adaptive(threshold, 8), 512).unwrap();
        (f.total_samples(), relative_mse(&f.mean(), &reference))
    };
    let (loose, tight) = (run(0.2), run(0.02));
    assert!(loose.0 < tight.0, "a lower threshold takes more samples: {loose:?} {tight:?}");
    assert!(loose.1 > tight.1, "and leaves less error: {loose:?} {tight:?}");
}

#[test]
fn buckets_render_the_same_film_as_one_progressive_pass() {
    let scene = cornell();
    let go = AtomicBool::new(false);
    for settings in [
        RenderSettings { width: 37, height: 29, seed: 2, ..RenderSettings::default() },
        RenderSettings { pixel_order: PixelOrder::Independent, ..adaptive(0.1, 4) },
    ] {
        let whole = render_image(scene.clone(), settings, 12).unwrap();
        for order in BucketOrder::ALL {
            let tiles = buckets(settings.width, settings.height, 16, order);
            let mut r = Renderer::new(scene.clone(), settings).unwrap();
            assert!(r.renders_buckets());
            let mut seen = Vec::new();
            assert!(r.render_buckets(12, &tiles, &go, &mut |film, k| {
                // The finished buckets have their samples; the rest of the picture has none yet.
                let t = tiles[k];
                let i = (t.y * film.width + t.x) as usize;
                assert!(film.count(i) > 0);
                seen.push(k);
                true
            }));
            assert_eq!(seen, (0..tiles.len()).collect::<Vec<_>>());
            assert_eq!(r.film(), &whole, "{order:?}, adaptive {}", settings.adaptive.active());
        }
    }
}

#[test]
fn a_stopped_bucket_render_keeps_its_finished_buckets() {
    let scene = cornell();
    let settings = RenderSettings { width: 48, height: 32, ..RenderSettings::default() };
    let tiles = buckets(48, 32, 16, BucketOrder::Rows);
    let mut r = Renderer::new(scene.clone(), settings).unwrap();
    let mut n = 0;
    assert!(!r.render_buckets(4, &tiles, &AtomicBool::new(false), &mut |_, _| {
        n += 1;
        n < 2
    }));
    let f = r.film();
    assert_eq!(f.samples, 4, "the samples the render set out to give");
    assert_eq!(f.total_samples(), 2 * 16 * 16 * 4);
    let first_two = |x: u32, y: u32| Tile { x: 0, y: 0, width: 32, height: 16 }.contains(x, y);
    for y in 0..32 {
        for x in 0..48 {
            let i = (y * 48 + x) as usize;
            assert_eq!(f.count(i), if first_two(x, y) { 4 } else { 0 }, "{x},{y}");
        }
    }
    // Pixels without samples are black and do not disturb the means of the others.
    assert_eq!(f.mean()[47], [0.0; 3]);
    assert!(f.mean()[0].iter().all(|v| v.is_finite()));
    assert!(f.halves().is_some() && f.variance().iter().all(|v| v.is_finite()));
    // A cancelled bucket keeps nothing of itself.
    let mut c = Renderer::new(scene, settings).unwrap();
    assert!(!c.render_buckets(4, &tiles, &AtomicBool::new(true), &mut |_, _| true));
    assert_eq!(c.film().total_samples(), 0);
}

#[test]
fn a_region_render_samples_only_its_pixels_and_matches_the_whole_render_there() {
    let scene = cornell();
    let go = AtomicBool::new(false);
    for settings in [RenderSettings { width: 40, height: 30, seed: 5, ..RenderSettings::default() }, adaptive(0.1, 4)] {
        let whole = render_image(scene.clone(), settings, 6).unwrap();
        let region = Tile { x: 9, y: 7, width: 17, height: 11 };
        let mut r = Renderer::new(scene.clone(), settings).unwrap();
        // In growing passes, as the views render.
        for n in [1, 2, 3] {
            assert!(r.render_region(n, region, &go));
        }
        let f = r.film();
        assert_eq!(f.samples, 6);
        let (wm, rm) = (whole.mean(), f.mean());
        for y in 0..settings.height {
            for x in 0..settings.width {
                let i = (y * settings.width + x) as usize;
                if region.contains(x, y) {
                    assert_eq!(f.count(i), whole.count(i), "{x},{y}");
                    for k in 0..3 {
                        assert!((rm[i][k] - wm[i][k]).abs() <= 1e-4 * wm[i][k].abs().max(1.0), "{x},{y}: {:?} {:?}", rm[i], wm[i]);
                    }
                } else {
                    assert_eq!((f.count(i), rm[i]), (0, [0.0; 3]), "{x},{y} lies outside the region");
                }
            }
        }
        // Convergence looks at the region only.
        assert_eq!(r.film().unconverged_in(&settings.adaptive, Some(region)), r.unconverged().min(region.width as usize * region.height as usize));
    }
    // A region covering everything, or an empty one, is a whole-image render.
    let settings = RenderSettings { width: 20, height: 10, ..RenderSettings::default() };
    let mut all = Renderer::new(scene.clone(), settings).unwrap();
    assert!(all.render_region(2, Tile { x: 0, y: 0, width: 500, height: 500 }, &go));
    assert_eq!(all.film(), &render_image(scene.clone(), settings, 2).unwrap());
    // Cancelled: nothing of the pass is kept.
    let mut c = Renderer::new(scene, settings).unwrap();
    assert!(!c.render_region(2, Tile { x: 2, y: 2, width: 4, height: 4 }, &AtomicBool::new(true)));
    assert_eq!(c.film().total_samples(), 0);
    // Tiles meet where they overlap.
    let a = Tile { x: 0, y: 0, width: 10, height: 10 };
    assert_eq!(a.intersect(&Tile { x: 5, y: 8, width: 10, height: 10 }), Tile { x: 5, y: 8, width: 5, height: 2 });
    assert!(a.intersect(&Tile { x: 20, y: 0, width: 4, height: 4 }).is_empty());
}

#[test]
fn per_pixel_counts_reach_every_mean_and_merge() {
    let mut f = Film::new(2, 1).unwrap();
    f.samples = 4;
    f.sum = vec![[4.0; 3], [2.0; 3]];
    f.odd = vec![[2.0; 3], [0.5; 3]];
    f.depth = vec![8.0, 2.0];
    f.motion = vec![[4.0, 0.0], [1.0, 1.0]];
    f.luminance_sq = vec![4.0, 2.5];
    // Uniform: both pixels hold four samples.
    assert_eq!(f.mean(), vec![[1.0; 3], [0.5; 3]]);
    // The second pixel holds two (one odd): its means divide by two.
    f.set_counts(vec![4, 2], vec![2, 1]).unwrap();
    assert_eq!(f.mean(), vec![[1.0; 3], [1.0; 3]]);
    assert_eq!(f.mean_scalar(&f.depth), vec![2.0, 1.0]);
    assert_eq!(f.mean_of2(&f.motion), vec![[1.0, 0.0], [0.5, 0.5]]);
    let (a, b) = f.halves().unwrap();
    assert_eq!((a[1], b[1]), ([1.5; 3], [0.5; 3]));
    let v = f.variance();
    assert!((v[1] - (2.5 / 2.0 - 1.0) * 2.0 / 2.0).abs() < 1e-6, "{v:?}");
    assert_eq!(f.total_samples(), 6);
    // Counts that say what `samples` says are dropped again; impossible ones are refused.
    f.set_counts(vec![4, 4], vec![2, 2]).unwrap();
    assert!(f.counts.is_empty() && f.is_uniform());
    assert!(f.set_counts(vec![4], vec![2]).is_err());
    assert!(f.set_counts(vec![4, 1], vec![2, 2]).is_err());
    assert!(f.set_counts(vec![4, u32::MAX], vec![2, 0]).is_err());
    // Merging adds the counts pixel by pixel, a uniform film with an adaptive one too.
    let mut g = f.clone();
    g.set_counts(vec![1, 3], vec![0, 1]).unwrap();
    f.merge(&g).unwrap();
    assert_eq!((f.samples, f.counts.clone(), f.odd_counts.clone()), (8, vec![5, 7], vec![2, 3]));
    let mut h = Film::new(2, 1).unwrap();
    h.counts = vec![1];
    assert!(f.clone().merge(&h).is_err(), "counts that are not one per pixel");
}

#[test]
fn adaptive_films_from_ranges_merge_into_a_valid_film() {
    let scene = cornell();
    let settings = adaptive(0.1, 4);
    let go = AtomicBool::new(false);
    let part = |first: u32, n: u32| {
        let mut r = Renderer::new(scene.clone(), settings).unwrap();
        r.set_first_sample(first);
        assert!(r.render(n, &go));
        r.film().clone()
    };
    let (a, b) = (part(0, 32), part(32, 32));
    let mut sum = a.clone();
    sum.merge(&b).unwrap();
    assert_eq!(sum.samples, 64);
    for i in 0..sum.sum.len() {
        assert_eq!(sum.count(i), a.count(i) + b.count(i));
        assert!(sum.odd_count(i) <= sum.count(i));
    }
    let reference = render_image(scene, RenderSettings { adaptive: AdaptiveSampling::OFF, ..settings }, 64).unwrap();
    assert!(mse(&sum.mean(), &reference.mean()) < 0.01);
}

#[test]
fn resampled_direct_light_renders_every_pixel_whatever_the_settings() {
    use crate::restir::{RestirMode, RestirSettings};
    let mut settings = adaptive(0.5, 2);
    settings.integrator.restir = RestirSettings { mode: RestirMode::Unbiased, ..RestirSettings::default() };
    let mut r = Renderer::new(cornell(), settings).unwrap();
    assert!(!r.adaptive().active() && !r.renders_buckets());
    let tiles = buckets(32, 24, 16, BucketOrder::Spiral);
    let mut calls = 0;
    assert!(r.render_buckets(3, &tiles, &AtomicBool::new(false), &mut |_, k| {
        calls += 1;
        k == tiles.len() - 1
    }));
    assert_eq!((calls, r.film().samples), (1, 3));
    assert!(r.film().counts.is_empty());
}
