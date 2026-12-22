//! The light transport estimator: unidirectional path tracing (Kajiya 1986) with next-event
//! estimation and multiple importance sampling (Veach and Guibas 1995), and Russian roulette
//! (Arvo and Kirk 1990).

use craft_render_bvh::{Hit, Ray};
use glam::Vec3A;

use crate::bsdf::{Bsdf, Lobe};
use crate::camera::RayCone;
use crate::hair::{CurveSet, FibreHit, HairBsdf, fibre_frame, leave_fibre};
use crate::light::{LightSampling, MAX_LIGHT_GROUPS, NO_GROUP};
use crate::material::Material;
use crate::math::Frame;
use crate::math::{Rgb, power_heuristic, sanitize};
use crate::medium::{self, Tracked};
use crate::sampler::Sampler;
use crate::scene::{Scene, Surface};

/// Longest path the integrator follows, whatever the settings ask for.
pub const MAX_DEPTH: u32 = 1024;

/// Which estimators contribute direct light. `Mis` is the one to use; the other two exist so
/// tests can check that all three converge to the same image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Strategy {
    /// Light sampling and BSDF sampling, weighted by the power heuristic.
    #[default]
    Mis,
    /// Light sampling only.
    LightOnly,
    /// BSDF sampling only (lights without area are never found).
    BsdfOnly,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IntegratorSettings {
    /// Number of bounces after the camera ray (0 shows emitters only).
    pub max_depth: u32,
    /// Bounce from which paths are ended at random in proportion to their throughput.
    pub roulette_start: u32,
    /// Upper bound on one indirect sample's contribution; 0 disables it. Bounding trades a
    /// little energy for the removal of rare, very bright samples.
    pub clamp_indirect: f32,
    pub strategy: Strategy,
    /// How lights with a position are chosen for direct lighting.
    pub light_sampling: LightSampling,
    /// Learn where light comes from while rendering and send part of the paths that way (path
    /// guiding; see [`crate::guided`]). Off by default; the GPU path does not have it.
    pub guiding: bool,
    /// End or multiply paths by what they are expected to add to their pixel, from a radiance
    /// cache filled while rendering, instead of by throughput alone (see [`crate::guided`]).
    pub adaptive_splitting: bool,
    /// Resampled direct lighting at the first surface (see [`crate::restir`]).
    pub restir: crate::restir::RestirSettings,
    /// Most bounces a path may take by each kind of scattering: diffuse, glossy and
    /// transmission (indexed by [`lobe_index`]). A path whose next direction goes over its kind's
    /// limit still finds the light it hits, then ends, exactly as at `max_depth`; 0 keeps only
    /// direct light for that kind. The total stays bounded by `max_depth`. The guided estimator
    /// counts the total only.
    pub max_bounces_by_lobe: [u32; 3],
    /// The cone of the camera rays, for choosing mip levels of image maps
    /// ([`crate::camera::RayCone`]); [`crate::Renderer::new`] sets it from the camera. The zero
    /// cone reads every map at full size.
    pub primary_cone: RayCone,
    /// Draw the first surface in flat bands of light instead of tracing light transport (the
    /// cel-shading style, [`crate::toon`]); `None` is the physically based style. With it, the
    /// bounce limits, the strategy, guiding, splitting and resampling do not apply.
    pub toon: Option<crate::toon::ToonSettings>,
}

/// Bounces taken so far by each kind of scattering.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LobeBounces([u32; 3]);

impl LobeBounces {
    /// Count a bounce of `lobe`; `false` when that went over the limit (the next vertex is the
    /// path's last).
    pub(crate) fn take(&mut self, lobe: Lobe, limits: &[u32; 3]) -> bool {
        let i = lobe_index(lobe);
        let n = self.0.get(i).copied().unwrap_or(0).saturating_add(1);
        if let Some(c) = self.0.get_mut(i) {
            *c = n;
        }
        n <= limits.get(i).copied().unwrap_or(MAX_DEPTH)
    }
}

