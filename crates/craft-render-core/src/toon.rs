//! Cel shading: a render style that draws surfaces in a few flat tones instead of light transport.
//!
//! Each light's term at the first surface is the cosine between the shading normal and the
//! direction to the light, times the light's visibility, cut into `bands` steps (Lake et al.,
//! "Stylized Rendering Techniques for Scalable Real-Time 3D Animation", NPAR 2000, describe the
//! idea: a lookup of N·L into a few flat tones). The step replaces the cosine of a Lambertian
//! surface, so a surface facing a light straight on is as bright as it is in the physically based
//! style. Every light is evaluated at every pixel as one point: a lamp at its position, a sun or
//! distant light along its direction, and each glowing object at the centre of its glowing
//! surface (with its shadow tested towards that point), so N·L is one value per pixel and the
//! steps stay hard however large the light is; the softness setting is the only blur. A
//! light's brightness on an object is measured once, at the centre of the object's bounding box,
//! so each tone is flat across the object rather than shaded by distance. At most
//! [`MAX_LIGHTS`] lights take part, the strongest. The sky and panoramas light surfaces flatly,
//! by their radiance in the direction of the normal. No random numbers are drawn for light.
//!
//! The style has no bounces: what a surface shows is its base colour under the banded lights,
//! plus an optional rim; emitters and the background are seen as they are. Smoke, fog and fire
//! are not traced in this style, and glass is drawn as an opaque surface of its base colour.
//!
//! The GPU kernel (`craft-render-gpu`, `toon_radiance` in `pathtrace.wgsl`) runs the same steps
//! and draws the same random numbers.

use craft_render_bvh::Ray;
use glam::Vec3A;

use crate::integrator::{Features, LightParts, shading_frame};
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
pub fn radiance(scene: &Scene, mut ray: Ray, sampler: &mut Sampler, toon: &ToonSettings) -> (Rgb, Features) {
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
            let lit = direct(scene, fh.p, fh.p, n, &toon, |wi, distance| !scene.occluded_from_fibre(&fh, wi, distance));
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
            let opacity = material.opacity_at(&Scene::map_point(&sf, 0.0), &scene.textures, &scene.texture_mips);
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
        // Full-size maps (no footprint), placed as the material says (UV or triplanar).
        let base = material.params_at(&Scene::map_point(&sf, 0.0), &scene.textures, &scene.texture_mips).base;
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
        let centre = features.object.and_then(|o| cache(scene).centres.get(o as usize)).copied().unwrap_or(sf.p);
        let lit = direct(scene, sf.p, centre, n, &toon, visible);
        parts.diffuse = sanitize(base * lit + base * toon.rim_amount(n.dot(-ray.dir)));
        break;
    }
    features.light = parts;
    (parts.diffuse + parts.emission, features)
}

/// Most lights the style evaluates at every pixel: the strongest (suns and distant lights first).
pub const MAX_LIGHTS: usize = 64;

/// How a [`ToonLight`] sends light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ToonKind {
    /// The same intensity every way (a point light).
    Point = 0,
    /// A glowing surface lit on its front: `axis` is the sum of its triangles' areas times their
    /// normals, `a` what it adds every way (the part of the area that is not flat, a quarter).
    Front = 1,
    /// A glowing surface lit on both faces (`a`: the same, a half).
    TwoSided = 2,
    /// A spot light along `axis`, its cone from cosine `a` (outer) to `b` (inner).
    Spot = 3,
    /// A distant light: `position` is the direction towards it, `color` its irradiance.
    Distant = 4,
}

/// One light as the style evaluates it: a point (or a direction).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToonLight {
    pub kind: ToonKind,
    pub position: Vec3A,
    /// Intensity (radiance for glowing surfaces, irradiance for distant lights).
    pub color: Vec3A,
    pub axis: Vec3A,
    pub a: f32,
    /// Spot: inner cone cosine. Glowing surfaces: how far in front of the centre shadows are
    /// tested from (the radius of a closed emitter, which would otherwise shadow its own centre).
    pub b: f32,
}

impl ToonLight {
    /// The direction from `p` towards the light and how far shadows are tested along it.
    #[inline]
    pub fn toward(&self, p: Vec3A) -> Option<(Vec3A, f32)> {
        if self.kind == ToonKind::Distant {
            return Some((self.position, f32::INFINITY));
        }
        let d = self.position - p;
        let dist2 = d.length_squared();
        if !(dist2 > 1e-12 && dist2.is_finite()) {
            return None;
        }
        let dist = dist2.sqrt();
        let shadow = if matches!(self.kind, ToonKind::Front | ToonKind::TwoSided) { (dist - self.b.max(0.0)).max(0.0) } else { dist };
        Some((d / dist, shadow))
    }

