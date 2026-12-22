//! Weighted first-order regression for final frames, after Bitterli et al., "Nonlinearly Weighted
//! First-order Regression for Denoising Monte Carlo Renderings" (EGSR 2016).
//!
//! The input is two independent half renderings of the same image (the renderer's even and odd
//! samples). The mean of the two is the image; their difference says how noisy each pixel is.
//! For each pixel the filter fits a plane through the pixel's neighbourhood: the colour of every
//! neighbour is modelled as a constant plus a linear function of the difference in normal, depth
//! and screen position, and the constant is the result. Each neighbour is weighted by how well its
//! 3×3 patch of colours matches the pixel's, with the distance corrected for the noise in both
//! patches (Rousselle et al. 2012), and by whether it lies on the same surface. The weights of one
//! half come from the other half, so the noise they follow is independent of the noise they
//! average; the two filtered halves are then averaged.
//!
//! This is the regression of that paper without its second filtering stage; surfaces are told
//! apart by a soft test on normals and depth instead of by the colour weights alone.

use rayon::prelude::*;

use crate::{DenoiseError, Frame, clean, dot, luminance, unit};

/// Number of regressors besides the constant: the difference in normal (3), in relative depth
/// and in screen position (2).
const FEATURES: usize = 6;
const DIM: usize = FEATURES + 1;

/// Largest window radius.
pub const MAX_RADIUS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NforSettings {
    /// Radius of the window of neighbours, in pixels.
    pub radius: usize,
    /// Radius of the patches that are compared (1 is a 3×3 patch).
    pub patch: usize,
    /// The colour bandwidth: patches closer than this many standard deviations count fully.
    pub bandwidth: f32,
    /// Ridge on the slopes, relative to the total weight.
    pub ridge: f32,
    /// Exponent on the cosine of the angle between normals.
    pub normal_power: f32,
    /// Depth differences are measured against this fraction of the pixel's depth.
    pub depth_tolerance: f32,
    /// The least luminance of the albedo the image is divided by; a darker one is raised to it.
    pub albedo_floor: f32,
    /// Fireflies: a pixel of one half brighter than this many times the brightest of the other
    /// half's 3×3 neighbourhood is turned down to that bound before filtering (0 turns it off).
    /// One very bright sample would otherwise raise the variance around it so far that every
    /// neighbour in the window takes a share of it, leaving a bright square.
    pub firefly_ratio: f32,
}

impl Default for NforSettings {
    fn default() -> Self {
        NforSettings {
            radius: 8,
            patch: 1,
            bandwidth: 0.5,
            ridge: 1e-2,
            normal_power: 16.0,
            depth_tolerance: 0.25,
            albedo_floor: crate::DEFAULT_ALBEDO_FLOOR,
            firefly_ratio: 6.0,
        }
    }
}

/// The means of two independent renderings of the image.
#[derive(Clone, Copy, Debug)]
pub struct Halves<'a> {
    pub a: &'a [[f32; 3]],
    pub b: &'a [[f32; 3]],
}

/// The image with its noise removed. `frame` supplies the feature images; its `color` is not
/// read (the halves are the colour).
pub fn nfor(frame: &Frame<'_>, halves: &Halves<'_>, settings: &NforSettings) -> Result<Vec<[f32; 3]>, DenoiseError> {
    frame.check()?;
    let (w, h) = (frame.width, frame.height);
    let n = w * h;
    if halves.a.len() != n || halves.b.len() != n {
        return Err(DenoiseError::Mismatch("half"));
    }
    let s = NforSettings { radius: settings.radius.clamp(1, MAX_RADIUS), patch: settings.patch.min(4), ..*settings };
    let geometry = Geometry { normal: frame.normal.iter().map(|v| unit(*v)).collect(), depth: frame.depth.iter().map(|d| clean(*d)).collect() };
    let albedo: Vec<[f32; 3]> = settled_albedo(frame, &geometry, &s).iter().map(|a| raised(*a, s.albedo_floor)).collect();
    let demod =
        |img: &[[f32; 3]]| -> Vec<[f32; 3]> { img.iter().zip(&albedo).map(|(c, a)| [clean(c[0]) / a[0], clean(c[1]) / a[1], clean(c[2]) / a[2]]).collect() };
    let (mut a, mut b) = (demod(halves.a), demod(halves.b));
    if s.firefly_ratio.is_finite() && s.firefly_ratio > 0.0 {
        // Both bounds come from the halves as they arrived, so the order does not matter.
        let (ca, cb) = (fireflies_clamped(w, h, &a, &b, s.firefly_ratio), fireflies_clamped(w, h, &b, &a, s.firefly_ratio));
        (a, b) = (ca, cb);
    }
    // The variance of one half's pixel: half the squared difference, averaged over 5×5.
    let raw: Vec<[f32; 3]> = a.iter().zip(&b).map(|(p, q)| [0, 1, 2].map(|k| 0.5 * (p[k] - q[k]) * (p[k] - q[k]))).collect();
    let variance = box_blur(w, h, &raw, 2);
    let out_a = regress(w, h, &a, &b, &variance, &geometry, &s);
    let out_b = regress(w, h, &b, &a, &variance, &geometry, &s);
    Ok(out_a
        .iter()
        .zip(&out_b)
        .zip(&albedo)
        .map(|((p, q), al)| [0.5 * (p[0] + q[0]) * al[0], 0.5 * (p[1] + q[1]) * al[1], 0.5 * (p[2] + q[2]) * al[2]])
        .collect())
}

