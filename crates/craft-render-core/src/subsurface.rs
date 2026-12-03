//! Light inside translucent objects: random-walk subsurface scattering.
//!
//! A surface with a subsurface weight sends part of the light under its interface into the
//! object instead of reflecting it diffusely. Inside, the object is a homogeneous medium bounded
//! by its own mesh; the light takes a random walk through it, scattering at distances drawn from
//! the medium's coefficients, until it reaches the surface again and leaves (or is absorbed).
//!
//! - The walk and the mapping from a colour and a distance to the medium's coefficients follow
//!   Chiang, Kutz and Burley, "Practical and Controllable Subsurface Scattering for Production Path
//!   Tracing", SIGGRAPH 2016 Talks: the colour is the albedo the object shows under even light,
//!   inverted to the single-scattering albedo by the paper's fitted formula, and the distance is the
//!   mean free path.
//! - Anisotropic scattering keeps the look of the isotropic medium by similarity: the reduced
//!   scattering coefficient `σs (1 − g)` is what the colour and distance set (Wrenninge, Villemin and
//!   Hery, "Path Traced Subsurface Scattering using Anisotropic Phase Functions and
//!   Non-Exponential Free Flights", Pixar Technical Memo 17-07, 2017; the similarity relation is
//!   older, see Wyman, Patterson and Viskanta 1989).
//! - Free flights in a medium whose coefficients differ by colour channel are drawn for one channel
//!   chosen in proportion to the path's throughput and weighted by the average density over the
//!   three (one-sample multiple importance sampling over the channels, as in the spectral tracking
//!   of Kutz, Habel, Li and Novák 2017 which [`crate::medium`] also uses). The scattering direction
//!   is [`crate::medium`]'s Henyey–Greenstein phase function.
//! - Where the walk meets the surface, the interface reflects it back in by the exact Fresnel
//!   reflectance at that angle (total internal reflection included); light that passes leaves in a
//!   cosine-distributed direction, so the exit point is a diffuse vertex that next-event estimation
//!   can light. Light enters the same way, as a diffuse transmission lobe of the surface.
//!
//! A walk takes at most [`MAX_WALK_STEPS`] steps; light still inside after that counts as
//! absorbed. An object that is not closed lets walks wander off until that bound ends them.

use craft_render_bvh::Ray;
use glam::{Vec2, Vec3, Vec3A};

use crate::bsdf::fresnel_dielectric;
use crate::integrator::{IntegratorSettings, Strategy};
use crate::math::{Frame, INV_PI, Rgb, cosine_hemisphere, power_heuristic, sanitize};
use crate::medium::{self, Rng};
use crate::sampler::Sampler;
use crate::scene::Scene;

/// Most scattering events and internal reflections one walk takes.
pub const MAX_WALK_STEPS: u32 = 512;
/// Shortest mean free path, in scene units.
pub const MIN_RADIUS: f32 = 1e-6;
/// Longest mean free path, in scene units.
pub const MAX_RADIUS: f32 = 1e6;
/// Largest magnitude of the anisotropy (a phase function closer to ±1 is nearly a delta).
pub const MAX_ANISOTROPY: f32 = 0.95;

/// The single-scattering albedo whose medium shows the multiple-scattering albedo `color` (one
/// channel), by the fit of Chiang et al. 2016.
#[inline]
pub fn albedo_from_color(color: f32) -> f32 {
    let a = if color.is_finite() { color.clamp(0.0, 1.0) } else { 0.0 };
    let s = 4.097_12 + 4.208_63 * a - (9.592_17 + 41.680_8 * a + 17.712_6 * a * a).sqrt();
    (1.0 - s * s).clamp(0.0, 1.0)
}

