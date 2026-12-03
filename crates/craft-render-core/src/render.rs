//! Progressive rendering: a film that accumulates samples and the parallel pass that fills it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::Vec2;
use rayon::prelude::*;

use crate::camera::PreparedCamera;
use crate::guided::{GuideContext, radiance_guided};
use crate::integrator::{IntegratorSettings, radiance_and_features};
use crate::sampler::Sampler;
use crate::scene::{Scene, SceneError};
use craft_render_guide::{Guide, GuideConfig};

/// Largest image side.
pub const MAX_IMAGE_SIDE: u32 = 16_384;
/// Most samples per pixel one film accumulates.
pub const MAX_SAMPLES: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    pub width: u32,
    pub height: u32,
    pub integrator: IntegratorSettings,
    /// Changes every random choice of the render; the same seed gives the same image.
    pub seed: u32,
    /// How pixels share the sample sequence.
    pub pixel_order: PixelOrder,
    /// The camera of the previous frame, for the motion feature image (`None`: no motion).
    pub previous_camera: Option<crate::camera::Camera>,
}

/// How pixels draw from the sample sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PixelOrder {
    /// One sequence shared along the z-curve: neighbouring pixels get complementary samples.
    #[default]
    ZCurve,
    /// Every pixel scrambles the sequence on its own (white-noise error).
    Independent,
}

impl Default for RenderSettings {
    fn default() -> Self {
        RenderSettings { width: 640, height: 360, integrator: IntegratorSettings::default(), seed: 0, pixel_order: PixelOrder::ZCurve, previous_camera: None }
    }
}

/// Accumulated radiance per pixel, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Film {
    pub width: u32,
    pub height: u32,
    /// Sum of the samples of each pixel (linear RGB).
    pub sum: Vec<[f32; 3]>,
    /// Samples accumulated in every pixel.
    pub samples: u32,
    /// Sums of the first-hit features, for denoising and compositing: base colour, world-space
    /// shading normal, distance from the camera, and screen motion in pixels since the previous
    /// frame's camera.
    pub albedo: Vec<[f32; 3]>,
    pub normal: Vec<[f32; 3]>,
    pub depth: Vec<f32>,
    pub motion: Vec<[f32; 2]>,
    /// Sum of the squared luminance of the samples (with `sum`, the per-pixel variance).
    pub luminance_sq: Vec<f32>,
    /// Sum of the samples with an odd index: a second rendering independent of the even samples
    /// (what `sum` holds less this), which the regression denoiser filters against the first.
    pub odd: Vec<[f32; 3]>,
    /// Sums of the light passes: the radiance split by how it left the first surface
    /// (through a diffuse or a specular lobe, or seen directly); the three add up to `sum`
    /// ([`crate::integrator::LightParts`]).
    pub diffuse: Vec<[f32; 3]>,
    pub specular: Vec<[f32; 3]>,
    pub emission: Vec<[f32; 3]>,
    /// Sums of the light group images, one per light group of the scene (none without groups):
    /// each holds the light that came from the lights of its group. Light from lights in no group
    /// is in none of them, so `sum` less all of them is that light.
    pub light_groups: Vec<LightGroupImage>,
}

/// The light of one light group, summed per pixel like [`Film::sum`].
#[derive(Clone, Debug, PartialEq)]
pub struct LightGroupImage {
    pub name: String,
    pub sum: Vec<[f32; 3]>,
}

/// The transfer function of sRGB displays (IEC 61966-2-1).
#[inline]
pub fn linear_to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