/// `target` with each pixel's luminance held to `ratio` times the brightest pixel of `other`'s
/// 3×3 neighbourhood around it (a small floor keeps dark regions from clamping ordinary noise).
/// A highlight that is really there shows in both halves and is kept; a firefly shows in one.
fn fireflies_clamped(w: usize, h: usize, target: &[[f32; 3]], other: &[[f32; 3]], ratio: f32) -> Vec<[f32; 3]> {
    let lum = |c: [f32; 3]| crate::luminance(c);
    let mut out = target.to_vec();
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut brightest = 0.0f32;
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    brightest = brightest.max(lum(other[yy * w + xx]));
                }
            }
            let bound = ratio * brightest.max(FIREFLY_FLOOR);
            let l = lum(*o);
            if l > bound {
                let k = bound / l;
                *o = o.map(|v| v * k);
            }
        }
    });
    out
}

/// Below this luminance a neighbourhood counts as this bright when clamping fireflies.
const FIREFLY_FLOOR: f32 = 0.05;

struct Geometry {
    normal: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

/// The albedo `a`, raised evenly where its luminance is below `floor`. Unlike the interactive
/// filter's rule (which stops dividing below the floor) it has no step there: noise in the albedo of
/// a surface near the floor must not switch its pixels between two scales. That filter keeps the
/// step because a light's radiance, divided by the floor, would stay in its history.
fn raised(a: [f32; 3], floor: f32) -> [f32; 3] {
    if !a.iter().all(|v| v.is_finite()) {
        return [1.0; 3];
    }
    let raise = (floor - luminance(a)).max(0.0);
    a.map(|v| (v + raise).clamp(0.02, 1.0e3))
}

/// The albedo to divide the image by. Where thin fog hangs in front of a surface, a few of the
/// pixel's samples stop in the fog and count its pale albedo with no normal. How many is chance, so
/// on a dark surface the mean albedo jumps from pixel to pixel, and multiplying it back in would put
/// that noise into the filtered image. Each such sample also shortens the pixel's mean normal, so
/// the part of the albedo that follows the normal's length over the neighbours on the same surface
/// is that noise, and is taken out; the surface's own texture does not follow it and stays.
fn settled_albedo(frame: &Frame<'_>, g: &Geometry, s: &NforSettings) -> Vec<[f32; 3]> {
    let (w, h) = (frame.width, frame.height);
    let length: Vec<f32> = frame.normal.iter().map(|n| clean(dot(*n, *n).sqrt())).collect();
    let mut out = frame.albedo.to_vec();
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let p = y * w + x;
            if length[p] <= 0.0 {
                continue;
            }
            // Weighted sums over the window, relative to this pixel: length, its square, and per
            // channel the albedo, its square and its product with the length.
            let (mut total, mut l, mut ll) = (0.0f32, 0.0f32, 0.0f32);
            let (mut a, mut aa, mut al) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
            for yy in y.saturating_sub(3)..=(y + 3).min(h - 1) {
                for xx in x.saturating_sub(3)..=(x + 3).min(w - 1) {
                    let q = yy * w + xx;
                    let weight = same_surface(g, p, q, s);
                    let dl = length[q] - length[p];
                    total += weight;
                    l += weight * dl;
                    ll += weight * dl * dl;
                    for k in 0..3 {
                        let da = clean(frame.albedo[q][k]) - clean(frame.albedo[p][k]);
                        a[k] += weight * da;
                        aa[k] += weight * da * da;
                        al[k] += weight * da * dl;
                    }
                }
            }
            let mean_l = l / total;
            let var_l = ll / total - mean_l * mean_l;
            if var_l <= LEAST_VARIANCE {
                continue;
            }
            for k in 0..3 {
                let var_a = aa[k] / total - (a[k] / total).powi(2);
                if var_a <= LEAST_VARIANCE {
                    continue;
                }
                let cov = al[k] / total - mean_l * a[k] / total;
                // Weighted by how much of the albedo's variation the length explains, so a chance
                // likeness between the two moves nothing.
                let explained = (cov * cov / (var_l * var_a)).min(1.0);
                o[k] = (clean(o[k]) + explained * cov / var_l * mean_l).max(0.0);
            }
        }
    });
    out
}

