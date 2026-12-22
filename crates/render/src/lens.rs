//! What a camera lens and film add to a picture after the light is traced: glare (bloom),
//! vignetting, lateral chromatic aberration and film grain, then a colour grade. All of it works
//! on the picture in linear light, before the view transform turns it into display colours, so a
//! bright flame blooms by how bright it really is.
//!
//! - Glare: real lenses scatter a small share of all the light that passes through them into a
//!   wide, soft halo (the point spread function's long tail). The halo is a weighted sum of
//!   Gaussian blurs, each half as wide as the next, the narrow ones weighing most. The picture
//!   keeps `1 - strength` of its light and the halo gets `strength`, so glare moves light around
//!   and never adds any.
//! - Vignetting: the light reaching the film falls toward the corners; here as the natural
//!   `cos⁴` fall-off of a lens whose half-diagonal angle grows with `amount`.
//! - Lateral chromatic aberration: the lens images red slightly larger and blue slightly smaller
//!   than green, so edges far from the centre get coloured fringes.
//! - Grain: a fixed pattern of zero-mean noise, stronger in the shadows than in the highlights.
//! - Grade: the slope, offset and power of the ASC Color Decision List, then saturation around
//!   the Rec. 709 luminance.
//!
//! Every setting is put in range before use ([`PostConfig::sanitized`]); a picture whose size
//! does not match its pixels is returned unchanged; work is a fixed number of passes over the
//! picture.

use modelcraft_scene::stage::{Grade, PostConfig};