impl Film {
    pub fn new(width: u32, height: u32) -> Result<Film, SceneError> {
        if width == 0 || height == 0 || width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
            return Err(SceneError::BadImageSize(width, height));
        }
        let n = width as usize * height as usize;
        Ok(Film {
            width,
            height,
            sum: vec![[0.0; 3]; n],
            samples: 0,
            albedo: vec![[0.0; 3]; n],
            normal: vec![[0.0; 3]; n],
            depth: vec![0.0; n],
            motion: vec![[0.0; 2]; n],
            luminance_sq: vec![0.0; n],
            odd: vec![[0.0; 3]; n],
            diffuse: vec![[0.0; 3]; n],
            specular: vec![[0.0; 3]; n],
            emission: vec![[0.0; 3]; n],
            light_groups: Vec::new(),
        })
    }

    /// Give the film one empty light group image per name (at most
    /// [`crate::light::MAX_LIGHT_GROUPS`]), replacing any it had.
    pub fn set_light_groups(&mut self, names: &[String]) {
        let n = self.sum.len();
        self.light_groups =
            names.iter().take(crate::light::MAX_LIGHT_GROUPS).map(|name| LightGroupImage { name: name.clone(), sum: vec![[0.0; 3]; n] }).collect();
    }

    /// Mean radiance per pixel (linear RGB).
    pub fn mean(&self) -> Vec<[f32; 3]> {
        let k = if self.samples > 0 { 1.0 / self.samples as f32 } else { 0.0 };
        self.sum.iter().map(|p| [p[0] * k, p[1] * k, p[2] * k]).collect()
    }

    /// Variance of each pixel's mean luminance, estimated from its samples (zero below two samples).
    pub fn variance(&self) -> Vec<f32> {
        let n = self.samples as f32;
        if self.samples < 2 {
            return vec![0.0; self.sum.len()];
        }
        self.sum
            .iter()
            .zip(&self.luminance_sq)
            .map(|(s, sq)| {
                let mean = crate::math::luminance(glam::Vec3A::from_array(*s)) / n;
                ((sq / n - mean * mean).max(0.0)) / (n - 1.0)
            })
            .collect()
    }

    /// The means of the two half renderings (even and odd samples), when each has a sample.
    pub fn halves(&self) -> Option<(Vec<[f32; 3]>, Vec<[f32; 3]>)> {
        let (n_odd, n_even) = (self.samples / 2, self.samples - self.samples / 2);
        if n_odd == 0 || n_even == 0 {
            return None;
        }
        let (ko, ke) = (1.0 / n_odd as f32, 1.0 / n_even as f32);
        let a = self.sum.iter().zip(&self.odd).map(|(s, o)| [0, 1, 2].map(|k| (s[k] - o[k]) * ke)).collect();
        let b = self.odd.iter().map(|o| [o[0] * ko, o[1] * ko, o[2] * ko]).collect();
        Some((a, b))
    }

    /// Add the samples of `other`, a film of the same size holding other samples of the same
    /// render (rendered on another machine, say). Fails, changing nothing, when the sizes differ,
    /// `other` is not a whole film or the two together hold more than [`MAX_SAMPLES`] samples.
    pub fn merge(&mut self, other: &Film) -> Result<(), SceneError> {
        let n = self.sum.len();
        let whole = |f: &Film| {
            f.sum.len() == n
                && f.albedo.len() == n
                && f.normal.len() == n
                && f.depth.len() == n
                && f.motion.len() == n
                && f.luminance_sq.len() == n
                && f.odd.len() == n
                && f.diffuse.len() == n
                && f.specular.len() == n
                && f.emission.len() == n
        };
        let fits = self.samples.checked_add(other.samples).is_some_and(|total| total <= MAX_SAMPLES);
        if other.width != self.width || other.height != self.height || !whole(self) || !whole(other) || !fits {
            return Err(SceneError::BadImageSize(other.width, other.height));
        }
        // An empty film takes the light groups of the first film added to it; after that the
        // groups must be the same.
        let names = |f: &Film| f.light_groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        let adopt = self.samples == 0 && self.light_groups.is_empty();
        let groups_fit = |f: &Film| f.light_groups.iter().all(|g| g.sum.len() == n);
        if !groups_fit(other) || (!adopt && names(self) != names(other)) {
            return Err(SceneError::BadImageSize(other.width, other.height));
        }
        if adopt {
            self.set_light_groups(&names(other));
        }
        fn add<const N: usize>(into: &mut [[f32; N]], from: &[[f32; N]]) {
            for (a, b) in into.iter_mut().zip(from) {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += *y;
                }
            }
        }
        add(&mut self.sum, &other.sum);
        add(&mut self.albedo, &other.albedo);
        add(&mut self.normal, &other.normal);
        add(&mut self.motion, &other.motion);
        add(&mut self.odd, &other.odd);
        add(&mut self.diffuse, &other.diffuse);
        add(&mut self.specular, &other.specular);
        add(&mut self.emission, &other.emission);
        for (a, b) in self.light_groups.iter_mut().zip(&other.light_groups) {
            add(&mut a.sum, &b.sum);
        }
        for (a, b) in self.depth.iter_mut().zip(&other.depth) {
            *a += *b;
        }
        for (a, b) in self.luminance_sq.iter_mut().zip(&other.luminance_sq) {
            *a += *b;
        }
        self.samples += other.samples;
        Ok(())
    }

    /// A feature image divided by the sample count.
    pub fn mean_of(&self, sums: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let k = if self.samples > 0 { 1.0 / self.samples as f32 } else { 0.0 };
        sums.iter().map(|p| [p[0] * k, p[1] * k, p[2] * k]).collect()
    }

    /// The image as 8-bit sRGB with opaque alpha, after scaling by `2^exposure`.
    pub fn to_srgb8(&self, exposure: f32) -> Vec<u8> {
        let k = if self.samples > 0 { 1.0 / self.samples as f32 } else { 0.0 };
        let mean: Vec<[f32; 3]> = self.sum.iter().map(|p| [p[0] * k, p[1] * k, p[2] * k]).collect();
        Film::image_to_srgb8(&mean, exposure)
    }

    /// An image of mean radiance (a denoised one, say) as 8-bit sRGB with opaque alpha, after
    /// scaling by `2^exposure`.
    pub fn image_to_srgb8(image: &[[f32; 3]], exposure: f32) -> Vec<u8> {
        let gain = if exposure.is_finite() { 2f32.powf(exposure.clamp(-32.0, 32.0)) } else { 1.0 };
        let mut out = Vec::with_capacity(image.len() * 4);
        for p in image {
            for c in p {
                out.push((linear_to_srgb(c * gain) * 255.0 + 0.5) as u8);
            }
            out.push(255);
        }
        out
    }
}