/// Variation below this is rounding, not fog.
const LEAST_VARIANCE: f32 = 1e-8;

/// How far pixels `p` and `q` lie on one surface (0..1), by their normals and depths.
fn same_surface(g: &Geometry, p: usize, q: usize, s: &NforSettings) -> f32 {
    let (np, nq, zp, zq) = (g.normal[p], g.normal[q], g.depth[p], g.depth[q]);
    let cos = if np == [0.0; 3] && nq == [0.0; 3] { 1.0 } else { dot(np, nq).max(0.0) };
    let dz = (zq - zp) / (s.depth_tolerance * zp.max(zq) + 1e-3);
    cos.powf(s.normal_power) * (-dz * dz).exp()
}

fn box_blur(w: usize, h: usize, src: &[[f32; 3]], r: i64) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let (mut acc, mut cnt) = ([0.0f32; 3], 0.0f32);
            for dy in -r..=r {
                for dx in -r..=r {
                    let (xx, yy) = (x as i64 + dx, y as i64 + dy);
                    if xx >= 0 && yy >= 0 && xx < w as i64 && yy < h as i64 {
                        let p = src[yy as usize * w + xx as usize];
                        for k in 0..3 {
                            acc[k] += p[k];
                        }
                        cnt += 1.0;
                    }
                }
            }
            *o = [acc[0] / cnt, acc[1] / cnt, acc[2] / cnt];
        }
    });
    out
}

/// Filter `target` with weights computed from `guide`.
fn regress(w: usize, h: usize, target: &[[f32; 3]], guide: &[[f32; 3]], variance: &[[f32; 3]], g: &Geometry, s: &NforSettings) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0f32; 3]; w * h];
    let r = s.radius as i64;
    let pr = s.patch as i64;
    let inv_r = 1.0 / s.radius as f32;
    let k2 = s.bandwidth.max(1e-3) * s.bandwidth.max(1e-3);
    let patch_n = ((2 * pr + 1) * (2 * pr + 1)) as f32 * 3.0;
    let clamp_px = |x: i64, y: i64| -> usize { (y.clamp(0, h as i64 - 1) as usize) * w + x.clamp(0, w as i64 - 1) as usize };
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let p = y * w + x;
            let (np, zp) = (g.normal[p], g.depth[p]);
            let mut m = [[0.0f64; DIM]; DIM];
            let mut rhs = [[0.0f64; DIM]; 3];
            for dy in -r..=r {
                let yy = y as i64 + dy;
                if yy < 0 || yy >= h as i64 {
                    continue;
                }
                for dx in -r..=r {
                    let xx = x as i64 + dx;
                    if xx < 0 || xx >= w as i64 {
                        continue;
                    }
                    let q = yy as usize * w + xx as usize;
                    let weight = if q == p {
                        1.0
                    } else {
                        let wg = same_surface(g, p, q, s);
                        if wg < 1e-3 {
                            continue;
                        }
                        // The noise-corrected distance of the two patches in the guide image.
                        let mut d2 = 0.0f32;
                        for oy in -pr..=pr {
                            for ox in -pr..=pr {
                                let (ip, iq) = (clamp_px(x as i64 + ox, y as i64 + oy), clamp_px(xx + ox, yy + oy));
                                for k in 0..3 {
                                    let (vp, vq) = (variance[ip][k], variance[iq][k]);
                                    let diff = guide[ip][k] - guide[iq][k];
                                    d2 += (diff * diff - (vp + vp.min(vq))) / (1e-4 + k2 * (vp + vq));
                                }
                            }
                        }
                        let wc = (-(d2 / patch_n).max(0.0)).exp();
                        wg * wc
                    };
                    if weight < 1e-4 {
                        continue;
                    }
                    let nq = g.normal[q];
                    let f: [f64; DIM] = [
                        1.0,
                        f64::from(nq[0] - np[0]),
                        f64::from(nq[1] - np[1]),
                        f64::from(nq[2] - np[2]),
                        f64::from((g.depth[q] - zp) / (zp.max(g.depth[q]) + 1e-3)),
                        f64::from(dx as f32 * inv_r),
                        f64::from(dy as f32 * inv_r),
                    ];
                    let wd = f64::from(weight);
                    let t = target[q];
                    for i in 0..DIM {
                        let wf = wd * f[i];
                        for j in i..DIM {
                            m[i][j] += wf * f[j];
                        }
                        for (c, rc) in rhs.iter_mut().enumerate() {
                            rc[i] += wf * f64::from(t[c]);
                        }
                    }
                }
            }
            let total = m[0][0];
            if total <= 1e-9 {
                *o = target[p];
                continue;
            }
            for i in 1..DIM {
                m[i][i] += f64::from(s.ridge) * total;
            }
            let fallback = [0, 1, 2].map(|c| (rhs[c][0] / total) as f32);
            *o = match solve(&m, &rhs) {
                Some(b0) => [b0[0] as f32, b0[1] as f32, b0[2] as f32],
                None => fallback,
            };
            if !o.iter().all(|v| v.is_finite()) {
                *o = fallback;
            }
        }
    });
    out
}