/// Position of a lobe kind in [`IntegratorSettings::max_bounces_by_lobe`].
pub fn lobe_index(lobe: Lobe) -> usize {
    match lobe {
        Lobe::Diffuse => 0,
        Lobe::Glossy => 1,
        Lobe::Transmission => 2,
    }
}

impl Default for IntegratorSettings {
    fn default() -> Self {
        IntegratorSettings {
            max_depth: 12,
            roulette_start: 3,
            clamp_indirect: 0.0,
            strategy: Strategy::Mis,
            light_sampling: LightSampling::Tree,
            guiding: false,
            adaptive_splitting: false,
            restir: crate::restir::RestirSettings::default(),
            max_bounces_by_lobe: [MAX_DEPTH; 3],
            primary_cone: RayCone::ZERO,
            toon: None,
        }
    }
}

/// What one path saw at its first surface, for the feature images a denoiser reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct Features {
    /// Base colour of the first surface (the environment's colour where nothing was hit).
    pub albedo: Rgb,
    /// Shading normal of the first surface in world space (zero where nothing was hit).
    pub normal: Vec3A,
    /// Distance from the camera to the first surface (zero where nothing was hit).
    pub depth: f32,
    /// World position of the first surface, if any.
    pub position: Option<Vec3A>,
    /// The object (as the scene numbers them) the first surface belongs to, if any.
    pub object: Option<u32>,
    /// The camera ray's first hit is a holdout object: the sample adds no radiance and no alpha.
    pub matte: bool,
    /// The path's radiance in three parts that add up to it, for the light passes.
    pub light: LightParts,
}

/// A path's radiance split by how it left the first surface: through a diffuse lobe (rough
/// diffuse, fuzz; and light scattered by smoke or fog), through a specular lobe (coat, metal or
/// dielectric reflection, refraction; and hair), or seen directly (emitters, the sky, the sun,
/// fire). Direct light at the first surface is split by the two parts of the BSDF.
///
/// `groups` splits the same radiance a second way, by the light group of the light it came from
/// (the emitter a path found, or the light next-event estimation chose); light from lights in no
/// group (and from glowing media) is in none, so the groups add up to at most the radiance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightParts {
    pub diffuse: Rgb,
    pub specular: Rgb,
    pub emission: Rgb,
    pub groups: [Rgb; MAX_LIGHT_GROUPS],
}

impl LightParts {
    /// Add `c` to the image of light group `group` ([`NO_GROUP`] or past the cap: to none).
    #[inline]
    pub(crate) fn add_to_group(&mut self, group: u8, c: Rgb) {
        if group != NO_GROUP
            && let Some(g) = self.groups.get_mut(usize::from(group))
        {
            *g += c;
        }
    }
}

/// Which light pass a contribution goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Route {
    Emission,
    Diffuse,
    Specular,
    /// Diffuse by this share per channel, specular the rest.
    Split(Rgb),
}

/// Where light found at path depth `depth` goes: seen directly at depth 0, else along `route`.
#[inline]
pub(crate) fn via(depth: u32, route: Route) -> Route {
    if depth == 0 { Route::Emission } else { route }
}

/// The diffuse share of `wide + narrow`, per channel (all diffuse where both are zero).
#[inline]
pub(crate) fn diffuse_share(wide: Rgb, narrow: Rgb) -> Rgb {
    let sum = wide + narrow;
    Vec3A::select(sum.cmpgt(Vec3A::ZERO), (wide / sum.max(Vec3A::splat(1e-30))).clamp(Vec3A::ZERO, Vec3A::ONE), Vec3A::ONE)
}

/// What a path does at a triangle hit of the object `vis` describes, before it shades it.
pub(crate) enum Visit {
    /// The ray does not see the object: go on past it.
    PassThrough,
    /// A holdout seen by the camera ray: the sample ends with no radiance.
    Matte,
    Shade,
}

