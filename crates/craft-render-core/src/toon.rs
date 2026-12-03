//! Cel shading: a render style that draws surfaces in a few flat tones instead of light transport.
//!
//! Each light's term at the first surface is the cosine between the shading normal and the
//! direction to the light, times the light's visibility, cut into `bands` steps (Lake et al.,
//! "Stylized Rendering Techniques for Scalable Real-Time 3D Animation", NPAR 2000, describe the
//! idea: a lookup of N·L into a few flat tones). The step replaces the cosine of a Lambertian
//! surface, so a surface facing a light straight on is as bright as it is in the physically based
//! style. One light is chosen per sample exactly as next-event estimation chooses it, and its
//! banded term divided by the choice's density, so the image converges to the sum of every
//! light's banded term (lights with an area average theirs over the light). The sky and
//! panoramas light surfaces flatly, by their radiance in the direction of the normal.
//!
//! The style has no bounces: what a surface shows is its base colour under the banded lights,
//! plus an optional rim; emitters and the background are seen as they are. Smoke, fog and fire
//! are not traced in this style, and glass is drawn as an opaque surface of its base colour.
//!
//! The GPU kernel (`craft-render-gpu`, `toon_radiance` in `pathtrace.wgsl`) runs the same steps
//! and draws the same random numbers.

use craft_render_bvh::Ray;
use glam::Vec3A;

use crate::integrator::{Features, IntegratorSettings, LightParts, shading_frame};
use crate::math::{Rgb, sanitize};
use crate::sampler::Sampler;
use crate::scene::Scene;

/// Most lit bands.
pub const MAX_BANDS: u32 = 16;

/// Where on `1 − N·V` the rim starts (before softness).
pub const RIM_EDGE: f32 = 0.65;

/// Cut-outs a camera ray passes before it gives up (as the physically based style).
const MAX_PASSES: u32 = 256;

/// The cel-shading style's settings. Every value is clamped by [`ToonSettings::sanitized`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToonSettings {
    /// Lit tones between the shadow tone and full light (1 to [`MAX_BANDS`]).
    pub bands: u32,
    /// Width of the blend between two tones, as a share of a band (0: hard steps, 1: smooth).
    pub softness: f32,
    /// Brightness of the shadow tone: surfaces turned away from a light or shadowed from it
    /// (0 to 1 of full light).
    pub shadow: f32,
    /// Brightness of a rim of the base colour where the surface turns away from the camera
    /// (0: none, up to 4).
    pub rim: f32,
}

impl Default for ToonSettings {
    /// Two lit tones over a shadow tone of 0.35: the same three tones as the viewport's Toon look.
    fn default() -> Self {
        ToonSettings { bands: 2, softness: 0.05, shadow: 0.35, rim: 0.0 }
    }
}

/// `x` brought into `lo..=hi`; not a number becomes `fallback`.
fn clamp_or(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

/// Hermite step from 0 at `edge0` to 1 at `edge1`; a hard step at `edge0` when they meet.
#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x > edge0 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl ToonSettings {
    /// The settings with every number put in its range.
    pub fn sanitized(self) -> ToonSettings {
        let d = ToonSettings::default();
        ToonSettings {
            bands: self.bands.clamp(1, MAX_BANDS),
            softness: clamp_or(self.softness, 0.0, 1.0, d.softness),
            shadow: clamp_or(self.shadow, 0.0, 1.0, d.shadow),
            rim: clamp_or(self.rim, 0.0, 4.0, d.rim),
        }
    }

    /// The tone for a light term `x` (N·L times visibility, 0 to 1): the shadow tone at 0, full
    /// light at 1, and `bands` flat steps between, each step blended over `softness` of a band.
    /// Call it on sanitized settings.
    pub fn tone(&self, x: f32) -> f32 {
        let bands = self.bands.max(1) as f32;
        let t = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 } * bands;
        let i = t.floor();
        let steps = (i + smoothstep(0.0, self.softness, t - i)).min(bands);
        self.shadow + (1.0 - self.shadow) * (steps / bands)
    }

    /// How much rim a surface shows where the view meets it at `n_dot_v` (0 to 1).
    pub fn rim_amount(&self, n_dot_v: f32) -> f32 {
        if self.rim <= 0.0 {
            return 0.0;
        }
        let r = 1.0 - n_dot_v.clamp(0.0, 1.0);
        let half = self.softness * 0.25;
        self.rim * smoothstep(RIM_EDGE - half, RIM_EDGE + half, r)
    }
}