    /// The irradiance the light sends to a surface facing it at `c` (zero when it sends none).
    #[inline]
    pub fn irradiance(&self, c: Vec3A) -> Rgb {
        if self.kind == ToonKind::Distant {
            return self.color;
        }
        let d = self.position - c;
        let dist2 = d.length_squared();
        if !(dist2 > 1e-12 && dist2.is_finite()) {
            return Vec3A::ZERO;
        }
        let wi = d / dist2.sqrt();
        let scale = match self.kind {
            ToonKind::Point | ToonKind::Distant => 1.0,
            ToonKind::Front => (-wi).dot(self.axis).max(0.0) + self.a,
            ToonKind::TwoSided => wi.dot(self.axis).abs() + self.a,
            ToonKind::Spot => {
                let c = -wi.dot(self.axis);
                if c <= self.a {
                    0.0
                } else if c < self.b && self.b - self.a >= 1e-6 {
                    let t = (c - self.a) / (self.b - self.a);
                    t * t * (3.0 - 2.0 * t)
                } else {
                    1.0
                }
            }
        };
        self.color * (scale / dist2)
    }

    fn strength(&self) -> f32 {
        let lum = crate::math::luminance(self.color);
        match self.kind {
            ToonKind::Distant => f32::INFINITY,
            ToonKind::Point => lum * 4.0 * std::f32::consts::PI,
            ToonKind::Spot => lum * 2.0 * std::f32::consts::PI * (1.0 - self.a),
            ToonKind::Front | ToonKind::TwoSided => lum * (self.axis.length() + 4.0 * self.a) * std::f32::consts::PI,
        }
    }
}

/// What the style works out once per scene.
#[derive(Clone, Debug, Default)]
pub struct ToonCache {
    /// The lights (see [`lights`]).
    pub lights: Vec<ToonLight>,
    /// The centre of each object's bounding box, by the scene's object number: where a light's
    /// brightness is measured for the whole object, so its tones stay flat across it.
    pub centres: Vec<Vec3A>,
}

/// The scene's lights and object centres for the style, worked out on first use.
pub fn cache(scene: &Scene) -> &ToonCache {
    scene.toon_cache.get_or_init(|| ToonCache { lights: build_lights(scene), centres: object_centres(scene) })
}

/// The scene's lights as the style evaluates them (see the module notes), strongest first, at
/// most [`MAX_LIGHTS`]; distant lights come before the rest, by brightness.
pub fn lights(scene: &Scene) -> &[ToonLight] {
    &cache(scene).lights
}

/// The centre of the bounding box of each object's triangles (objects without any: the origin).
fn object_centres(scene: &Scene) -> Vec<Vec3A> {
    let count = scene.tri_object.iter().copied().max().map_or(0, |m| m as usize + 1).min(scene.tri_object.len());
    let mut boxes = vec![(Vec3A::splat(f32::INFINITY), Vec3A::splat(f32::NEG_INFINITY)); count];
    for (t, object) in scene.positions.iter().zip(&scene.tri_object) {
        if let Some(b) = boxes.get_mut(*object as usize) {
            for v in t {
                let v = Vec3A::from(*v);
                b.0 = b.0.min(v);
                b.1 = b.1.max(v);
            }
        }
    }
    boxes.into_iter().map(|(lo, hi)| if lo.cmple(hi).all() { (lo + hi) * 0.5 } else { Vec3A::ZERO }).collect()
}