/// Rec. 709 luminance weights.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Most blurs the glare sums (each half as wide as the one before).
const MAX_LEVELS: usize = 10;

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// The picture with the lens effects and the grade of `post`, or `None` when `post` changes
/// nothing (or `image` is not `width × height` pixels).
pub fn apply(image: &[[f32; 3]], width: u32, height: u32, post: &PostConfig) -> Option<Vec<[f32; 3]>> {
    let post = post.sanitized();
    if post.is_identity() || width == 0 || height == 0 || image.len() != width as usize * height as usize {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let mut out: Vec<[f32; 3]> = image.iter().map(|p| p.map(|c| finite(c).max(0.0))).collect();
    if post.aberration > 0.0 {
        out = aberration(&out, w, h, post.aberration);
    }
    if post.bloom > 0.0 {
        out = glare(&out, w, h, post.bloom, post.bloom_radius);
    }
    if post.vignette > 0.0 {
        vignette(&mut out, w, h, post.vignette);
    }
    if post.grain > 0.0 {
        grain(&mut out, w, h, post.grain, post.grain_seed);
    }
    if !post.grade.is_identity() {
        for p in &mut out {
            *p = grade(*p, &post.grade);
        }
    }
    Some(out)
}

/// The picture with `strength` of its light spread into a halo whose widest blur is about
/// `radius` of the picture's diagonal.
pub fn glare(image: &[[f32; 3]], w: usize, h: usize, strength: f32, radius: f32) -> Vec<[f32; 3]> {
    let diagonal = ((w * w + h * h) as f32).sqrt();
    // The widest blur's standard deviation in pixels; each narrower one is half as wide.
    let widest = (radius * diagonal * 0.5).max(1.0);
    let mut sigmas = Vec::with_capacity(MAX_LEVELS);
    let mut s = widest;
    while s >= 1.0 && sigmas.len() < MAX_LEVELS {
        sigmas.push(s);
        s *= 0.5;
    }
    // Narrow blurs weigh more: a bright core with a long tail.
    let weights: Vec<f32> = (0..sigmas.len()).map(|i| 0.6f32.powi((sigmas.len() - 1 - i) as i32)).collect();
    let total: f32 = weights.iter().sum();
    if sigmas.is_empty() || total <= 0.0 {
        return image.to_vec();
    }
    let keep = 1.0 - strength;
    let mut out: Vec<[f32; 3]> = image.iter().map(|p| p.map(|c| c * keep)).collect();
    for (sigma, weight) in sigmas.iter().zip(&weights) {
        let blurred = gaussian(image, w, h, *sigma);
        let share = strength * weight / total;
        for (o, b) in out.iter_mut().zip(&blurred) {
            for c in 0..3 {
                o[c] += share * b[c];
            }
        }
    }
    out
}

/// A Gaussian blur of standard deviation `sigma` pixels, as three box blurs in each direction
/// (Wells, "Efficient synthesis of Gaussian filters by cascaded uniform filters", 1986). Light
/// that would leave the picture is folded back in at the edge, so the total is kept.
pub fn gaussian(img: &[[f32; 3]], w: usize, h: usize, sigma: f32) -> Vec<[f32; 3]> {
    // Width of each of three boxes whose cascade has variance sigma²: 3 (r² + r) / 3 = sigma².
    let r = ((((12.0 * sigma * sigma / 3.0) + 1.0).sqrt() - 1.0) * 0.5).round().max(0.0) as usize;
    let mut a = img.to_vec();
    let mut b = vec![[0.0f32; 3]; img.len()];
    for _ in 0..3 {
        box_pass(&a, &mut b, w, h, r, true);
        box_pass(&b, &mut a, w, h, r, false);
    }
    a
}

/// One box blur of radius `r` along rows (`across`) or columns, from `src` into `dst`. Taps
/// outside the picture are mirrored back in, so every pixel's light stays in the picture.
fn box_pass(src: &[[f32; 3]], dst: &mut [[f32; 3]], w: usize, h: usize, r: usize, across: bool) {
    let (len, lines) = if across { (w, h) } else { (h, w) };
    if len == 0 {
        return;
    }
    let index = |line: usize, i: usize| if across { line * w + i } else { i * w + line };
    // A tap at -1 is pixel 0, at len is len-1, and so on (mirror with the edge pixel repeated),
    // which keeps the sum: what would fall off one side lands just inside it.
    let fold = |i: isize| -> usize {
        let n = len as isize;
        let period = 2 * n;
        let mut k = i.rem_euclid(period);
        if k >= n {
            k = period - 1 - k;
        }
        k as usize
    };
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut line_buf = vec![[0.0f32; 3]; len];
    for line in 0..lines {
        let mut sum = [0.0f32; 3];
        for t in -(r as isize)..=(r as isize) {
            if let Some(p) = src.get(index(line, fold(t))) {
                for c in 0..3 {
                    sum[c] += p[c];
                }
            }
        }
        for i in 0..len {
            if let Some(o) = line_buf.get_mut(i) {
                *o = sum.map(|v| v * norm);
            }
            let leaving = src.get(index(line, fold(i as isize - r as isize))).copied().unwrap_or([0.0; 3]);
            let entering = src.get(index(line, fold(i as isize + r as isize + 1))).copied().unwrap_or([0.0; 3]);
            for c in 0..3 {
                sum[c] += entering[c] - leaving[c];
            }
        }
        for (i, v) in line_buf.iter().enumerate() {
            if let Some(o) = dst.get_mut(index(line, i)) {
                *o = *v;
            }
        }
    }
}

fn at(img: &[[f32; 3]], w: usize, h: usize, x: isize, y: isize) -> [f32; 3] {
    let x = x.clamp(0, w as isize - 1) as usize;
    let y = y.clamp(0, h as isize - 1) as usize;
    img.get(y * w + x).copied().unwrap_or([0.0; 3])
}

fn bilinear(img: &[[f32; 3]], w: usize, h: usize, fx: f32, fy: f32) -> [f32; 3] {
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let (x0, y0) = (x0 as isize, y0 as isize);
    let a = at(img, w, h, x0, y0);
    let b = at(img, w, h, x0 + 1, y0);
    let c = at(img, w, h, x0, y0 + 1);
    let d = at(img, w, h, x0 + 1, y0 + 1);
    let mut out = [0.0; 3];
    for k in 0..3 {
        out[k] = (a[k] * (1.0 - tx) + b[k] * tx) * (1.0 - ty) + (c[k] * (1.0 - tx) + d[k] * tx) * ty;
    }
    out
}

/// Position of a pixel's centre from the picture's centre, the half-diagonal being 1.
fn radial(x: usize, y: usize, w: usize, h: usize) -> (f32, f32) {
    let half = 0.5 * ((w * w + h * h) as f32).sqrt();
    ((x as f32 + 0.5 - 0.5 * w as f32) / half, (y as f32 + 0.5 - 0.5 * h as f32) / half)
}

/// `cos⁴` fall-off: a corner is seen at an angle whose tangent is `amount` (0..2).
pub fn vignette(img: &mut [[f32; 3]], w: usize, h: usize, amount: f32) {
    for y in 0..h {
        for x in 0..w {
            let (u, v) = radial(x, y, w, h);
            let t = (u * u + v * v).sqrt() * amount;
            let cos2 = 1.0 / (1.0 + t * t);
            if let Some(p) = img.get_mut(y * w + x) {
                *p = p.map(|c| c * cos2 * cos2);
            }
        }
    }
}

/// Red read from `amount` (a share of the half-diagonal at the corner) further out, blue that
/// much further in.
pub fn aberration(img: &[[f32; 3]], w: usize, h: usize, amount: f32) -> Vec<[f32; 3]> {
    let (cx, cy) = (0.5 * w as f32, 0.5 * h as f32);
    let mut out = vec![[0.0; 3]; img.len()];
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let read = |scale: f32, c: usize| bilinear(img, w, h, cx + px * scale - 0.5, cy + py * scale - 0.5)[c];
            if let (Some(o), Some(g)) = (out.get_mut(y * w + x), img.get(y * w + x)) {
                *o = [read(1.0 / (1.0 + amount), 0), g[1], read(1.0 / (1.0 - amount), 2)];
            }
        }
    }
    out
}

