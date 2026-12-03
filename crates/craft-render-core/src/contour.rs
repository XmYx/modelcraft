//! Contour lines: a post-process that draws lines where the first surfaces seen by neighbouring
//! pixels differ, after Saito and Takahashi ("Comprehensible Rendering of 3-D Shapes",
//! SIGGRAPH 1990), who find outlines in the discontinuities of a depth image and creases in
//! those of a normal image.
//!
//! The inputs are the film's per-pixel feature images averaged over the samples, so a pixel the
//! edge only crosses holds a mixture and the lines come out anti-aliased:
//!
//! - **depth**: two neighbours whose distances differ by more than `depth` of the larger one,
//!   unless the pixel on the other side continues the same slope (a plane seen at an angle);
//!   the background counts as infinitely far, so every silhouette is an edge;
//! - **normal**: two neighbours whose normals are more than `normal_degrees` apart (creases);
//! - **object** (optional): two neighbours that see different objects. The film does not carry an
//!   object image yet; [`ContourInputs::object`] is the place to pass one when it does.
//!
//! An edge between two pixels belongs to the nearer one, so lines are one pixel wide before
//! they are widened to `width` pixels by a round brush with an anti-aliased rim.
//! The result is a coverage image (0 to 1 per pixel) that [`composite`] blends the line colour
//! into a picture with; it does not depend on how the picture was shaded or filtered.

use rayon::prelude::*;

use crate::render::Film;
use crate::toon::smoothstep;

/// Widest line, in pixels.
pub const MAX_WIDTH: f32 = 16.0;

/// The contour pass's settings. Every value is clamped by [`ContourSettings::sanitized`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContourSettings {
    /// Line width in pixels (0.5 to [`MAX_WIDTH`]).
    pub width: f32,
    /// Line colour, linear RGB.
    pub color: [f32; 3],
    /// Relative depth difference that starts an edge (0.001 to 10); edges are full strength at
    /// twice this.
    pub depth: f32,
    /// Angle between normals that starts a crease, in degrees (1 to 180); full strength at 1.5
    /// times this. 180 turns creases off.
    pub normal_degrees: f32,
}

impl Default for ContourSettings {
    fn default() -> Self {
        ContourSettings { width: 1.5, color: [0.0; 3], depth: 0.1, normal_degrees: 40.0 }
    }
}

fn clamp_or(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

impl ContourSettings {
    /// The settings with every number put in its range.
    pub fn sanitized(self) -> ContourSettings {
        let d = ContourSettings::default();
        ContourSettings {
            width: clamp_or(self.width, 0.5, MAX_WIDTH, d.width),
            color: self.color.map(|c| clamp_or(c, 0.0, 1.0e4, 0.0)),
            depth: clamp_or(self.depth, 1e-3, 10.0, d.depth),
            normal_degrees: clamp_or(self.normal_degrees, 1.0, 180.0, d.normal_degrees),
        }
    }
}

/// The per-pixel means the pass reads, rows from the top.
#[derive(Clone, Copy, Debug)]
pub struct ContourInputs<'a> {
    pub width: u32,
    pub height: u32,
    /// Mean distance to the first surface (0 where nothing was hit).
    pub depth: &'a [f32],
    /// Mean shading normal (zero where nothing was hit).
    pub normal: &'a [[f32; 3]],
    /// The object each pixel sees (`u32::MAX`: none); edges where neighbours differ. `None`
    /// leaves object edges out.
    pub object: Option<&'a [u32]>,
}

/// Edge strength between neighbouring pixels `i` and `j`. `beyond` holds the pixels that
/// continue the line through them, past `i` and past `j` (for the slope test), where the
/// picture has them; `cos` the cosines where creases start and reach full strength.
fn pair(input: &ContourInputs<'_>, s: &ContourSettings, cos: (f32, f32), i: usize, j: usize, beyond: [Option<usize>; 2]) -> f32 {
    let (cos_lo, cos_hi) = cos;
    let (di, dj) = (input.depth.get(i).copied().unwrap_or(0.0), input.depth.get(j).copied().unwrap_or(0.0));
    let (di, dj) = (if di.is_finite() { di.max(0.0) } else { 0.0 }, if dj.is_finite() { dj.max(0.0) } else { 0.0 });
    if di <= 0.0 && dj <= 0.0 {
        return 0.0;
    }
    let mut strength = 0.0f32;
    // Depth: relative difference, and what is left of it after the slope through `o` and `i`.
    let far = di.max(dj);
    let mut rel = (di - dj).abs() / far;
    if di > 0.0 && dj > 0.0 {
        // A plane seen at an angle continues its slope: predict each side from the other. Only
        // when every available prediction holds is the step a slope; near the outline of a
        // curved surface one side may happen to predict the background, the other does not.
        let depth_at = |k: Option<usize>| k.and_then(|k| input.depth.get(k)).copied().filter(|d| d.is_finite() && *d > 0.0);
        let misses = [depth_at(beyond[0]).map(|d_o| (dj - (2.0 * di - d_o)).abs() / far), depth_at(beyond[1]).map(|d_o| (di - (2.0 * dj - d_o)).abs() / far)];
        if let Some(worst) = misses.into_iter().flatten().reduce(f32::max) {
            rel = rel.min(worst);
        }
    }
    strength = strength.max(smoothstep(s.depth, 2.0 * s.depth, rel));
    // Normals: the angle between the mean normals of two pixels that both see a surface.
    let (ni, nj) = (input.normal.get(i).copied().unwrap_or([0.0; 3]), input.normal.get(j).copied().unwrap_or([0.0; 3]));
    let (a, b) = (glam::Vec3::from_array(ni), glam::Vec3::from_array(nj));
    if di > 0.0 && dj > 0.0 && a.is_finite() && b.is_finite() && a.length_squared() > 1e-4 && b.length_squared() > 1e-4 {
        let c = a.normalize().dot(b.normalize());
        // Cosine falls as the angle grows: full strength at `cos_hi`, none above `cos_lo`.
        strength = strength.max(1.0 - smoothstep(cos_hi, cos_lo, c));
    }
    if let Some(ids) = input.object {
        let (a, b) = (ids.get(i).copied().unwrap_or(u32::MAX), ids.get(j).copied().unwrap_or(u32::MAX));
        if a != b && di > 0.0 && dj > 0.0 {
            strength = 1.0;
        }
    }
    strength
}