fn build_lights(scene: &Scene) -> Vec<ToonLight> {
    let mut out: Vec<ToonLight> = Vec::new();
    // Glowing triangles grouped by object and by whether both faces glow.
    let mut groups: std::collections::BTreeMap<(u32, bool), (f32, Vec3A, Vec3A, Vec3A)> = std::collections::BTreeMap::new();
    for e in &scene.lights.emissive {
        let Some(t) = scene.positions.get(e.tri as usize) else { continue };
        let (p0, p1, p2) = (Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2]));
        let cross = (p1 - p0).cross(p2 - p0);
        let area = 0.5 * cross.length();
        if !(area > 0.0 && area.is_finite()) {
            continue;
        }
        let object = scene.tri_object.get(e.tri as usize).copied().unwrap_or(u32::MAX);
        let g = groups.entry((object, e.two_sided)).or_insert((0.0, Vec3A::ZERO, Vec3A::ZERO, Vec3A::ZERO));
        g.0 += area;
        g.1 += (p0 + p1 + p2) * (area / 3.0);
        g.2 += cross * 0.5;
        g.3 += Vec3A::from(e.radiance) * area;
    }
    // How far each group's corners reach from its centre (a closed emitter's shadow rays stop
    // before they reach any of its own triangles).
    let mut reach: std::collections::BTreeMap<(u32, bool), f32> = std::collections::BTreeMap::new();
    for e in &scene.lights.emissive {
        let Some(t) = scene.positions.get(e.tri as usize) else { continue };
        let key = (scene.tri_object.get(e.tri as usize).copied().unwrap_or(u32::MAX), e.two_sided);
        let Some((area, weighted, ..)) = groups.get(&key) else { continue };
        let centre = *weighted / area.max(1e-30);
        let r = reach.entry(key).or_insert(0.0);
        for v in t {
            *r = r.max((Vec3A::from(*v) - centre).length());
        }
    }
    for (key, (area, weighted, axis, power)) in groups {
        let rest = (area - axis.length()).max(0.0);
        let kind = if key.1 { ToonKind::TwoSided } else { ToonKind::Front };
        let a = if key.1 { rest * 0.5 } else { rest * 0.25 };
        // A closed emitter (a ball of light) is tested for shadows from its bounding sphere, not
        // its centre, which its own surface would hide.
        let b = if rest > 0.5 * area { reach.get(&key).copied().unwrap_or(0.0) * 1.01 } else { 0.0 };
        out.push(ToonLight { kind, position: weighted / area, color: power / area, axis, a, b });
    }
    for l in &scene.lights.analytic {
        out.push(match *l {
            crate::light::Light::Point { position, intensity } => {
                ToonLight { kind: ToonKind::Point, position: position.into(), color: intensity.into(), axis: Vec3A::ZERO, a: 0.0, b: 0.0 }
            }
            crate::light::Light::Spot { position, direction, intensity, cone_angle, blend } => {
                let outer = cone_angle.clamp(1e-3, std::f32::consts::PI);
                ToonLight {
                    kind: ToonKind::Spot,
                    position: position.into(),
                    color: intensity.into(),
                    axis: Vec3A::from(direction).normalize_or_zero(),
                    a: outer.cos(),
                    b: (outer * (1.0 - blend.clamp(0.0, 1.0))).cos(),
                }
            }
            crate::light::Light::Directional { direction, irradiance } | crate::light::Light::Sun { direction, irradiance, .. } => ToonLight {
                kind: ToonKind::Distant,
                position: Vec3A::from(direction).normalize_or_zero(),
                color: irradiance.into(),
                axis: Vec3A::ZERO,
                a: 0.0,
                b: 0.0,
            },
        });
    }
    out.retain(|l| l.color.is_finite() && l.position.is_finite() && l.axis.is_finite() && l.color.max_element() > 0.0);
    // Strongest first (a stable sort keeps the scene's order between equals).
    out.sort_by(|x, y| {
        let distant = |l: &ToonLight| l.kind == ToonKind::Distant;
        distant(y).cmp(&distant(x)).then_with(|| {
            let (sx, sy) =
                if distant(x) && distant(y) { (crate::math::luminance(x.color), crate::math::luminance(y.color)) } else { (x.strength(), y.strength()) };
            sy.total_cmp(&sx)
        })
    });
    out.truncate(MAX_LIGHTS);
    out
}

/// The light at `p` with shading normal `n`: the surroundings flatly by their radiance along `n`
/// (banded sky light, averaged over the sphere, would only blur the bands into a gradient), plus
/// every light of [`lights`] at its own band: its irradiance at `centre` (the centre of the
/// object hit, so one object gets one brightness per light) times its tone over π. `visible`
/// says whether the light is seen from `p` along a direction up to a distance (it runs only for
/// lights in front of `n`).
fn direct(scene: &Scene, p: Vec3A, centre: Vec3A, n: Vec3A, toon: &ToonSettings, visible: impl Fn(Vec3A, f32) -> bool) -> Rgb {
    let env = &scene.lights;
    let mut total = if env.has_environment() { sanitize(env.environment_radiance(n)) } else { Vec3A::ZERO };
    for l in lights(scene) {
        let Some((wi, distance)) = l.toward(p) else { continue };
        let e = l.irradiance(centre);
        if e.max_element() <= 0.0 {
            continue;
        }
        let cos = n.dot(wi);
        let x = if cos > 0.0 && visible(wi, distance) { cos } else { 0.0 };
        total += sanitize(e * (toon.tone(x) / std::f32::consts::PI));
    }
    total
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