/// [`Visit`] for a ray at path depth `depth` (0: the camera ray), after `passes` objects and
/// cut-outs were passed through (at most 256 are; then the surface is seen).
#[inline]
pub(crate) fn visit(scene: &Scene, hit: &Hit, depth: u32, passes: u32) -> Visit {
    if scene.object_visibility.is_empty() {
        return Visit::Shade;
    }
    // An instanced hit's `prim` counts in the shared mesh: look the object up by the instance.
    let vis = scene.visibility_of_hit(hit);
    let seen = if depth == 0 { vis.camera } else { vis.secondary };
    if !seen && passes < 256 {
        Visit::PassThrough
    } else if depth == 0 && vis.matte {
        Visit::Matte
    } else {
        Visit::Shade
    }
}

/// Radiance arriving along `ray` (one path).
pub fn radiance(scene: &Scene, ray: Ray, sampler: &mut Sampler, cfg: &IntegratorSettings) -> Rgb {
    radiance_and_features(scene, ray, sampler, cfg).0
}

/// [`radiance`] together with the features of the first surface the path met.
pub fn radiance_and_features(scene: &Scene, ray: Ray, sampler: &mut Sampler, cfg: &IntegratorSettings) -> (Rgb, Features) {
    radiance_with(scene, ray, sampler, cfg, None)
}

/// Direct light at the first surface, supplied by the caller instead of next-event estimation:
/// it receives the surface, its BSDF and whether the object is transmissive, and returns the
/// light the surface sends back (multiple importance weight included), through its diffuse lobes
/// and through its specular ones.
///
/// It also receives the object the surface belongs to (for light linking) and returns the light
/// group of the light it used ([`NO_GROUP`]: none).
pub type PrimaryDirect<'a> = &'a mut dyn FnMut(&Surface, &Bsdf, bool, Option<u32>) -> (Rgb, Rgb, u8);