/// One camera ray in the cel-shading style: the colour it sees and the features of its first
/// surface (as [`crate::integrator::radiance_and_features`] returns them). The banded light is
/// the diffuse light pass; emitters and the background are the emission pass.
pub fn radiance(scene: &Scene, mut ray: Ray, sampler: &mut Sampler, cfg: &IntegratorSettings, toon: &ToonSettings) -> (Rgb, Features) {
    let toon = toon.sanitized();
    let mut features = Features::default();
    let mut parts = LightParts::default();
    let mut passes = 0u32;
    loop {
        let tri = scene.accel.intersect(&ray);
        let fibre = if scene.curves.is_empty() { None } else { scene.intersect_curves(&ray, tri.map_or(f32::INFINITY, |h| h.t)) };
        if let Some((set, fh)) = fibre {
            let Some(curves) = scene.curves.get(set) else { break };
            let base = Vec3A::from_array(curves.params.sigma_a.to_array().map(|s| (-s).exp()));
            features = Features { albedo: base, normal: fh.frame.normal, depth: fh.t, position: Some(fh.p), ..Features::default() };
            let n = if fh.frame.normal.dot(-ray.dir) < 0.0 { -fh.frame.normal } else { fh.frame.normal };
            let lit = direct(scene, fh.p, n, sampler, cfg, &toon, |wi, distance| !scene.occluded_from_fibre(&fh, wi, distance));
            parts.diffuse = sanitize(base * lit + base * toon.rim_amount(n.dot(-ray.dir)));
            break;
        }
        let Some(hit) = tri else {
            features.albedo = scene.lights.environment_radiance(ray.dir).min(Vec3A::ONE);
            let (sun, sun_pdf) = scene.lights.sun_radiance(ray.dir);
            if sun_pdf > 0.0 {
                parts.emission += sanitize(sun);
            }
            if scene.lights.has_environment() {
                parts.emission += sanitize(scene.lights.environment_radiance(ray.dir));
            }
            break;
        };
        let Some(mut sf) = scene.surface(&hit, &ray) else { break };
        let Some(material) = scene.material(sf.material) else { break };
        if material.has_cutouts() && passes < MAX_PASSES {
            let opacity = material.opacity(sf.uv, &scene.textures);
            if opacity < 1.0 && sampler.next1() >= opacity {
                passes += 1;
                ray = Scene::spawn(sf.p, sf.ng, ray.dir, f32::INFINITY);
                continue;
            }
        }
        if let Some(le) = scene.lights.emitted(hit.prim, sf.front) {
            parts.emission += sanitize(le);
        }
        shading_frame(scene, material, hit.prim, &mut sf);
        let base = material.params(sf.uv, &scene.textures).base;
        features = Features {
            albedo: base,
            normal: sf.frame.n,
            depth: hit.t,
            position: Some(sf.p),
            object: scene.tri_object.get(hit.prim as usize).copied(),
            ..Features::default()
        };
        let n = sf.frame.n;
        // A light below the real surface is in shadow whatever the shading normal says.
        let visible = |wi: Vec3A, distance| sf.ng.dot(wi) > 0.0 && !scene.occluded(sf.p, sf.ng, wi, distance);
        let lit = direct(scene, sf.p, n, sampler, cfg, &toon, visible);
        parts.diffuse = sanitize(base * lit + base * toon.rim_amount(n.dot(-ray.dir)));
        break;
    }
    features.light = parts;
    (parts.diffuse + parts.emission, features)
}