/// How much of each pixel a contour line covers (0 to 1), rows from the top. Empty when the
/// inputs do not match their size.
pub fn coverage(input: &ContourInputs<'_>, settings: &ContourSettings) -> Vec<f32> {
    let s = settings.sanitized();
    let (w, h) = (input.width as usize, input.height as usize);
    let n = w.saturating_mul(h);
    if n == 0 || input.depth.len() != n || input.normal.len() != n || input.object.is_some_and(|o| o.len() != n) {
        return Vec::new();
    }
    let t = s.normal_degrees.to_radians();
    let (cos_lo, cos_hi) = (t.cos(), (t * 1.5).min(std::f32::consts::PI).cos());
    // The pixel of a pair that keeps the edge: the nearer one (the background is farthest), and
    // the first of two at the same distance.
    let keeps = |i: usize, j: usize| -> bool {
        let key = |k: usize| input.depth.get(k).copied().filter(|d| d.is_finite() && *d > 0.0).unwrap_or(f32::INFINITY);
        let (a, b) = (key(i), key(j));
        a < b || (a == b && i < j)
    };
    let mut edges = vec![0.0f32; n];
    edges.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, e) in row.iter_mut().enumerate() {
            let i = y * w + x;
            let mut best = 0.0f32;
            // Left, right, up, down: the neighbour, the pixel on this one's other side and the
            // one past the neighbour.
            let around = [
                (x > 0).then(|| (i - 1, [(x + 1 < w).then_some(i + 1), (x > 1).then(|| i - 2)])),
                (x + 1 < w).then(|| (i + 1, [(x > 0).then(|| i - 1), (x + 2 < w).then_some(i + 2)])),
                (y > 0).then(|| (i - w, [(y + 1 < h).then_some(i + w), (y > 1).then(|| i - 2 * w)])),
                (y + 1 < h).then(|| (i + w, [(y > 0).then(|| i - w), (y + 2 < h).then_some(i + 2 * w)])),
            ];
            for (j, beyond) in around.into_iter().flatten() {
                if keeps(i, j) {
                    best = best.max(pair(input, &s, (cos_lo, cos_hi), i, j, beyond));
                }
            }
            *e = best;
        }
    });
    // Widen with a round brush: a pixel at distance `d` from an edge pixel is covered by
    // `r + 0.5 − d` of it (clamped to 0..1), `r` being half the width.
    let r = s.width * 0.5;
    let reach = (r + 0.5).ceil() as i64;
    let mut out = vec![0.0f32; n];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, o) in row.iter_mut().enumerate() {
            let mut c = 0.0f32;
            for dy in -reach..=reach {
                let yy = y as i64 + dy;
                if yy < 0 || yy >= h as i64 {
                    continue;
                }
                for dx in -reach..=reach {
                    let xx = x as i64 + dx;
                    if xx < 0 || xx >= w as i64 {
                        continue;
                    }
                    let Some(e) = edges.get(yy as usize * w + xx as usize).copied() else { continue };
                    if e <= c {
                        continue;
                    }
                    let d = ((dx * dx + dy * dy) as f32).sqrt();
                    c = c.max(e * (r + 0.5 - d).clamp(0.0, 1.0));
                }
            }
            *o = c;
        }
    });
    out
}

/// Blend `color` into `image` by `coverage` (pixels without a coverage value stay as they are).
pub fn composite(image: &mut [[f32; 3]], coverage: &[f32], color: [f32; 3]) {
    for (p, c) in image.iter_mut().zip(coverage) {
        let c = if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
        for k in 0..3 {
            p[k] = p[k] * (1.0 - c) + color[k] * c;
        }
    }
}

impl Film {
    /// The contour coverage of this film's feature images (see [`coverage`]).
    pub fn contours(&self, settings: &ContourSettings) -> Vec<f32> {
        let depth = self.mean_of_scalar(&self.depth);
        let normal = self.mean_of(&self.normal);
        // Object edges: the film has no object image yet. When it gets one, pass it here as
        // `object` (one id per pixel, `u32::MAX` for none) and every object outline is drawn
        // even where two objects touch at the same depth and angle.
        let input = ContourInputs { width: self.width, height: self.height, depth: &depth, normal: &normal, object: None };
        coverage(&input, settings)
    }
}