/// Renders a scene progressively on the CPU. This is the reference implementation.
pub struct Renderer {
    scene: Arc<Scene>,
    settings: RenderSettings,
    camera: PreparedCamera,
    film: Film,
    previous: Option<PreparedCamera>,
    scratch: Vec<PixelSums>,
    /// What one pass adds to the light group images: per pixel, one sum per group.
    group_scratch: Vec<[f32; 3]>,
    /// The learned sampling state, when the settings ask for guiding or adaptive splitting.
    guide: Option<Guide>,
    /// Per pixel, the root of the mean squared luminance of its samples so far, blurred (what a
    /// path's expected contribution is compared with); empty until the first learning pass ends.
    reference: Vec<f32>,
    /// Sample count at which the guide is next updated (learning passes double in length).
    next_update: u32,
    /// Resampled direct lighting, when the settings ask for it (and the image is small enough).
    restir: Option<crate::restir::RestirState>,
    /// Number of the first sample this renderer draws (see [`Renderer::set_first_sample`]).
    first_sample: u32,
}

/// What one pass adds to one pixel.
#[derive(Clone, Copy, Default)]
pub(crate) struct PixelSums {
    radiance: [f32; 3],
    albedo: [f32; 3],
    normal: [f32; 3],
    depth: f32,
    motion: [f32; 2],
    luminance_sq: f32,
    odd: [f32; 3],
    diffuse: [f32; 3],
    specular: [f32; 3],
    emission: [f32; 3],
}