/// The light at `p` with shading normal `n`. The surroundings (the sky, a panorama) light it
/// flatly by their radiance in the direction of `n`, without bands or shadows: averaged over the
/// sphere, banded sky light would only blur the bands into a gradient. One of the other lights is
/// chosen as next-event estimation chooses it, the surroundings left out of the choice:
/// its radiance times its tone over π, divided by the density of the choice. `visible` says
/// whether the light is seen along a direction up to a distance (it runs only for lights in
/// front of `n`).
fn direct(
    scene: &Scene,
    p: Vec3A,
    n: Vec3A,
    sampler: &mut Sampler,
    cfg: &IntegratorSettings,
    toon: &ToonSettings,
    visible: impl Fn(Vec3A, f32) -> bool,
) -> Rgb {
    let lights = &scene.lights;
    let ambient = if lights.has_environment() { sanitize(lights.environment_radiance(n)) } else { Vec3A::ZERO };
    if lights.is_empty() {
        return ambient;
    }
    let pick = sampler.next1();
    let u = sampler.next2();
    // The surroundings are the last entry of the choice: choose among the others only, by
    // squeezing `pick` below the surroundings' share and dividing that share out of the density
    // (choosing them would add nothing and leave the other lights noisier).
    let rest = 1.0 - if lights.has_environment() { lights.pmf(lights.selection_cdf().len().saturating_sub(1)) } else { 0.0 };
    if rest.is_nan() || rest <= 1e-6 {
        return ambient;
    }
    let Some((entry, pmf)) = lights.pick(p, pick * rest, cfg.light_sampling) else { return ambient };
    // Entries past the emitters and the analytic lights are the surroundings (rounding only).
    if entry as usize >= lights.emissive.len() + lights.analytic.len() {
        return ambient;
    }
    let Some(lp) = lights.point(&scene.positions, entry, p, u) else { return ambient };
    let pdf = pmf / rest * lp.density * lp.to_solid;
    // A NaN density is no sample either.
    if pdf.is_nan() || pdf <= 0.0 {
        return ambient;
    }
    let cos = n.dot(lp.wi);
    let x = if cos > 0.0 && visible(lp.wi, lp.distance) { cos } else { 0.0 };
    ambient + sanitize(lp.contrib * lp.to_solid * (toon.tone(x) / (std::f32::consts::PI * pdf)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_step_through_the_bands() {
        let t = ToonSettings { bands: 2, softness: 0.0, shadow: 0.35, rim: 0.0 };
        assert_eq!(t.tone(0.0), 0.35, "facing away or shadowed is the shadow tone");
        assert!((t.tone(0.2) - 0.675).abs() < 1e-6 && (t.tone(0.49) - 0.675).abs() < 1e-6);
        assert!((t.tone(0.51) - 1.0).abs() < 1e-6 && (t.tone(1.0) - 1.0).abs() < 1e-6);
        // More bands: every tone is one of `bands + 1` levels.
        let five = ToonSettings { bands: 5, ..t };
        let levels: std::collections::BTreeSet<u32> = (0..=1000).map(|i| (five.tone(i as f32 / 1000.0) * 1e4).round() as u32).collect();
        assert_eq!(levels.len(), 6);
        // Softness blends each step without leaving the range or going backwards.
        let soft = ToonSettings { softness: 0.5, ..five };
        let mut last = 0.0;
        for i in 0..=1000 {
            let v = soft.tone(i as f32 / 1000.0);
            assert!(v >= last - 1e-6 && (0.35..=1.0).contains(&v));
            last = v;
        }
        assert!(soft.tone(0.21) > soft.tone(0.2) + 1e-4, "inside a blend the tone rises smoothly");
    }

    #[test]
    fn hostile_settings_are_clamped() {
        let t = ToonSettings { bands: 0, softness: f32::NAN, shadow: -3.0, rim: f32::INFINITY }.sanitized();
        assert_eq!((t.bands, t.shadow, t.rim), (1, 0.0, ToonSettings::default().rim));
        assert_eq!(t.softness, ToonSettings::default().softness);
        assert_eq!(ToonSettings { bands: 9999, ..t }.sanitized().bands, MAX_BANDS);
        assert_eq!(t.tone(f32::NAN), 0.0);
        assert_eq!(ToonSettings { rim: 2.0, softness: 0.0, ..t }.rim_amount(0.1), 2.0);
        assert_eq!(ToonSettings { rim: 2.0, softness: 0.0, ..t }.rim_amount(0.9), 0.0);
    }
}
