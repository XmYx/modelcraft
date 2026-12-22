use modelcraft_scene::stage::{Grade, PostConfig};

use super::*;

fn total(img: &[[f32; 3]]) -> [f64; 3] {
    let mut t = [0.0f64; 3];
    for p in img {
        for c in 0..3 {
            t[c] += f64::from(p[c]);
        }
    }
    t
}

fn point(w: usize, h: usize, at: (usize, usize), v: f32) -> Vec<[f32; 3]> {
    let mut img = vec![[0.0f32; 3]; w * h];
    img[at.1 * w + at.0] = [v, v * 0.5, v * 0.25];
    img
}

#[test]
fn nothing_set_changes_nothing() {
    let img = point(16, 8, (3, 4), 10.0);
    assert!(apply(&img, 16, 8, &PostConfig::default()).is_none());
    // A picture whose size does not match its pixels is left alone.
    assert!(apply(&img, 15, 8, &PostConfig { bloom: 0.2, ..PostConfig::default() }).is_none());
}

#[test]
fn glare_moves_light_around_and_adds_none() {
    let (w, h) = (96, 64);
    let img = point(w, h, (48, 32), 1000.0);
    let out = glare(&img, w, h, 0.2, 0.2);
    let (a, b) = (total(&img), total(&out));
    for c in 0..3 {
        assert!((a[c] - b[c]).abs() / a[c] < 0.01, "channel {c}: {} became {}", a[c], b[c]);
    }
    // The bright pixel keeps most of its light and the halo falls off with distance.
    let at = |x: usize, y: usize| out[y * w + x][0];
    assert!(at(48, 32) > 0.79 * 1000.0);
    assert!(at(50, 32) > at(56, 32) && at(56, 32) > at(70, 32) && at(70, 32) > 0.0, "{} {} {}", at(50, 32), at(56, 32), at(70, 32));
    // The halo is about as wide one way as the other.
    let (l, r) = (at(38, 32), at(58, 32));
    assert!((l - r).abs() / l.max(r) < 0.25, "left {l} right {r}");
}

#[test]
fn glare_near_an_edge_still_keeps_the_light() {
    let (w, h) = (40, 30);
    let img = point(w, h, (0, 0), 50.0);
    let out = glare(&img, w, h, 0.3, 0.5);
    let (a, b) = (total(&img), total(&out));
    // Light that would leave the picture is held at the edge rather than lost.
    assert!((a[0] - b[0]).abs() / a[0] < 0.02, "{} became {}", a[0], b[0]);
}

#[test]
fn vignette_darkens_corners_not_the_centre() {
    let (w, h) = (33, 21);
    let mut img = vec![[1.0f32; 3]; w * h];
    vignette(&mut img, w, h, 1.0);
    let centre = img[10 * w + 16][0];
    let corner = img[0][0];
    assert!(centre > 0.99, "{centre}");
    // A corner seen at 45 degrees (tan = 1 at the half-diagonal) gets about cos⁴ 45° = 1/4.
    assert!((corner - 0.25).abs() < 0.03, "{corner}");
}

#[test]
fn aberration_fringes_edges_away_from_the_centre_only() {
    let (w, h) = (64, 64);
    // A white vertical edge right of centre.
    let mut img = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 48..w {
            img[y * w + x] = [1.0; 3];
        }
    }
    let out = aberration(&img, w, h, 0.03);
    // Red is imaged larger, so its edge moves outward; blue's moves in. Just on the centre's side
    // of the edge blue is already lit and red is not, and the other way round just past it.
    let row = 32 * w;
    assert!(out[row + 47][2] > out[row + 47][0] + 0.2, "red {} blue {}", out[row + 47][0], out[row + 47][2]);
    assert!(out[row + 48][2] > out[row + 48][0], "red {} blue {}", out[row + 48][0], out[row + 48][2]);
    // Green never moves, and the centre is untouched.
    assert_eq!(out[row + 47][1], img[row + 47][1]);
    let flat = vec![[0.5f32; 3]; w * h];
    let same = aberration(&flat, w, h, 0.03);
    assert!(same.iter().all(|p| p.iter().all(|c| (c - 0.5).abs() < 1e-6)));
}

#[test]
fn grain_keeps_the_mean_and_is_the_same_every_time() {
    let (w, h) = (128, 128);
    let mut a = vec![[0.18f32; 3]; w * h];
    let mut b = a.clone();
    grain(&mut a, w, h, 0.2, 7);
    grain(&mut b, w, h, 0.2, 7);
    assert_eq!(a, b);
    let mean = total(&a)[1] / (w * h) as f64;
    assert!((mean - 0.18).abs() < 0.005, "{mean}");
    let spread = a.iter().map(|p| (f64::from(p[1]) - mean).powi(2)).sum::<f64>() / (w * h) as f64;
    assert!(spread.sqrt() > 0.01, "grain is visible: {}", spread.sqrt());
    let mut c = vec![[0.18f32; 3]; w * h];
    grain(&mut c, w, h, 0.2, 8);
    assert_ne!(a, c, "another seed is another pattern");
    assert!(a.iter().all(|p| p.iter().all(|v| *v >= 0.0)));
}

#[test]
fn the_grade_follows_slope_offset_power_and_saturation() {
    let g = Grade { slope: [2.0, 1.0, 1.0], offset: [0.0, 0.1, 0.0], power: [1.0, 1.0, 2.0], saturation: 1.0 };
    let out = grade([0.25, 0.25, 0.5], &g);
    assert!((out[0] - 0.5).abs() < 1e-6 && (out[1] - 0.35).abs() < 1e-6 && (out[2] - 0.25).abs() < 1e-6, "{out:?}");
    // No saturation is the luminance in every channel; negative results are black.
    let grey = grade([1.0, 0.0, 0.0], &Grade { saturation: 0.0, ..Grade::default() });
    assert!(grey.iter().all(|c| (c - 0.2126).abs() < 1e-5), "{grey:?}");
    let clipped = grade([0.1, 0.1, 0.1], &Grade { offset: [-0.5; 3], ..Grade::default() });
    assert_eq!(clipped, [0.0; 3]);
    assert_eq!(grade([0.3, 0.6, 0.9], &Grade::default()), [0.3, 0.6, 0.9]);
}

#[test]
fn hostile_settings_and_pixels_stay_finite() {
    let post = PostConfig {
        bloom: f32::NAN,
        bloom_radius: f32::INFINITY,
        vignette: 1e9,
        aberration: -3.0,
        grain: 9.0,
        grain_seed: 1,
        grade: Grade { slope: [f32::NAN, 1e9, -1.0], offset: [f32::INFINITY; 3], power: [0.0; 3], saturation: f32::NAN },
    };
    let mut img = point(20, 10, (5, 5), f32::INFINITY);
    img[3] = [f32::NAN, -1.0, 1e30];
    let out = apply(&img, 20, 10, &post).unwrap_or(img);
    assert!(out.iter().all(|p| p.iter().all(|c| c.is_finite() && *c >= 0.0)), "{out:?}");
}

#[test]
fn a_one_pixel_picture_survives_every_effect() {
    let post = PostConfig { bloom: 0.3, vignette: 1.0, aberration: 0.02, grain: 0.1, ..PostConfig::default() };
    let out = apply(&[[1.0, 2.0, 3.0]], 1, 1, &post).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out[0].iter().all(|c| c.is_finite()));
}
