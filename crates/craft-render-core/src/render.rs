//! Progressive rendering: a film that accumulates samples and the parallel pass that fills it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::Vec2;
use rayon::prelude::*;

use crate::camera::PreparedCamera;
use crate::guided::{GuideContext, radiance_guided};
use crate::integrator::{IntegratorSettings, radiance_and_features};
use crate::sampler::Sampler;
use crate::sampling::{AdaptiveSampling, Tile};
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
    /// Stop sampling pixels whose noise is low enough (off by default; see [`crate::sampling`]).
    pub adaptive: AdaptiveSampling,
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
        RenderSettings {
            width: 640,
            height: 360,
            integrator: IntegratorSettings::default(),
            seed: 0,
            pixel_order: PixelOrder::ZCurve,
            previous_camera: None,
            adaptive: AdaptiveSampling::OFF,
        }
    }
}

/// Accumulated radiance per pixel, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Film {
    pub width: u32,
    pub height: u32,
    /// Sum of the samples of each pixel (linear RGB).
    pub sum: Vec<[f32; 3]>,
    /// Samples the render has set out to give every pixel. A pixel holds fewer when adaptive
    /// sampling stopped it or a bucket render has not reached it yet; [`Film::counts`] then says
    /// how many. No pixel holds more.
    pub samples: u32,
    /// Samples each pixel holds; empty when every pixel holds [`Film::samples`] (always, unless
    /// adaptive sampling or buckets are used). Every per-pixel mean divides by these.
    pub counts: Vec<u32>,
    /// How many of each pixel's samples have an odd index (its share of [`Film::odd`]); empty
    /// with `counts`, when it is `samples / 2`.
    pub odd_counts: Vec<u32>,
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
    /// Sum of the samples' coverage: 1 for a sample that saw anything but a holdout (the sky
    /// included), 0 for one whose camera ray hit a holdout object. Divided by `samples`, the alpha.
    pub alpha: Vec<f32>,
    /// The object ID ([`Scene::id_of`]) of the first hit of the pixel's sample number 0; 0 where it
    /// hit nothing (or the film does not hold sample 0). Not averaged.
    pub object_id: Vec<u32>,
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
            counts: Vec::new(),
            odd_counts: Vec::new(),
            albedo: vec![[0.0; 3]; n],
            normal: vec![[0.0; 3]; n],
            depth: vec![0.0; n],
            motion: vec![[0.0; 2]; n],
            luminance_sq: vec![0.0; n],
            odd: vec![[0.0; 3]; n],
            alpha: vec![0.0; n],
            object_id: vec![0; n],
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

    /// Samples pixel `i` holds.
    #[inline]
    pub fn count(&self, i: usize) -> u32 {
        if self.counts.is_empty() { self.samples } else { self.counts.get(i).copied().unwrap_or(0) }
    }

    /// How many of pixel `i`'s samples have an odd index.
    #[inline]
    pub fn odd_count(&self, i: usize) -> u32 {
        if self.odd_counts.is_empty() { self.samples / 2 } else { self.odd_counts.get(i).copied().unwrap_or(0) }
    }

    /// One over the samples of pixel `i` (zero without samples).
    #[inline]
    fn inv(&self, i: usize) -> f32 {
        match self.count(i) {
            0 => 0.0,
            n => 1.0 / n as f32,
        }
    }

    /// Samples held by all pixels together.
    pub fn total_samples(&self) -> u64 {
        if self.counts.is_empty() { self.samples as u64 * self.sum.len() as u64 } else { self.counts.iter().map(|c| u64::from(*c)).sum() }
    }

    /// Whether every pixel holds [`Film::samples`] samples.
    pub fn is_uniform(&self) -> bool {
        self.counts.is_empty() || self.counts.iter().all(|c| *c == self.samples)
    }

    /// Set the samples of each pixel and how many of them have an odd index (read back from a
    /// GPU, say). Fails, changing nothing, when the lengths are not one per pixel or a pixel holds
    /// more than [`MAX_SAMPLES`] or more odd samples than samples.
    pub fn set_counts(&mut self, counts: Vec<u32>, odd_counts: Vec<u32>) -> Result<(), SceneError> {
        let n = self.sum.len();
        if counts.len() != n || odd_counts.len() != n || counts.iter().zip(&odd_counts).any(|(c, o)| *c > MAX_SAMPLES || o > c) {
            return Err(SceneError::BadImageSize(self.width, self.height));
        }
        self.counts = counts;
        self.odd_counts = odd_counts;
        self.compact_counts();
        Ok(())
    }

    /// Give every pixel its own count (the uniform ones, when they were implied).
    fn own_counts(&mut self) {
        let n = self.sum.len();
        if self.counts.len() != n || self.odd_counts.len() != n {
            self.counts = vec![self.samples; n];
            self.odd_counts = vec![self.samples / 2; n];
        }
    }

    /// Drop the per-pixel counts when they say what [`Film::samples`] says.
    fn compact_counts(&mut self) {
        let (s, h) = (self.samples, self.samples / 2);
        if self.counts.iter().zip(&self.odd_counts).all(|(c, o)| *c == s && *o == h) {
            self.counts = Vec::new();
            self.odd_counts = Vec::new();
        }
    }

    /// Per-pixel means of `sums` (one value per pixel and channel).
    fn mean_n<const N: usize>(&self, sums: &[[f32; N]]) -> Vec<[f32; N]> {
        sums.iter()
            .enumerate()
            .map(|(i, p)| {
                let k = self.inv(i);
                p.map(|v| v * k)
            })
            .collect()
    }

    /// Mean radiance per pixel (linear RGB).
    pub fn mean(&self) -> Vec<[f32; 3]> {
        self.mean_n(&self.sum)
    }

    /// Per-pixel means of a one-value image (depth, say).
    pub fn mean_scalar(&self, sums: &[f32]) -> Vec<f32> {
        sums.iter().enumerate().map(|(i, v)| v * self.inv(i)).collect()
    }

    /// Per-pixel means of a two-value image (motion).
    pub fn mean_of2(&self, sums: &[[f32; 2]]) -> Vec<[f32; 2]> {
        self.mean_n(sums)
    }

    /// Whether some pixel holds two samples or more.
    pub fn has_two_samples(&self) -> bool {
        if self.counts.is_empty() { self.samples >= 2 } else { self.counts.iter().any(|c| *c >= 2) }
    }

    /// Variance of each pixel's mean luminance, estimated from its samples (zero below two samples).
    pub fn variance(&self) -> Vec<f32> {
        self.sum
            .iter()
            .zip(&self.luminance_sq)
            .enumerate()
            .map(|(i, (s, sq))| {
                let count = self.count(i);
                if count < 2 {
                    return 0.0;
                }
                let n = count as f32;
                let mean = crate::math::luminance(glam::Vec3A::from_array(*s)) / n;
                ((sq / n - mean * mean).max(0.0)) / (n - 1.0)
            })
            .collect()
    }

    /// The means of the two half renderings (even and odd samples), when some pixel has a sample
    /// in each. A pixel without one of the halves gets its mean in both.
    pub fn halves(&self) -> Option<(Vec<[f32; 3]>, Vec<[f32; 3]>)> {
        if self.counts.is_empty() {
            let (n_odd, n_even) = (self.samples / 2, self.samples - self.samples / 2);
            if n_odd == 0 || n_even == 0 {
                return None;
            }
        } else if !(0..self.sum.len()).any(|i| self.odd_count(i) > 0 && self.count(i) > self.odd_count(i)) {
            return None;
        }
        let mut a = Vec::with_capacity(self.sum.len());
        let mut b = Vec::with_capacity(self.sum.len());
        for (i, (s, o)) in self.sum.iter().zip(&self.odd).enumerate() {
            let (n_odd, n_even) = (self.odd_count(i), self.count(i).saturating_sub(self.odd_count(i)));
            if n_odd == 0 || n_even == 0 {
                let k = self.inv(i);
                a.push(s.map(|v| v * k));
                b.push(s.map(|v| v * k));
                continue;
            }
            let (ko, ke) = (1.0 / n_odd as f32, 1.0 / n_even as f32);
            a.push([0, 1, 2].map(|k| (s[k] - o[k]) * ke));
            b.push([o[0] * ko, o[1] * ko, o[2] * ko]);
        }
        Some((a, b))
    }

    /// How many pixels adaptive sampling would still give samples to (all of them when it is off).
    pub fn unconverged(&self, adaptive: &AdaptiveSampling) -> usize {
        if !adaptive.active() {
            return self.sum.len();
        }
        (0..self.sum.len())
            .into_par_iter()
            .filter(|&i| {
                let (s, o, q) = (self.sum.get(i), self.odd.get(i), self.luminance_sq.get(i));
                match (s, o, q) {
                    (Some(s), Some(o), Some(q)) => !adaptive.converged(self.count(i), self.odd_count(i), *s, *o, *q),
                    _ => false,
                }
            })
            .count()
    }

    /// [`Film::unconverged`] over the pixels of `region` only (the whole film for `None`): a
    /// region render leaves the pixels outside it without samples, and they must not keep it
    /// going.
    pub fn unconverged_in(&self, adaptive: &AdaptiveSampling, region: Option<Tile>) -> usize {
        let Some(r) = region.map(|r| r.clipped(self.width, self.height)) else { return self.unconverged(adaptive) };
        if !adaptive.active() {
            return r.width as usize * r.height as usize;
        }
        let w = self.width as usize;
        (r.y as usize..(r.y + r.height) as usize)
            .into_par_iter()
            .map(|y| {
                (r.x as usize..(r.x + r.width) as usize)
                    .filter(|&x| {
                        let i = y * w + x;
                        match (self.sum.get(i), self.odd.get(i), self.luminance_sq.get(i)) {
                            (Some(s), Some(o), Some(q)) => !adaptive.converged(self.count(i), self.odd_count(i), *s, *o, *q),
                            _ => false,
                        }
                    })
                    .count()
            })
            .sum()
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
                && f.alpha.len() == n
                && f.object_id.len() == n
                && f.diffuse.len() == n
                && f.specular.len() == n
                && f.emission.len() == n
                && (f.counts.is_empty() || f.counts.len() == n)
                && (f.odd_counts.is_empty() || f.odd_counts.len() == n)
                && f.counts.is_empty() == f.odd_counts.is_empty()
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
        for (a, b) in self.alpha.iter_mut().zip(&other.alpha) {
            *a += *b;
        }
        // Only the film holding sample 0 has IDs; the others hold zeros.
        for (a, b) in self.object_id.iter_mut().zip(&other.object_id) {
            if *a == 0 {
                *a = *b;
            }
        }
        if !self.counts.is_empty() || !other.counts.is_empty() {
            self.own_counts();
            for i in 0..n {
                let (c, o) = (other.count(i), other.odd_count(i));
                if let (Some(a), Some(b)) = (self.counts.get_mut(i), self.odd_counts.get_mut(i)) {
                    *a = a.saturating_add(c).min(MAX_SAMPLES);
                    *b = b.saturating_add(o).min(*a);
                }
            }
            self.samples += other.samples;
            self.compact_counts();
        } else {
            self.samples += other.samples;
        }
        Ok(())
    }

    /// A feature image divided by each pixel's sample count.
    pub fn mean_of(&self, sums: &[[f32; 3]]) -> Vec<[f32; 3]> {
        self.mean_n(sums)
    }

    /// The image as 8-bit sRGB with opaque alpha, after scaling by `2^exposure`.
    pub fn to_srgb8(&self, exposure: f32) -> Vec<u8> {
        Film::image_to_srgb8(&self.mean(), exposure)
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
    /// The camera when the shutter opens and closes, when it moves in between.
    shutter: Option<[PreparedCamera; 2]>,
    /// Number of the first sample this renderer draws (see [`Renderer::set_first_sample`]).
    first_sample: u32,
    /// Adaptive sampling as this render applies it (off with resampled direct lighting, whose
    /// passes need every pixel).
    adaptive: AdaptiveSampling,
    /// Pixels adaptive sampling still gives samples to, after the last pass.
    unconverged: usize,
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
    alpha: f32,
    /// The object ID of sample 0, when this pass drew it.
    object_id: Option<u32>,
    diffuse: [f32; 3],
    specular: [f32; 3],
    emission: [f32; 3],
    /// Samples added, and how many of them have an odd index.
    count: u32,
    odd_count: u32,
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
    scene: &Scene,
    w: usize,
    h: usize,
) {
    let object_motion = &scene.object_motion;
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
    acc.count += 1;
    acc.odd_count += index & 1;
    let lum = crate::math::luminance(l);
    acc.luminance_sq += lum * lum;
    acc.depth += f.depth;
    if !f.matte {
        acc.alpha += 1.0;
    }
    if index == 0 {
        acc.object_id = Some(f.object.map_or(0, |o| scene.id_of(o)));
    }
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
        // Camera rays carry the cone of one pixel, so image maps seen small read smaller mip
        // levels (the GPU kernel takes the same cone from the camera it is given).
        let mut settings = settings;
        settings.integrator.primary_cone = camera.pixel_cone(settings.height);
        let scratch = vec![PixelSums::default(); film.sum.len()];
        // Without a previous camera, moving objects still move against the camera that stayed.
        let previous = settings
            .previous_camera
            .or_else(|| (!scene.object_motion.is_empty()).then_some(scene.camera))
            .map(|c| c.prepare(settings.width as f32 / settings.height as f32));
        // The guided and resampling estimators do not trace hair fibres or media, so a scene with either
        // uses the plain one.
        // Nor do they trace at a moment of the shutter: a scene with motion blur uses the plain one
        // too, and the cel-shading style traces first surfaces only, with the plain estimator.
        let no_hair = scene.curves.is_empty() && scene.media.is_empty() && !scene.has_motion() && settings.integrator.toon.is_none();
        let shutter = scene.shutter_cameras.map(|c| c.map(|c| c.prepare(settings.width as f32 / settings.height as f32)));
        let restir = (no_hair && settings.integrator.restir.active(&settings.integrator, film.sum.len()))
            .then(|| crate::restir::RestirState::new(settings.width, settings.height));
        // Learned sampling and resampled direct lighting are separate estimators; the latter wins.
        let learns = (settings.integrator.guiding || settings.integrator.adaptive_splitting) && restir.is_none() && no_hair;
        let guide = learns.then(|| Guide::new(scene.bounds.min, scene.bounds.max, GuideConfig::default()));
        let adaptive = if restir.is_some() { AdaptiveSampling::OFF } else { settings.adaptive.clamped() };
        let unconverged = film.sum.len();
        Ok(Renderer {
            scene,
            settings,
            camera,
            shutter,
            film,
            previous,
            scratch,
            group_scratch,
            guide,
            reference: Vec::new(),
            next_update: 1,
            restir,
            first_sample: 0,
            adaptive,
            unconverged,
        })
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
            return left == 0 || self.pass(None, left, cancel);
        }
        // Learning passes end at 1, 2, 4, 8, … samples; each samples from what the passes before
        // it recorded.
        while left > 0 {
            let n = self.next_update.saturating_sub(self.film.samples).clamp(1, left);
            if !self.pass(None, n, cancel) {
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

    /// Whether adaptive sampling has stopped every pixel: more passes add nothing.
    pub fn converged(&self) -> bool {
        self.adaptive.active() && self.unconverged == 0
    }

    /// Pixels that still take samples (all of them without adaptive sampling).
    pub fn unconverged(&self) -> usize {
        self.unconverged
    }

    /// Adaptive sampling as this render applies it.
    pub fn adaptive(&self) -> AdaptiveSampling {
        self.adaptive
    }

    /// Whether this render can go bucket by bucket: learned sampling and resampled direct light
    /// need whole-image passes, so they render progressively instead.
    pub fn renders_buckets(&self) -> bool {
        self.guide.is_none() && self.restir.is_none()
    }

    /// Render `samples` samples of every pixel bucket by bucket, in the order of `tiles` (from
    /// [`crate::sampling::buckets`]): each bucket is finished before the next starts. Every pixel
    /// draws the samples it would draw in [`Renderer::render`], and a single pass adds them in the
    /// same order, so the film is the one `render(samples)` makes. `on_tile` sees the film after
    /// each bucket with its index, and stops the render by returning `false`; the film then
    /// holds the finished buckets (its counts say which pixels have their samples). Returns
    /// whether every bucket was rendered. A render that cannot go
    /// by buckets ([`Renderer::renders_buckets`]) renders the whole image as one bucket.
    pub fn render_buckets(&mut self, samples: u32, tiles: &[Tile], cancel: &AtomicBool, on_tile: &mut dyn FnMut(&Film, usize) -> bool) -> bool {
        if !self.renders_buckets() {
            let done = self.render(samples, cancel);
            return done && on_tile(&self.film, tiles.len().saturating_sub(1));
        }
        let left = samples.min(MAX_SAMPLES.saturating_sub(self.first_sample).saturating_sub(self.film.samples));
        if left == 0 {
            return true;
        }
        // The film is given its samples up front; the pixels of buckets not rendered yet hold
        // fewer, as their counts say.
        self.film.own_counts();
        self.film.samples += left;
        let mut finished = true;
        for (k, tile) in tiles.iter().enumerate() {
            let tile = tile.clipped(self.film.width, self.film.height);
            if tile.is_empty() {
                continue;
            }
            if !self.pass(Some(tile), left, cancel) || !on_tile(&self.film, k) {
                finished = false;
                break;
            }
        }
        self.film.compact_counts();
        self.unconverged = self.film.unconverged(&self.adaptive);
        finished
    }

    /// Render `samples` more samples of the pixels inside `region` only; the pixels outside it
    /// take none (their counts stay where they are, zero in a fresh film). [`Film::samples`]
    /// rises by `samples`, as in a bucket render, and the counts say which pixels hold them. A
    /// region that covers the whole film, is empty, or a render that cannot go by buckets
    /// ([`Renderer::renders_buckets`]: guiding and resampled light need whole-image passes)
    /// renders every pixel, as [`Renderer::render`] does. Each pixel draws the samples it would
    /// draw in a whole-image render, so the region's pixels match that render. Returns `false`
    /// when cancelled.
    pub fn render_region(&mut self, samples: u32, region: Tile, cancel: &AtomicBool) -> bool {
        let region = region.clipped(self.film.width, self.film.height);
        let whole = region.x == 0 && region.y == 0 && region.width == self.film.width && region.height == self.film.height;
        if whole || region.is_empty() || !self.renders_buckets() {
            return self.render(samples, cancel);
        }
        let left = samples.min(MAX_SAMPLES.saturating_sub(self.first_sample).saturating_sub(self.film.samples));
        if left == 0 {
            return true;
        }
        self.film.own_counts();
        self.film.samples += left;
        let done = self.pass(Some(region), left, cancel);
        self.film.compact_counts();
        self.unconverged = self.film.unconverged_in(&self.adaptive, Some(region));
        done
    }

    /// Add up to `samples` samples to each pixel of `region` (every pixel for `None`): adaptive
    /// sampling may stop a pixel before. Each pixel draws its next samples in order, from the
    /// count it holds.
    fn pass(&mut self, region: Option<Tile>, samples: u32, cancel: &AtomicBool) -> bool {
        let (w, h) = (self.film.width as usize, self.film.height as usize);
        let groups = self.film.light_groups.len();
        // Rows of the group sums: `w × groups` each (one entry per row when there are none, so
        // the rows still pair up with the pixel rows).
        let group_row = (w * groups).max(1);
        self.group_scratch.clear();
        self.group_scratch.resize(group_row * h, [0.0; 3]);
        if let Some(state) = &mut self.restir {
            let first = self.first_sample + self.film.samples;
            // One sample at a time: reuse needs the whole image's reservoirs of one sample.
            self.scratch.iter_mut().for_each(|p| *p = PixelSums::default());
            for s in first..first + samples {
                let scratch = crate::restir::Scratch { pixels: &mut self.scratch, groups: &mut self.group_scratch, group_row, group_count: groups };
                crate::restir::run_sample(state, &self.scene, &self.camera, &self.previous, &self.settings, s, scratch, cancel);
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
            }
            return self.commit(None, samples);
        }
        let region = region.unwrap_or(Tile { x: 0, y: 0, width: self.film.width, height: self.film.height }).clipped(self.film.width, self.film.height);
        let (scene, camera, settings, previous, film, adaptive) = (&*self.scene, &self.camera, &self.settings, &self.previous, &self.film, self.adaptive);
        let (guide, reference) = (self.guide.as_ref(), &self.reference);
        // Motion blur: every sample is traced at its own moment of the shutter.
        let (timed, shutter) = (scene.has_motion(), self.shutter);
        let z_bits = crate::sampler::z_order_bits(self.film.width, self.film.height);
        let first_sample = self.first_sample;
        let rows = region.y as usize..(region.y + region.height) as usize;
        let cols = region.x as usize..(region.x + region.width) as usize;
        self.scratch.par_chunks_mut(w).zip(self.group_scratch.par_chunks_mut(group_row)).enumerate().filter(|(y, _)| rows.contains(y)).for_each(
            |(y, (row, group_sums))| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                for (x, px) in row.iter_mut().enumerate() {
                    if !cols.contains(&x) {
                        continue;
                    }
                    let i = y * w + x;
                    let seed = Sampler::pixel_seed(x as u32, y as u32, settings.seed);
                    let mut acc = PixelSums::default();
                    let gpx = group_sums.get_mut(x * groups..(x + 1) * groups).unwrap_or_default();
                    // The pixel's own next sample: the same as the image's unless adaptive sampling
                    // stopped it or a bucket render has not reached it.
                    let start = first_sample + film.count(i);
                    let held = (film.count(i), film.odd_count(i));
                    let sums = (
                        film.sum.get(i).copied().unwrap_or_default(),
                        film.odd.get(i).copied().unwrap_or_default(),
                        film.luminance_sq.get(i).copied().unwrap_or(0.0),
                    );
                    for s in start..start + samples {
                        if adaptive.active() {
                            let add = |a: [f32; 3], b: [f32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
                            if adaptive.converged(
                                held.0 + acc.count,
                                held.1 + acc.odd_count,
                                add(sums.0, acc.radiance),
                                add(sums.1, acc.odd),
                                sums.2 + acc.luminance_sq,
                            ) {
                                break;
                            }
                        }
                        let ordered =
                            if settings.pixel_order == PixelOrder::ZCurve { Sampler::z_ordered(x as u32, y as u32, s, z_bits, settings.seed) } else { None };
                        let mut sampler = ordered.unwrap_or_else(|| Sampler::new(seed, s));
                        if timed {
                            sampler.draw_time();
                        }
                        let jitter = sampler.next2();
                        let lens = sampler.next2();
                        let ndc = Vec2::new((x as f32 + jitter.x) / w as f32 * 2.0 - 1.0, 1.0 - (y as f32 + jitter.y) / h as f32 * 2.0);
                        let ray = match &shutter {
                            Some([open, close]) => open.lerp(close, sampler.time()).ray(ndc, lens),
                            None => camera.ray(ndc, lens),
                        };
                        let (l, f) = match guide {
                            Some(guide) => {
                                let ctx = GuideContext { guide, reference: reference.get(i).copied().unwrap_or(0.0), learn: true };
                                radiance_guided(scene, ray, &mut sampler, &settings.integrator, &ctx)
                            }
                            None => radiance_and_features(scene, ray, &mut sampler, &settings.integrator),
                        };
                        add_sample(&mut acc, gpx, s, l, camera.white_balance(), &f, ndc, previous, scene, w, h);
                    }
                    *px = acc;
                }
            },
        );
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let whole = region.width == self.film.width && region.height == self.film.height;
        self.commit((!whole).then_some(region), samples)
    }

    /// Add the pass in `scratch` (over `region`, or every pixel) to the film; a whole-image pass
    /// raises [`Film::samples`] by `samples`.
    fn commit(&mut self, region: Option<Tile>, samples: u32) -> bool {
        let w = self.film.width as usize;
        let all = Tile { x: 0, y: 0, width: self.film.width, height: self.film.height };
        let r = region.unwrap_or(all);
        let (rows, cols) = (r.y as usize..(r.y + r.height) as usize, r.x as usize..(r.x + r.width) as usize);
        // Every pixel took every sample of a whole-image pass: the counts stay implied.
        let uniform = region.is_none() && self.film.counts.is_empty() && self.scratch.iter().all(|p| p.count == samples);
        if !uniform {
            self.film.own_counts();
        }
        let film = &mut self.film;
        let film_groups = film.light_groups.len();
        for y in rows {
            for x in cols.clone() {
                let i = y * w + x;
                let Some(add) = self.scratch.get(i) else { continue };
                if let (Some(sum), Some(albedo), Some(normal), Some(odd), Some(diffuse), Some(specular), Some(emission)) = (
                    film.sum.get_mut(i),
                    film.albedo.get_mut(i),
                    film.normal.get_mut(i),
                    film.odd.get_mut(i),
                    film.diffuse.get_mut(i),
                    film.specular.get_mut(i),
                    film.emission.get_mut(i),
                ) {
                    for k in 0..3 {
                        sum[k] += add.radiance[k];
                        albedo[k] += add.albedo[k];
                        normal[k] += add.normal[k];
                        odd[k] += add.odd[k];
                        diffuse[k] += add.diffuse[k];
                        specular[k] += add.specular[k];
                        emission[k] += add.emission[k];
                    }
                }
                for (g, image) in film.light_groups.iter_mut().enumerate() {
                    if let (Some(to), Some(from)) = (image.sum.get_mut(i), self.group_scratch.get(i * film_groups + g)) {
                        for k in 0..3 {
                            to[k] += from[k];
                        }
                    }
                }
                if let Some(d) = film.depth.get_mut(i) {
                    *d += add.depth;
                }
                if let Some(m) = film.motion.get_mut(i) {
                    m[0] += add.motion[0];
                    m[1] += add.motion[1];
                }
                if let Some(q) = film.luminance_sq.get_mut(i) {
                    *q += add.luminance_sq;
                }
                if let Some(a) = film.alpha.get_mut(i) {
                    *a += add.alpha;
                }
                if let (Some(id), Some(slot)) = (add.object_id, film.object_id.get_mut(i)) {
                    *slot = id;
                }
                if !uniform && let (Some(c), Some(o)) = (film.counts.get_mut(i), film.odd_counts.get_mut(i)) {
                    *c += add.count;
                    *o += add.odd_count;
                }
            }
        }
        if region.is_none() {
            self.film.samples += samples;
            if !uniform {
                self.film.compact_counts();
            }
            if self.adaptive.active() {
                self.unconverged = self.film.unconverged(&self.adaptive);
            }
        }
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
    let lum: Vec<f32> = film.mean_scalar(&film.luminance_sq).into_iter().map(|sq| if sq.is_finite() { sq.max(0.0) } else { 0.0 }).collect();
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