/// [`radiance_and_features`] with the direct light at the first surface taken from `primary`
/// when there is one (indirect bounces always use next-event estimation).
pub fn radiance_with(scene: &Scene, mut ray: Ray, sampler: &mut Sampler, cfg: &IntegratorSettings, mut primary: Option<PrimaryDirect<'_>>) -> (Rgb, Features) {
    if let Some(toon) = &cfg.toon {
        return crate::toon::radiance(scene, ray, sampler, toon);
    }
    let mut features = Features::default();
    let mut first = true;
    let mut total = Vec3A::ZERO;
    let mut throughput = Vec3A::ONE;
    // Density of the direction that led here; infinite for the camera ray.
    let mut prev_pdf = f32::INFINITY;
    let max_depth = cfg.max_depth.min(MAX_DEPTH);
    let clamp = if cfg.clamp_indirect.is_finite() && cfg.clamp_indirect > 0.0 { cfg.clamp_indirect } else { f32::INFINITY };
    let mut parts = LightParts::default();
    // Where light found after the first vertex goes, set when the path leaves it.
    let mut route = Route::Emission;
    let mut add = |c: Rgb, depth: u32, to: Route, group: u8| {
        let c = sanitize(c);
        let c = if depth > 0 { c.min(Vec3A::splat(clamp)) } else { c };
        total += c;
        parts.add_to_group(group, c);
        match to {
            Route::Emission => parts.emission += c,
            Route::Diffuse => parts.diffuse += c,
            Route::Specular => parts.specular += c,
            Route::Split(share) => {
                parts.diffuse += c * share;
                parts.specular += c * (Vec3A::ONE - share);
            }
        }
    };
    // Absorption of the object the path is inside, if any.
    let mut medium: Option<Vec3A> = None;
    // Cut-outs passed without spending a bounce (bounded, so a stack of them cannot loop forever).
    let mut passes = 0u32;
    let mut depth = 0u32;
    let mut bounces = LobeBounces::default();
    // The kind of the bounce that led here went over its limit: this vertex ends the path.
    let mut last = false;
    // The ray's cone, for the mip levels of image maps.
    let mut cone = cfg.primary_cone;
    // The moment of the shutter the whole path is traced at (motion blur).
    let time = sampler.time();
    // The object of the surface or medium the path last left (light linking): `None` from the
    // camera, a fibre or a medium that is no object (the scene's air), which every light reaches.
    let mut from: Option<u32> = None;
    while depth <= max_depth {
        let tri = scene.intersect(&ray, time);
        let fibre = if scene.curves.is_empty() { None } else { scene.intersect_curves(&ray, tri.map_or(f32::INFINITY, |h| h.t)) };
        if !scene.media.is_empty() {
            // Smoke, fog and fire between here and the nearest surface.
            let limit = fibre.as_ref().map(|(_, fh)| fh.t).or(tri.map(|h| h.t)).unwrap_or(f32::INFINITY);
            let mut glow = Vec3A::ZERO;
            // A flame among the lights is gathered here only when no light was sampled on the way.
            let by_chance = depth == 0 || prev_pdf.is_infinite() || cfg.strategy == Strategy::BsdfOnly;
            let tracked = medium::track(scene, &ray, limit, sampler, &mut throughput, &mut glow, by_chance);
            add(glow, depth, via(depth, route), NO_GROUP);
            match tracked {
                Tracked::Through => {}
                Tracked::Absorbed => break,
                Tracked::Scatter { p, t, anisotropy, albedo, object } => {
                    if let Some(sigma) = medium {
                        throughput *= Vec3A::new((-sigma.x * t).exp(), (-sigma.y * t).exp(), (-sigma.z * t).exp());
                    }
                    if first {
                        first = false;
                        features = Features { albedo, normal: Vec3A::ZERO, depth: t, position: Some(p), ..Features::default() };
                    }
                    if depth == max_depth {
                        break;
                    }
                    if depth == 0 {
                        route = Route::Diffuse;
                    }
                    let (direct, group, wi, pdf) = medium_step(scene, p, ray.dir, (anisotropy, object), sampler, cfg);
                    add(throughput * direct, depth + 1, route, group);
                    from = object;
                    prev_pdf = pdf;
                    if depth >= cfg.roulette_start {
                        let q = throughput.max_element().min(0.95);
                        if q <= 0.0 || sampler.next1() >= q {
                            break;
                        }
                        throughput /= q;
                    }
                    if !throughput.is_finite() {
                        break;
                    }
                    ray = Ray { origin: p, dir: wi, tmin: 0.0, tmax: f32::INFINITY };
                    cone = cone.scattered(t, 1.0);
                    depth += 1;
                    continue;
                }
            }
        }
        if let Some((set, fh)) = fibre {
            let Some(curves) = scene.curves.get(set) else { break };
            if first {
                first = false;
                let albedo = curves.params.sigma_a.to_array().map(|s| (-s).exp());
                features = Features { albedo: Vec3A::from_array(albedo), normal: fh.frame.normal, depth: fh.t, position: Some(fh.p), ..Features::default() };
            }
            if depth == max_depth || last {
                break;
            }
            if depth == 0 {
                route = Route::Specular;
            }
            let step = fibre_step(scene, curves, &fh, &ray, sampler, cfg);
            add(throughput * step.direct, depth + 1, route, step.group);
            from = None;
            let Some((next, weight, pdf)) = step.next else { break };
            throughput *= weight;
            prev_pdf = pdf;
            if depth >= cfg.roulette_start {
                let q = throughput.max_element().min(0.95);
                if q <= 0.0 || sampler.next1() >= q {
                    break;
                }
                throughput /= q;
            }
            if !throughput.is_finite() {
                break;
            }
            ray = next;
            cone = cone.scattered(fh.t, 1.0);
            depth += 1;
            continue;
        }
        let Some(hit) = tri else {
            if first {
                features.albedo = scene.lights.environment_radiance(ray.dir).min(Vec3A::ONE);
            }
            let (_, sun_pdf) = scene.lights.sun_radiance(ray.dir);
            if sun_pdf > 0.0 {
                // The path found a sun's disk by itself; light sampling could have aimed at it too.
                let w = if prev_pdf.is_infinite() {
                    1.0
                } else {
                    match cfg.strategy {
                        Strategy::Mis => power_heuristic(prev_pdf, sun_pdf),
                        Strategy::BsdfOnly => 1.0,
                        Strategy::LightOnly => 0.0,
                    }
                };
                for (sun, tag) in scene.lights.sun_hits(ray.dir) {
                    if scene.reaches(tag, from) {
                        add(throughput * sun * w, depth, via(depth, route), tag.group);
                    }
                }
            }
            let env_tag = scene.lights.env_tag;
            if scene.lights.has_environment() && scene.reaches(env_tag, from) {
                let env = scene.lights.environment_radiance(ray.dir);
                let w = if prev_pdf.is_infinite() {
                    1.0
                } else {
                    match cfg.strategy {
                        Strategy::Mis => power_heuristic(prev_pdf, scene.lights.pdf_environment(ray.dir)),
                        Strategy::BsdfOnly => 1.0,
                        Strategy::LightOnly => 0.0,
                    }
                };
                add(throughput * env * w, depth, via(depth, route), env_tag.group);
            }
            break;
        };
        let Some(mut sf) = scene.surface_at(&hit, &ray, time) else { break };
        let Some(material) = scene.material(sf.material) else { break };
        let at = Scene::map_point(&sf, cone.footprint(hit.t, sf.ng.dot(ray.dir)));
        if let Some(sigma) = medium {
            throughput *= Vec3A::new((-sigma.x * hit.t).exp(), (-sigma.y * hit.t).exp(), (-sigma.z * hit.t).exp());
        }
        match visit(scene, &hit, depth, passes) {
            Visit::PassThrough => {
                passes += 1;
                ray = Scene::spawn(sf.p, sf.ng, ray.dir, f32::INFINITY);
                cone = cone.advanced(hit.t);
                continue;
            }
            Visit::Matte => {
                features = Features {
                    albedo: Vec3A::from(material.base_color),
                    normal: sf.frame.n,
                    depth: hit.t,
                    position: Some(sf.p),
                    object: scene.object_of(&hit),
                    matte: true,
                    ..Features::default()
                };
                return (Vec3A::ZERO, features);
            }
            Visit::Shade => {}
        }
        if material.has_cutouts() && passes < 256 {
            let opacity = material.opacity_at(&at, &scene.textures, &scene.texture_mips);
            if opacity < 1.0 && sampler.next1() >= opacity {
                passes += 1;
                ray = Scene::spawn(sf.p, sf.ng, ray.dir, f32::INFINITY);
                cone = cone.advanced(hit.t);
                continue;
            }
        }
        // Instanced hits never glow (`Scene::emitted`), so the tag is only read for the scene's own
        // triangles.
        let le_tag = scene.lights.tri_tag(hit.prim);
        if let Some(le) = scene.emitted(&hit, sf.front).filter(|_| scene.reaches(le_tag, from)) {
            let w = if prev_pdf.is_infinite() {
                1.0
            } else {
                match cfg.strategy {
                    Strategy::Mis => power_heuristic(prev_pdf, scene.lights.pdf_triangle(hit.prim, ray.origin, hit.t, sf.ng.dot(ray.dir), cfg.light_sampling)),
                    Strategy::BsdfOnly => 1.0,
                    Strategy::LightOnly => 0.0,
                }
            };
            add(throughput * le * w, depth, via(depth, route), le_tag.group);
        }
        if depth == max_depth || last {
            if first {
                features = Features {
                    albedo: Vec3A::from(material.base_color),
                    normal: sf.frame.n,
                    depth: hit.t,
                    position: Some(sf.p),
                    object: scene.object_of(&hit),
                    ..Features::default()
                };
            }
            break;
        }
        shading_frame(scene, material, &hit, &mut sf);
        let transmissive = material.is_transmissive();
        let inside = transmissive && !sf.front;
        let params = material.params_at(&at, &scene.textures, &scene.texture_mips);
        if first {
            first = false;
            features =
                Features { albedo: params.base, normal: sf.frame.n, depth: hit.t, position: Some(sf.p), object: scene.object_of(&hit), ..Features::default() };
        }
        let bsdf = Bsdf::new(&params, sf.frame.to_local(-ray.dir), inside);
        let here = scene.object_of(&hit);

        // Direct light from one chosen light.
        if let (0, Some(direct)) = (depth, primary.as_mut()) {
            let (wide, narrow, group) = direct(&sf, &bsdf, transmissive, here);
            add(throughput * (wide + narrow), depth + 1, Route::Split(diffuse_share(wide, narrow)), group);
        } else if cfg.strategy != Strategy::BsdfOnly && !scene.lights.is_empty() {
            let pick = sampler.next1();
            let u = sampler.next2();
            if let Some(ls) = scene.lights.sample(&scene.positions, sf.p, pick, u, cfg.light_sampling)
                && ls.pdf > 0.0
                && scene.reaches(scene.lights.tag(ls.entry), here)
            {
                let wi = sf.frame.to_local(ls.wi);
                // The shading and the real surface must agree on which side the light is.
                let side = ls.wi.dot(sf.ng);
                if side * wi.z > 0.0 && (side > 0.0 || transmissive) {
                    let (wide, narrow, pdf_bsdf) = bsdf.eval_split(wi);
                    let f = wide + narrow;
                    if f.max_element() > 0.0 && !scene.occluded_at(sf.p, sf.ng, ls.wi, ls.distance, time) {
                        let w = if ls.delta || cfg.strategy == Strategy::LightOnly { 1.0 } else { power_heuristic(ls.pdf, pdf_bsdf) };
                        let through = shadow_media(scene, sf.p, ls.wi, ls.distance, sampler);
                        let to = if depth == 0 { Route::Split(diffuse_share(wide, narrow)) } else { route };
                        add(throughput * f * through * ls.radiance * (w / ls.pdf), depth + 1, to, scene.lights.tag(ls.entry).group);
                    }
                }
            }
        }

        // Continue the path.
        let lobe = sampler.next1();
        let u = sampler.next2();
        let Some(bs) = bsdf.sample(lobe, u) else { break };
        let wi = sf.frame.to_world(bs.wi);
        let side = wi.dot(sf.ng);
        if side * bs.wi.z <= 0.0 {
            // The shading normal sent the direction to the other side of the real surface.
            break;
        }
        if bs.walk {
            // Into the object: the path goes on where the light comes out (a diffuse bounce).
            if depth == 0 {
                route = Route::Diffuse;
            }
            last = !bounces.take(Lobe::Diffuse, &cfg.max_bounces_by_lobe);
            throughput *= bs.weight;
            let Some(inside) = material.subsurface() else { break };
            cone = cone.scattered(hit.t, 1.0);
            let Some(exit) = crate::subsurface::walk(scene, sf.p, sf.ng, wi, &inside, material.specular_ior, sampler, &mut throughput) else { break };
            let (direct, group, next) = crate::subsurface::leave(scene, &exit, here, sampler, cfg);
            add(throughput * direct, depth + 1, route, group);
            let Some((next, pdf)) = next else { break };
            prev_pdf = pdf;
            if depth >= cfg.roulette_start {
                let q = throughput.max_element().min(0.95);
                if q <= 0.0 || sampler.next1() >= q {
                    break;
                }
                throughput /= q;
            }
            if !throughput.is_finite() {
                break;
            }
            ray = next;
            depth += 1;
            continue;
        }
        if side < 0.0 {
            // Crossed the surface: entering sets the object's absorption, leaving clears it.
            medium = if sf.front { Some(material.absorption()).filter(|s| s.max_element() > 0.0) } else { None };
        }
        if depth == 0 {
            route = if bs.lobe == Lobe::Diffuse { Route::Diffuse } else { Route::Specular };
        }
        last = !bounces.take(bs.lobe, &cfg.max_bounces_by_lobe);
        throughput *= bs.weight;
        prev_pdf = bs.pdf;
        if depth >= cfg.roulette_start {
            let q = throughput.max_element().min(0.95);
            if q <= 0.0 || sampler.next1() >= q {
                break;
            }
            throughput /= q;
        }
        if !throughput.is_finite() {
            break;
        }
        ray = Scene::spawn(sf.p, sf.ng, wi, f32::INFINITY);
        cone = cone.scattered(hit.t, if bs.lobe == Lobe::Diffuse { 1.0 } else { params.roughness * params.roughness });
        from = here;
        depth += 1;
    }
    features.light = parts;
    (total, features)
}