/// Solve `M β = rhs` for the constant term of each right-hand side, `M` symmetric positive
/// definite with only its upper triangle filled (Cholesky); `None` if it is not.
fn solve(m: &[[f64; DIM]; DIM], rhs: &[[f64; DIM]; 3]) -> Option<[f64; 3]> {
    let mut l = [[0.0f64; DIM]; DIM];
    for i in 0..DIM {
        for j in 0..=i {
            let mut sum = m[j][i];
            for k in 0..j {
                sum -= l[i][k] * l[j][k];
            }
            if i == j {
                if sum <= 1e-12 {
                    return None;
                }
                l[i][i] = sum.sqrt();
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }
    let mut out = [0.0f64; 3];
    for (c, r) in rhs.iter().enumerate() {
        let mut y = [0.0f64; DIM];
        for i in 0..DIM {
            let mut sum = r[i];
            for k in 0..i {
                sum -= l[i][k] * y[k];
            }
            y[i] = sum / l[i][i];
        }
        let mut beta = [0.0f64; DIM];
        for i in (0..DIM).rev() {
            let mut sum = y[i];
            for k in i + 1..DIM {
                sum -= l[k][i] * beta[k];
            }
            beta[i] = sum / l[i][i];
        }
        out[c] = beta[0];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relative_mse;
    use crate::test_images::{Scene, walls};

    fn halves(scene: &Scene, sigma: f32) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 3]>) {
        let (a, _) = scene.noisy(sigma, 21);
        let (b, _) = scene.noisy(sigma, 22);
        let mean = a.iter().zip(&b).map(|(p, q)| [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]))).collect();
        (a, b, mean)
    }

    #[test]
    fn regression_removes_most_of_the_noise_and_keeps_edges_and_texture() {
        let scene = walls(96, 64);
        let (a, b, mean) = halves(&scene, 0.6);
        let frame = scene.frame(&mean, None);
        let out = nfor(&frame, &Halves { a: &a, b: &b }, &NforSettings::default()).unwrap();
        let (before, after) = (relative_mse(&mean, &scene.clean), relative_mse(&out, &scene.clean));
        eprintln!("nfor: {before:.4} -> {after:.4}");
        assert!(after * 6.0 < before, "{before} -> {after}");
        // The corner between the walls and the checker's edges stay sharp.
        let row = 40 * 96;
        for x in [44usize, 46, 49, 51] {
            let (o, c) = (out[row + x], scene.clean[row + x]);
            assert!((o[0] - c[0]).abs() < 0.2 * c[0].max(0.2), "x {x}: {o:?} against {c:?}");
        }
    }

    /// The spread of the image of an even surface of albedo `base`, one in `rarity` of whose
    /// samples stops in thin fog (pale albedo, no normal, nearer): before and after filtering, and
    /// the change of its mean.
    fn through_fog(base: f32, spp: u32, rarity: u32) -> (f32, f32, f32) {
        let (w, h) = (48usize, 40usize);
        let mut draws = 0x2545_F491u32;
        let mut hit = || {
            draws ^= draws << 13;
            draws ^= draws >> 17;
            draws ^= draws << 5;
            draws.is_multiple_of(rarity)
        };
        let (mut a, mut b) = (vec![[0.0f32; 3]; w * h], vec![[0.0f32; 3]; w * h]);
        let (mut albedo, mut normal, mut depth) = (a.clone(), a.clone(), vec![0.0f32; w * h]);
        for p in 0..w * h {
            for i in 0..spp {
                let (light, pale, facing, far) = if hit() { (0.3, 0.95, 0.0, 14.0) } else { (0.5 * base, base, 1.0, 20.0) };
                let half = if i % 2 == 0 { &mut a[p] } else { &mut b[p] };
                *half = half.map(|v| v + light / (spp / 2) as f32);
                albedo[p] = albedo[p].map(|v| v + pale / spp as f32);
                normal[p][2] += facing / spp as f32;
                depth[p] += far / spp as f32;
            }
        }
        let color: Vec<[f32; 3]> = a.iter().zip(&b).map(|(p, q)| [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]))).collect();
        let frame = Frame { width: w, height: h, color: &color, albedo: &albedo, normal: &normal, depth: &depth, variance: None };
        let out = nfor(&frame, &Halves { a: &a, b: &b }, &NforSettings::default()).unwrap();
        let stats = |img: &[[f32; 3]]| {
            let mean = img.iter().map(|c| c[0]).sum::<f32>() / img.len() as f32;
            (mean, (img.iter().map(|c| (c[0] - mean).powi(2)).sum::<f32>() / img.len() as f32).sqrt() / mean)
        };
        let ((before, noise), (after, left)) = (stats(&color), stats(&out));
        (noise, left, after / before)
    }

    #[test]
    fn a_dark_surface_seen_through_thin_fog_comes_out_even() {
        // Dark, just under and over the albedo floor, and fog so thin that most pixels miss it.
        for (base, spp, rarity) in [(0.03, 32, 20), (0.09, 96, 150), (0.095, 96, 40), (0.12, 96, 60), (0.4, 32, 20)] {
            let (noise, left, brightness) = through_fog(base, spp, rarity);
            eprintln!("fog over albedo {base}, {spp} samples, 1 in {rarity}: spread {noise:.3} -> {left:.3}, brightness x{brightness:.3}");
            assert!(left < 0.05 && left < noise * 0.5, "specks stay at albedo {base}: {noise} -> {left}");
            assert!((brightness - 1.0).abs() < 0.05, "the brightness changed at albedo {base}: x{brightness}");
        }
    }

    #[test]
    fn the_albedo_floor_has_no_step() {
        for i in 0..200u32 {
            let (a, b) = (i as f32 * 1e-3, (i + 1) as f32 * 1e-3);
            let (fa, fb) = (raised([a, a * 0.5, a], 0.1), raised([b, b * 0.5, b], 0.1));
            for k in 0..3 {
                assert!((fa[k] - fb[k]).abs() < 2e-3, "albedo {a}: {fa:?} then {fb:?}");
            }
        }
    }

    #[test]
    fn it_does_not_change_a_clean_image_and_keeps_gradients() {
        let scene = walls(48, 32);
        let frame = scene.frame(&scene.clean, None);
        let out = nfor(&frame, &Halves { a: &scene.clean, b: &scene.clean }, &NforSettings::default()).unwrap();
        let err = relative_mse(&out, &scene.clean);
        assert!(err < 2e-4, "a clean image changed by {err}");
    }

    #[test]
    fn a_pure_gradient_is_reproduced_where_a_plain_average_would_blur_it() {
        // A ramp in screen position on one flat surface with noise: the regression's linear
        // term follows it; an average over the window would flatten it to the window's mean.
        let (w, h) = (64usize, 32usize);
        let clean: Vec<[f32; 3]> = (0..w * h).map(|i| [0.2 + 0.8 * (i % w) as f32 / w as f32; 3]).collect();
        let scene = Scene { w, h, clean: clean.clone(), albedo: vec![[1.0; 3]; w * h], normal: vec![[0.0, 0.0, 1.0]; w * h], depth: vec![4.0; w * h] };
        let (a, b, mean) = halves(&scene, 0.3);
        let out = nfor(&scene.frame(&mean, None), &Halves { a: &a, b: &b }, &NforSettings::default()).unwrap();
        let err = relative_mse(&out, &clean);
        assert!(err * 8.0 < relative_mse(&mean, &clean), "{err}");
        // Across the ramp the output keeps the slope (the left quarter is darker than the right).
        let at = |x: usize| out[16 * w + x][0];
        assert!(at(48) - at(12) > 0.35, "{} {}", at(12), at(48));
    }

    /// The showcase's finals had bright squares around single very bright samples (caustics seen
    /// through glass): one sample raised the variance of its neighbourhood so far that the window
    /// around it averaged it in everywhere. Now it stays a point of light that is turned down.
    #[test]
    fn a_firefly_in_one_half_leaves_no_bright_square() {
        let scene = walls(64, 48);
        let (mut a, b, _) = halves(&scene, 0.15);
        let spots = [(20usize, 30usize), (45, 20), (50, 40)];
        for &(x, y) in &spots {
            a[y * 64 + x] = [400.0; 3];
        }
        let mean: Vec<[f32; 3]> = a.iter().zip(&b).map(|(p, q)| [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]))).collect();
        let frame = scene.frame(&mean, None);
        let worst = |out: &[[f32; 3]]| {
            let mut worst = 0.0f32;
            for &(x, y) in &spots {
                for yy in y - 8..=y + 8 {
                    for xx in x.saturating_sub(8)..=(x + 8).min(63) {
                        if (xx, yy) == (x, y) || yy >= 48 {
                            continue;
                        }
                        let (o, c) = (out[yy * 64 + xx], scene.clean[yy * 64 + xx]);
                        worst = worst.max((o[0] - c[0]).abs());
                    }
                }
            }
            worst
        };
        let off = nfor(&frame, &Halves { a: &a, b: &b }, &NforSettings { firefly_ratio: 0.0, ..NforSettings::default() }).unwrap();
        let on = nfor(&frame, &Halves { a: &a, b: &b }, &NforSettings::default()).unwrap();
        let (before, after) = (worst(&off), worst(&on));
        eprintln!("worst error around fireflies: {before:.3} without, {after:.3} with the clamp");
        assert!(before > 0.5, "without the clamp the firefly spreads: {before}");
        assert!(after < 0.25, "with it the neighbourhood stays clean: {after}");
        // The rest of the picture is denoised as well as before.
        assert!(relative_mse(&on, &scene.clean) < relative_mse(&off, &scene.clean));
    }

    #[test]
    fn a_highlight_in_both_halves_is_kept() {
        let scene = walls(48, 32);
        let (mut a, mut b, _) = halves(&scene, 0.1);
        a[20 * 48 + 30] = [40.0; 3];
        b[20 * 48 + 30] = [40.0; 3];
        let mean: Vec<[f32; 3]> = a.iter().zip(&b).map(|(p, q)| [0, 1, 2].map(|k| 0.5 * (p[k] + q[k]))).collect();
        let on = nfor(&scene.frame(&mean, None), &Halves { a: &a, b: &b }, &NforSettings::default()).unwrap();
        let off = nfor(&scene.frame(&mean, None), &Halves { a: &a, b: &b }, &NforSettings { firefly_ratio: 0.0, ..NforSettings::default() }).unwrap();
        assert_eq!(on[20 * 48 + 30], off[20 * 48 + 30], "a sparkle both halves agree on is not a firefly");
    }

    #[test]
    fn bad_input_is_an_error_and_odd_pixels_do_not_spread() {
        let scene = walls(16, 16);
        let (a, b, mean) = halves(&scene, 0.3);
        let frame = scene.frame(&mean, None);
        assert!(nfor(&frame, &Halves { a: &a[..10], b: &b }, &NforSettings::default()).is_err());
        let mut bad = a.clone();
        bad[40] = [f32::NAN, f32::INFINITY, -3.0];
        let out = nfor(&frame, &Halves { a: &bad, b: &b }, &NforSettings { radius: 100, patch: 9, ..NforSettings::default() }).unwrap();
        assert!(out.iter().all(|p| p.iter().all(|v| v.is_finite())));
    }
}