/// A hash of a pixel and a seed to -1..1 (a fixed pattern: the same picture always gets the
/// same grain).
fn noise(x: usize, y: usize, seed: u32) -> f32 {
    let mut v = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    v ^= v >> 16;
    v = v.wrapping_mul(0x7FEB_352D);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846C_A68B);
    v ^= v >> 16;
    // Two uniform numbers summed: a triangle-shaped, zero-mean distribution.
    let a = (v & 0xFFFF) as f32 / 65_535.0;
    let b = (v >> 16) as f32 / 65_535.0;
    a + b - 1.0
}

/// Grain of `amount` (the share a mid-grey pixel varies by), stronger in the shadows.
pub fn grain(img: &mut [[f32; 3]], w: usize, h: usize, amount: f32, seed: u32) {
    for y in 0..h {
        for x in 0..w {
            let n = noise(x, y, seed);
            if let Some(p) = img.get_mut(y * w + x) {
                let luma = LUMA[0] * p[0] + LUMA[1] * p[1] + LUMA[2] * p[2];
                // Film grain shows most in the mid tones and shadows: scale by 1/sqrt(luminance)
                // around mid grey, bounded.
                let k = (0.18 / luma.max(0.01)).sqrt().min(4.0);
                *p = p.map(|c| (c * (1.0 + amount * k * n)).max(0.0));
            }
        }
    }
}

/// One pixel through the grade: `(in · slope + offset) ^ power`, then saturation.
pub fn grade(p: [f32; 3], g: &Grade) -> [f32; 3] {
    let mut out = [0.0; 3];
    for c in 0..3 {
        let v = (p[c] * g.slope[c] + g.offset[c]).max(0.0);
        out[c] = if g.power[c] == 1.0 { v } else { v.powf(g.power[c]) };
    }
    let luma = LUMA[0] * out[0] + LUMA[1] * out[1] + LUMA[2] * out[2];
    out.map(|c| finite(luma + g.saturation * (c - luma)).max(0.0))
}

#[cfg(test)]
#[path = "lens_tests.rs"]
mod tests;