/// The share of a light's radiance that the scene's media let through to `p` (all of it in a
/// scene without media, which then draws no random numbers).
#[inline]
fn shadow_media(scene: &Scene, p: Vec3A, wi: Vec3A, distance: f32, sampler: &mut Sampler) -> Rgb {
    if scene.media.is_empty() { Vec3A::ONE } else { medium::transmittance(scene, p, wi, distance, sampler) }
}

/// One path vertex inside a medium, where light travelling along `dir` is scattered at `p`:
/// direct light from one chosen light (already weighted), then the direction the path goes on
/// in and its density. The phase function is sampled exactly, so the path's throughput is
/// unchanged by the choice. The light's group comes second. The medium is told by its anisotropy
/// and the object it stands for, which light links apply to.
fn medium_step(
    scene: &Scene,
    p: Vec3A,
    dir: Vec3A,
    (anisotropy, object): (f32, Option<u32>),
    sampler: &mut Sampler,
    cfg: &IntegratorSettings,
) -> (Rgb, u8, Vec3A, f32) {
    let mut direct = Vec3A::ZERO;
    let mut group = NO_GROUP;
    if cfg.strategy != Strategy::BsdfOnly && !scene.lights.is_empty() {
        let pick = sampler.next1();
        let u = sampler.next2();
        if let Some(ls) = scene.lights.sample(&scene.positions, p, pick, u, cfg.light_sampling)
            && ls.pdf > 0.0
            && scene.reaches(scene.lights.tag(ls.entry), object)
        {
            let f = medium::phase(dir.dot(ls.wi), anisotropy);
            if f > 0.0 && !scene.occluded_from_point_at(p, ls.wi, ls.distance, sampler.time()) {
                let weight = if ls.delta || cfg.strategy == Strategy::LightOnly { 1.0 } else { power_heuristic(ls.pdf, f) };
                direct = sanitize(medium::transmittance(scene, p, ls.wi, ls.distance, sampler) * ls.radiance * (f * weight / ls.pdf));
                group = scene.lights.tag(ls.entry).group;
            }
        }
    }
    let wi = medium::sample_phase(dir, anisotropy, sampler.next2());
    (direct, group, wi, medium::phase(dir.dot(wi), anisotropy))
}