/// The inverse of [`albedo_from_color`]: the colour a medium of single-scattering albedo `albedo`
/// shows (by bisection; the fit rises steadily from 0 to 1).
pub fn color_from_albedo(albedo: f32) -> f32 {
    let target = if albedo.is_finite() { albedo.clamp(0.0, 1.0) } else { 0.0 };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if albedo_from_color(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// A homogeneous medium inside an object, per scene unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    pub scattering: Rgb,
    /// Scattering plus absorption; every channel above zero.
    pub extinction: Rgb,
    /// Mean cosine of the Henyey–Greenstein phase function.
    pub anisotropy: f32,
}

impl Coefficients {
    /// The medium that shows `color` under even light and whose light travels `radius × scale`
    /// (per channel) before it scatters, with the phase function `anisotropy`. Every input is
    /// clamped to its range; non-numbers become safe values.
    pub fn from_color(color: Vec3, radius: f32, scale: Vec3, anisotropy: f32) -> Coefficients {
        let g = if anisotropy.is_finite() { anisotropy.clamp(-MAX_ANISOTROPY, MAX_ANISOTROPY) } else { 0.0 };
        let radius = if radius.is_finite() { radius.clamp(MIN_RADIUS, MAX_RADIUS) } else { 1.0 };
        let channel = |k: usize| {
            let s = scale[k];
            let s = if s.is_finite() { s.clamp(0.0, MAX_RADIUS) } else { 1.0 };
            let d = (radius * s).clamp(MIN_RADIUS, MAX_RADIUS);
            let albedo = albedo_from_color(color[k]);
            // The reduced medium has extinction 1/d; forward scattering needs more scattering.
            let (reduced, absorb) = (albedo / d, (1.0 - albedo) / d);
            let scatter = reduced / (1.0 - g);
            (scatter, scatter + absorb)
        };
        let (r, gr, b) = (channel(0), channel(1), channel(2));
        Coefficients { scattering: Vec3A::new(r.0, gr.0, b.0), extinction: Vec3A::new(r.1, gr.1, b.1).max(Vec3A::splat(1.0 / MAX_RADIUS)), anisotropy: g }
    }

    /// A medium given by its coefficients per scene unit (clamped as [`Coefficients::from_color`]
    /// clamps): what a measured substance provides.
    pub fn from_measured(scattering: Vec3, absorption: Vec3, anisotropy: f32) -> Coefficients {
        let g = if anisotropy.is_finite() { anisotropy.clamp(-MAX_ANISOTROPY, MAX_ANISOTROPY) } else { 0.0 };
        let clean = |v: Vec3| Vec3A::from(v.to_array().map(|x| if x.is_finite() { x.clamp(0.0, 1.0 / MIN_RADIUS) } else { 0.0 }));
        let scattering = clean(scattering);
        Coefficients { scattering, extinction: (scattering + clean(absorption)).max(Vec3A::splat(1.0 / MAX_RADIUS)), anisotropy: g }
    }
}

/// Where a walk left the object.
#[derive(Clone, Copy, Debug)]
pub struct Exit {
    pub p: Vec3A,
    /// Geometric normal pointing out of the object.
    pub ng: Vec3A,
    /// Shading normal pointing out of the object.
    pub n: Vec3A,
}

/// Follow light that entered an object at `p` (geometric normal `ng` on the side it came from)
/// travelling along `dir` into it, until it leaves. `beta`, the path's throughput, is multiplied by
/// what the medium does to it. `eta` is the object's index of refraction. `None` when the light
/// was absorbed or the walk ran out of steps.
pub fn walk(scene: &Scene, p: Vec3A, ng: Vec3A, dir: Vec3A, c: &Coefficients, eta: f32, sampler: &mut Sampler, beta: &mut Rgb) -> Option<Exit> {
    // The walk happens at the path's moment of the shutter.
    let time = sampler.time();
    let mut rng = Rng::new(sampler);
    let mut ray = Scene::spawn(p, ng, dir, f32::INFINITY);
    let inv_eta = 1.0 / if eta.is_finite() { eta.clamp(1.0, 5.0) } else { 1.5 };
    for _ in 0..MAX_WALK_STEPS {
        // The channel that draws the distance, in proportion to the light it carries.
        let w = beta.max(Vec3A::ZERO);
        let sum = w.x + w.y + w.z;
        if !(sum > 0.0 && sum.is_finite()) {
            return None;
        }
        let pick = rng.next() * sum;
        let sigma = if pick < w.x {
            c.extinction.x
        } else if pick < w.x + w.y {
            c.extinction.y
        } else {
            c.extinction.z
        };
        let t = -(1.0 - rng.next()).ln() / sigma;
        let hit = scene.intersect(&ray, time);
        match hit {
            Some(h) if h.t <= t => {
                // The surface comes first: the light got there without a collision.
                let tr = transmittance(c.extinction, h.t);
                let pdf = (w * tr).dot(Vec3A::ONE) / sum;
                if pdf.is_nan() || pdf <= 0.0 {
                    return None;
                }
                *beta *= tr / pdf;
                let sf = scene.surface_at(&h, &ray, time)?;
                // `sf.ng` faces the inside, where the walk comes from.
                let cos = ray.dir.dot(sf.ng).abs();
                if rng.next() < fresnel_dielectric(cos, inv_eta) {
                    let reflected = ray.dir - sf.ng * (2.0 * ray.dir.dot(sf.ng));
                    ray = Scene::spawn(sf.p, sf.ng, reflected.normalize_or(sf.ng), f32::INFINITY);
                    continue;
                }
                return Some(Exit { p: sf.p, ng: -sf.ng, n: -sf.frame.n });
            }
            _ => {
                // A collision inside: scattering, with absorption carried in the weight.
                let tr = transmittance(c.extinction, t);
                let pdf = (w * c.extinction * tr).dot(Vec3A::ONE) / sum;
                if pdf.is_nan() || pdf <= 0.0 {
                    return None;
                }
                *beta *= c.scattering * tr / pdf;
                if !beta.is_finite() {
                    return None;
                }
                let at = ray.origin + ray.dir * t;
                let next = medium::sample_phase(ray.dir, c.anisotropy, Vec2::new(rng.next(), rng.next()));
                ray = Ray { origin: at, dir: next, tmin: 0.0, tmax: f32::INFINITY };
            }
        }
    }
    None
}

#[inline]
fn transmittance(sigma: Rgb, t: f32) -> Rgb {
    Vec3A::new((-sigma.x * t).exp(), (-sigma.y * t).exp(), (-sigma.z * t).exp())
}

/// What the path does where a walk left the object: direct light from one chosen light through
/// the diffuse exit (already weighted, to be multiplied by the throughput), and the ray it goes on
/// along with that ray's density (the exit passes all light on, so the weight is one). `None` for
/// the ray when the direction drawn would cross the real surface back in.
pub fn leave(scene: &Scene, exit: &Exit, receiver: Option<u32>, sampler: &mut Sampler, cfg: &IntegratorSettings) -> (Rgb, u8, Option<(Ray, f32)>) {
    let frame = Frame::new(exit.n);
    let mut direct = Vec3A::ZERO;
    let mut group = crate::light::NO_GROUP;
    if cfg.strategy != Strategy::BsdfOnly && !scene.lights.is_empty() {
        let pick = sampler.next1();
        let u = sampler.next2();
        if let Some(ls) = scene.lights.sample(&scene.positions, exit.p, pick, u, cfg.light_sampling)
            && ls.pdf > 0.0
            && scene.reaches(scene.lights.tag(ls.entry), receiver)
        {
            let cos = ls.wi.dot(exit.n);
            if cos > 0.0 && ls.wi.dot(exit.ng) > 0.0 && !scene.occluded(exit.p, exit.ng, ls.wi, ls.distance) {
                let f = cos * INV_PI;
                let w = if ls.delta || cfg.strategy == Strategy::LightOnly { 1.0 } else { power_heuristic(ls.pdf, f) };
                let through = if scene.media.is_empty() { Vec3A::ONE } else { medium::transmittance(scene, exit.p, ls.wi, ls.distance, sampler) };
                direct = sanitize(through * ls.radiance * (f * w / ls.pdf));
                group = scene.lights.tag(ls.entry).group;
            }
        }
    }
    let local = cosine_hemisphere(sampler.next2());
    let wi = frame.to_world(local);
    let next = (wi.dot(exit.ng) > 0.0 && local.z > 0.0).then(|| (Scene::spawn(exit.p, exit.ng, wi, f32::INFINITY), local.z * INV_PI));
    (direct, group, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colour_fit_runs_from_black_to_white_and_inverts() {
        assert!(albedo_from_color(0.0).abs() < 1e-4);
        assert!((albedo_from_color(1.0) - 1.0).abs() < 1e-4);
        let mut last = -1.0;
        for i in 0..=100 {
            let a = i as f32 / 100.0;
            let s = albedo_from_color(a);
            assert!(s >= last, "rises: {a} {s}");
            last = s;
            assert!((color_from_albedo(s) - a).abs() < 2e-3, "{a}: {}", color_from_albedo(s));
        }
        // Even a dim colour needs a medium that scatters most of what it meets.
        assert!(albedo_from_color(0.5) > 0.85);
        for bad in [f32::NAN, f32::INFINITY, -1.0, 7.0] {
            assert!(albedo_from_color(bad).is_finite() && color_from_albedo(bad).is_finite());
        }
    }

    #[test]
    fn coefficients_follow_colour_distance_and_anisotropy() {
        let c = Coefficients::from_color(Vec3::new(0.8, 0.5, 0.2), 0.1, Vec3::new(1.0, 0.5, 0.25), 0.0);
        // Mean free path is the distance: extinction is its inverse, per channel.
        for (k, d) in [0.1f32, 0.05, 0.025].iter().enumerate() {
            assert!((c.extinction[k] * d - 1.0).abs() < 1e-4, "{k}: {}", c.extinction[k]);
            assert!((c.scattering[k] / c.extinction[k] - albedo_from_color([0.8, 0.5, 0.2][k])).abs() < 1e-5);
        }
        // Forward scattering keeps the reduced coefficients.
        let f = Coefficients::from_color(Vec3::new(0.8, 0.5, 0.2), 0.1, Vec3::new(1.0, 0.5, 0.25), 0.8);
        for k in 0..3 {
            assert!((f.scattering[k] * 0.2 - c.scattering[k]).abs() < 1e-3 * c.scattering[k]);
            assert!(((f.extinction[k] - f.scattering[k]) - (c.extinction[k] - c.scattering[k])).abs() < 1e-3 * c.extinction[k]);
        }
        for bad in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
            let h = Coefficients::from_color(Vec3::splat(bad), bad, Vec3::splat(bad), bad);
            assert!(h.scattering.is_finite() && h.extinction.is_finite() && h.extinction.min_element() > 0.0 && h.anisotropy.abs() <= MAX_ANISOTROPY, "{h:?}");
            let m = Coefficients::from_measured(Vec3::splat(bad), Vec3::splat(bad), bad);
            assert!(m.scattering.is_finite() && m.extinction.min_element() > 0.0 && m.scattering.min_element() >= 0.0, "{m:?}");
        }
    }
}