/// Add sample number `index` (its radiance `l`, the features of its first surface, its place `ndc` on the
/// image plane) to a pixel's sums, and its light groups to `groups` (one sum per group).
pub(crate) fn add_sample(
    acc: &mut PixelSums,
    groups: &mut [[f32; 3]],
    index: u32,
    l: glam::Vec3A,
    white_balance: glam::Vec3A,
    f: &crate::integrator::Features,
    ndc: Vec2,
    previous: &Option<PreparedCamera>,
    object_motion: &[glam::Mat4],
    w: usize,
    h: usize,
) {
    let l = l * white_balance;
    let parts = &f.light;
    let (d, sp, e) = (parts.diffuse * white_balance, parts.specular * white_balance, parts.emission * white_balance);
    for (sum, g) in groups.iter_mut().zip(&parts.groups) {
        let g = *g * white_balance;
        for k in 0..3 {
            sum[k] += g[k];
        }
    }
    for k in 0..3 {
        acc.diffuse[k] += d[k];
        acc.specular[k] += sp[k];
        acc.emission[k] += e[k];
        acc.radiance[k] += l[k];
        if index & 1 == 1 {
            acc.odd[k] += l[k];
        }
        acc.albedo[k] += f.albedo[k];
        acc.normal[k] += f.normal[k];
    }
    let lum = crate::math::luminance(l);
    acc.luminance_sq += lum * lum;
    acc.depth += f.depth;
    // A moving object's point is taken back to where it was before it is projected.
    let then = f.position.map(|p| match f.object.and_then(|o| object_motion.get(o as usize)) {
        Some(m) => glam::Vec3A::from(m.transform_point3(p.into())),
        None => p,
    });
    if let (Some(p), Some(prev)) = (then, previous)
        && let Some(before) = prev.project(p)
    {
        acc.motion[0] += (ndc.x - before.x) * 0.5 * w as f32;
        acc.motion[1] += (before.y - ndc.y) * 0.5 * h as f32;
    }
}

impl Renderer {
    pub fn new(scene: Arc<Scene>, settings: RenderSettings) -> Result<Renderer, SceneError> {
        let mut film = Film::new(settings.width, settings.height)?;
        film.set_light_groups(&scene.links.group_names);
        let group_scratch = vec![[0.0; 3]; film.sum.len() * film.light_groups.len()];
        let camera = scene.camera.prepare(settings.width as f32 / settings.height as f32);
        let scratch = vec![PixelSums::default(); film.sum.len()];
        // Without a previous camera, moving objects still move against the camera that stayed.
        let previous = settings
            .previous_camera
            .or_else(|| (!scene.object_motion.is_empty()).then_some(scene.camera))
            .map(|c| c.prepare(settings.width as f32 / settings.height as f32));
        // The guided and resampling estimators do not trace hair fibres or media, so a scene with either
        // uses the plain one.
        let no_hair = scene.curves.is_empty() && scene.media.is_empty();
        let restir = (no_hair && settings.integrator.restir.active(&settings.integrator, film.sum.len()))
            .then(|| crate::restir::RestirState::new(settings.width, settings.height));
        // Learned sampling and resampled direct lighting are separate estimators; the latter wins.
        let learns = (settings.integrator.guiding || settings.integrator.adaptive_splitting) && restir.is_none() && no_hair;
        let guide = learns.then(|| Guide::new(scene.bounds.min, scene.bounds.max, GuideConfig::default()));
        Ok(Renderer { scene, settings, camera, film, previous, scratch, group_scratch, guide, reference: Vec::new(), next_update: 1, restir, first_sample: 0 })
    }

    /// Start at sample number `first` instead of zero: this renderer then draws the samples
    /// `first..` of every pixel, the ones a single render would draw after its first `first`.
    /// Several machines that each render their own range of one seed produce films whose sum
    /// ([`Film::merge`]) is the render of all the samples. Call it before the first pass.
    pub fn set_first_sample(&mut self, first: u32) {
        self.first_sample = first.min(MAX_SAMPLES);
    }

    pub fn film(&self) -> &Film {
        &self.film
    }
    pub fn scene(&self) -> &Arc<Scene> {
        &self.scene
    }
    pub fn settings(&self) -> &RenderSettings {
        &self.settings
    }

    /// The learned sampling state, if this render has one.
    pub fn guide(&self) -> Option<&Guide> {
        self.guide.as_ref()
    }