/// What one fibre hit contributes: direct light already weighted, and the continuing ray with the
/// throughput factor and density of the direction chosen.
struct FibreStep {
    direct: Rgb,
    /// The light group of the light `direct` came from.
    group: u8,
    next: Option<(Ray, Rgb, f32)>,
}

/// One path vertex on a hair fibre: next-event estimation by the lights, then a sampled direction.
/// A fibre belongs to no object here, so every light reaches it.
fn fibre_step(scene: &Scene, curves: &CurveSet, fh: &FibreHit, ray: &Ray, sampler: &mut Sampler, cfg: &IntegratorSettings) -> FibreStep {
    let to_viewer = -ray.dir;
    let (t, n, w) = fibre_frame(&fh.frame, to_viewer);
    let local = |v: Vec3A| Vec3A::new(v.dot(t), v.dot(n), v.dot(w));
    let bsdf = HairBsdf::new(&curves.params, local(to_viewer));
    let mut direct = Vec3A::ZERO;
    let mut group = NO_GROUP;
    if cfg.strategy != Strategy::BsdfOnly && !scene.lights.is_empty() {
        let pick = sampler.next1();
        let u = sampler.next2();
        if let Some(ls) = scene.lights.sample(&scene.positions, fh.p, pick, u, cfg.light_sampling)
            && ls.pdf > 0.0
        {
            let (f, pdf_bsdf) = bsdf.eval(local(ls.wi));
            if f.max_element() > 0.0 && !scene.occluded_from_fibre_at(fh, ls.wi, ls.distance, sampler.time()) {
                let weight = if ls.delta || cfg.strategy == Strategy::LightOnly { 1.0 } else { power_heuristic(ls.pdf, pdf_bsdf) };
                direct = sanitize(f * shadow_media(scene, fh.p, ls.wi, ls.distance, sampler) * ls.radiance * (weight / ls.pdf));
                group = scene.lights.tag(ls.entry).group;
            }
        }
    }
    let lobe = sampler.next1();
    let u = sampler.next2();
    let u_phi = sampler.next1();
    let next = bsdf.sample(lobe, u, u_phi).map(|s| {
        let wi = (t * s.wi.x + n * s.wi.y + w * s.wi.z).normalize_or(Vec3A::Y);
        (leave_fibre(fh, wi, f32::INFINITY), s.weight, s.pdf)
    });
    FibreStep { direct, group, next }
}