    /// Add `samples` samples to every pixel. Returns `false` when `cancel` was set before the
    /// pass finished; the film then holds what it held before (with guiding or adaptive
    /// splitting: plus the learning passes that had finished).
    pub fn render(&mut self, samples: u32, cancel: &AtomicBool) -> bool {
        let mut left = samples.min(MAX_SAMPLES.saturating_sub(self.first_sample).saturating_sub(self.film.samples));
        if self.guide.is_none() {
            return left == 0 || self.pass(left, cancel);
        }
        // Learning passes end at 1, 2, 4, 8, … samples; each samples from what the passes before
        // it recorded.
        while left > 0 {
            let n = self.next_update.saturating_sub(self.film.samples).clamp(1, left);
            if !self.pass(n, cancel) {
                return false;
            }
            left -= n;
            if self.film.samples >= self.next_update {
                self.next_update = self.next_update.saturating_mul(2);
                if let Some(g) = &mut self.guide {
                    g.update();
                }
                self.reference = sample_magnitude(&self.film);
            }
        }
        true
    }

    fn pass(&mut self, samples: u32, cancel: &AtomicBool) -> bool {
        let (w, h) = (self.film.width as usize, self.film.height as usize);
        let first = self.first_sample + self.film.samples;
        let groups = self.film.light_groups.len();
        // Rows of the group sums: `w × groups` each (one entry per row when there are none, so
        // the rows still pair up with the pixel rows).
        let group_row = (w * groups).max(1);
        self.group_scratch.clear();
        self.group_scratch.resize(group_row * h, [0.0; 3]);
        if let Some(state) = &mut self.restir {
            // One sample at a time: reuse needs the whole image's reservoirs of one sample.
            self.scratch.iter_mut().for_each(|p| *p = PixelSums::default());
            for s in first..first + samples {
                let scratch = crate::restir::Scratch { pixels: &mut self.scratch, groups: &mut self.group_scratch, group_row, group_count: groups };
                crate::restir::run_sample(state, &self.scene, &self.camera, &self.previous, &self.settings, s, scratch, cancel);
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
            }
            return self.commit(samples);
        }
        let (scene, camera, settings, previous) = (&*self.scene, &self.camera, &self.settings, &self.previous);
        let (guide, reference) = (self.guide.as_ref(), &self.reference);
        let z_bits = crate::sampler::z_order_bits(self.film.width, self.film.height);
        self.scratch.par_chunks_mut(w).zip(self.group_scratch.par_chunks_mut(group_row)).enumerate().for_each(|(y, (row, group_sums))| {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            for (x, px) in row.iter_mut().enumerate() {
                let seed = Sampler::pixel_seed(x as u32, y as u32, settings.seed);
                let mut acc = PixelSums::default();
                let gpx = group_sums.get_mut(x * groups..(x + 1) * groups).unwrap_or_default();
                gpx.iter_mut().for_each(|g| *g = [0.0; 3]);
                for s in first..first + samples {
                    let ordered =
                        if settings.pixel_order == PixelOrder::ZCurve { Sampler::z_ordered(x as u32, y as u32, s, z_bits, settings.seed) } else { None };
                    let mut sampler = ordered.unwrap_or_else(|| Sampler::new(seed, s));
                    let jitter = sampler.next2();
                    let lens = sampler.next2();
                    let ndc = Vec2::new((x as f32 + jitter.x) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + jitter.y) / h as f32 * 2.0);
                    let (l, f) = match guide {
                        Some(guide) => {
                            let ctx = GuideContext { guide, reference: reference.get(y * w + x).copied().unwrap_or(0.0), learn: true };
                            radiance_guided(scene, camera.ray(ndc, lens), &mut sampler, &settings.integrator, &ctx)
                        }
                        None => radiance_and_features(scene, camera.ray(ndc, lens), &mut sampler, &settings.integrator),
                    };
                    add_sample(&mut acc, gpx, s, l, camera.white_balance(), &f, ndc, previous, &scene.object_motion, w, h);
                }
                *px = acc;
            }
        });
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.commit(samples)
    }

    /// Add the pass in `scratch` to the film.
    fn commit(&mut self, samples: u32) -> bool {
        let film = &mut self.film;
        let film_groups = film.light_groups.len();
        for (i, add) in self.scratch.iter().enumerate() {
            for k in 0..3 {
                film.sum[i][k] += add.radiance[k];
                film.albedo[i][k] += add.albedo[k];
                film.normal[i][k] += add.normal[k];
                film.odd[i][k] += add.odd[k];
                film.diffuse[i][k] += add.diffuse[k];
                film.specular[i][k] += add.specular[k];
                film.emission[i][k] += add.emission[k];
            }
            for (g, image) in film.light_groups.iter_mut().enumerate() {
                if let (Some(to), Some(from)) = (image.sum.get_mut(i), self.group_scratch.get(i * film_groups + g)) {
                    for k in 0..3 {
                        to[k] += from[k];
                    }
                }
            }
            film.depth[i] += add.depth;
            film.motion[i][0] += add.motion[0];
            film.motion[i][1] += add.motion[1];
            film.luminance_sq[i] += add.luminance_sq;
        }
        self.film.samples += samples;
        true
    }
}