/// Apply the material's normal map, bump map and anisotropy direction to the shading frame.
#[inline]
pub(crate) fn shading_frame(scene: &Scene, m: &Material, hit: &Hit, sf: &mut Surface) {
    let needs_axes = m.normal_texture.is_some() || m.bump_texture.is_some() || m.specular_roughness_anisotropy > 0.0;
    if !needs_axes {
        return;
    }
    let Some((dpdu, dpdv)) = scene.uv_axes_at(hit) else { return };
    let mut n = sf.frame.n;
    let tangent = (dpdu - n * n.dot(dpdu)).normalize_or_zero();
    if tangent == Vec3A::ZERO {
        return;
    }
    let bitangent = n.cross(tangent) * if n.cross(tangent).dot(dpdv) < 0.0 { -1.0 } else { 1.0 };
    if let Some(img) = m.normal_texture.and_then(|t| scene.textures.get(t as usize)) {
        let s = img.sample(sf.uv.x, sf.uv.y, true);
        let (x, y, z) = ((s[0] * 2.0 - 1.0) * m.normal_scale, (s[1] * 2.0 - 1.0) * m.normal_scale, (s[2] * 2.0 - 1.0).max(1e-3));
        n = (tangent * x + bitangent * y + n * z).normalize_or(n);
    }
    if let Some(img) = m.bump_texture.and_then(|t| scene.textures.get(t as usize)) {
        // Finite differences of the height, one texel apart (Blinn 1978).
        let (du, dv) = (1.0 / img.width().max(1) as f32, 1.0 / img.height().max(1) as f32);
        let h = |u: f32, v: f32| img.sample_gray(u, v, true);
        let h0 = h(sf.uv.x, sf.uv.y);
        let dhdu = (h(sf.uv.x + du, sf.uv.y) - h0) / du * m.bump_scale;
        let dhdv = (h(sf.uv.x, sf.uv.y + dv) - h0) / dv * m.bump_scale;
        n = (n - dpdu * (dhdu / dpdu.length_squared()) - dpdv * (dhdv / dpdv.length_squared())).normalize_or(n);
    }
    if n.dot(sf.ng) <= 0.0 {
        // A map may not turn the surface away from the side it is seen from.
        n = (n - sf.ng * (n.dot(sf.ng) - 1e-3)).normalize_or(sf.ng);
    }
    let t = (tangent - n * n.dot(tangent)).normalize_or_zero();
    sf.frame = if t == Vec3A::ZERO { Frame::new(n) } else { Frame { t, b: n.cross(t), n } };
}