/// How large the samples of each pixel have been: the root of their mean squared luminance,
/// averaged over 5 × 5 pixels and kept above a tenth of the image's mean (so dark pixels do not
/// ask for endless splitting). Empty for an empty film.
fn sample_magnitude(film: &Film) -> Vec<f32> {
    let (w, h) = (film.width as usize, film.height as usize);
    if film.samples == 0 {
        return Vec::new();
    }
    let k = 1.0 / film.samples as f32;
    let lum: Vec<f32> = film.luminance_sq.iter().map(|sq| if sq.is_finite() { (sq * k).max(0.0) } else { 0.0 }).collect();
    let blur = |src: &[f32], horizontal: bool| -> Vec<f32> {
        let mut out = vec![0.0f32; src.len()];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, o) in row.iter_mut().enumerate() {
                let (mut acc, mut n) = (0.0f32, 0.0f32);
                for d in -2i64..=2 {
                    let (xx, yy) = if horizontal { (x as i64 + d, y as i64) } else { (x as i64, y as i64 + d) };
                    if xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h {
                        acc += src.get(yy as usize * w + xx as usize).copied().unwrap_or(0.0);
                        n += 1.0;
                    }
                }
                *o = acc / n.max(1.0);
            }
        });
        out
    };
    let mut out: Vec<f32> = blur(&blur(&lum, true), false).into_iter().map(f32::sqrt).collect();
    let mean = (out.iter().map(|v| f64::from(*v)).sum::<f64>() / out.len().max(1) as f64) as f32;
    if !(mean.is_finite() && mean > 0.0) {
        return Vec::new();
    }
    for v in &mut out {
        *v = if v.is_finite() { v.max(0.1 * mean) } else { mean };
    }
    out
}

/// Render `samples` samples per pixel in one call.
pub fn render_image(scene: Arc<Scene>, settings: RenderSettings, samples: u32) -> Result<Film, SceneError> {
    let mut r = Renderer::new(scene, settings)?;
    r.render(samples, &AtomicBool::new(false));
    Ok(r.film)
}

/// Mean squared error between two images of the same size (over all channels).
pub fn mse(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return f64::INFINITY;
    }
    let mut acc = 0.0f64;
    for (p, q) in a.iter().zip(b) {
        for k in 0..3 {
            let d = f64::from(p[k]) - f64::from(q[k]);
            acc += d * d;
        }
    }
    acc / (a.len() * 3) as f64
}

/// Relative mean squared error: squared error divided by the squared reference (plus a small
/// constant), so dark and bright regions count alike.
pub fn relative_mse(image: &[[f32; 3]], reference: &[[f32; 3]]) -> f64 {
    if image.len() != reference.len() || image.is_empty() {
        return f64::INFINITY;
    }
    let mut acc = 0.0f64;
    for (p, q) in image.iter().zip(reference) {
        for k in 0..3 {
            let (a, b) = (f64::from(p[k]), f64::from(q[k]));
            acc += (a - b) * (a - b) / (b * b + 1e-2);
        }
    }
    acc / (image.len() * 3) as f64
}

/// Mean of every channel of an image.
pub fn mean_rgb(image: &[[f32; 3]]) -> [f64; 3] {
    let mut acc = [0.0f64; 3];
    for p in image {
        for k in 0..3 {
            acc[k] += f64::from(p[k]);
        }
    }
    let n = image.len().max(1) as f64;
    [acc[0] / n, acc[1] / n, acc[2] / n]
}
