//! Lights and how one is chosen for each shading point.
//!
//! - Emissive triangles, point and spot lights sit in a **light tree**: a binary hierarchy over
//!   their bounds and power that is descended at random, weighting each branch by its power over
//!   its squared distance (Conty Estevez and Kulla, "Importance Sampling of Many Lights with
//!   Adaptive Tree Splitting", 2018; this version has no orientation cones and no splitting).
//! - An image of the surroundings is sampled in proportion to its brightness times the solid
//!   angle of each pixel (the usual two-level table over a latitude–longitude image).
//! - Lights at infinity (directional, sun, environment) are chosen by power.

use std::f32::consts::PI;

use craft_texture::Image;
use glam::{Vec2, Vec3, Vec3A};

use crate::math::{Frame, Rgb, concentric_disk, luminance, uniform_sphere, uniform_triangle};

/// A light without a surface in the scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    /// Emits `intensity` (radiant intensity, W/sr) equally in every direction.
    Point { position: Vec3, intensity: Vec3 },
    /// A point light restricted to a cone around `direction`: full inside
    /// `cone_angle · (1 − blend)` from the axis, fading smoothly to nothing at `cone_angle`
    /// (radians, half-angle).
    Spot { position: Vec3, direction: Vec3, intensity: Vec3, cone_angle: f32, blend: f32 },
    /// Parallel light arriving from `direction` (pointing towards the light) with `irradiance`
    /// on a surface facing it.
    Directional { direction: Vec3, irradiance: Vec3 },
    /// A directional light with a disk of `angular_radius` radians, which softens its shadows.
    /// With a radius above zero the disk is a light with a size in the sky: paths that leave the
    /// scene towards it find it too, and the two ways of finding it are weighted against each
    /// other (so a mirror shows the sun without the noise of aiming at it).
    Sun { direction: Vec3, irradiance: Vec3, angular_radius: f32 },
}

impl Light {
    fn positional(&self) -> Option<Vec3> {
        match self {
            Light::Point { position, .. } | Light::Spot { position, .. } => Some(*position),
            _ => None,
        }
    }
}

/// One triangle that emits light.
#[derive(Clone, Copy, Debug)]
pub struct EmissiveTri {
    pub tri: u32,
    pub area: f32,
    pub radiance: Vec3,
    pub two_sided: bool,
    /// The light group and link of the light object the triangle belongs to.
    pub tag: LightTag,
}

/// No light group: the light's contribution is only part of the picture.
pub const NO_GROUP: u8 = u8::MAX;
/// No link: the light reaches every object.
pub const NO_LINK: u8 = u8::MAX;
/// Most light groups a scene may have (each is one more image the film accumulates).
pub const MAX_LIGHT_GROUPS: usize = 8;
/// Most lights a scene may link to some objects only: each takes one bit of a per-object mask.
pub const MAX_LINKED_LIGHTS: usize = 32;

/// What light linking and light groups know about one light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LightTag {
    /// The light group whose image its light is added to ([`NO_GROUP`]: none).
    pub group: u8,
    /// Its bit in the per-object link masks ([`NO_LINK`]: it reaches every object).
    pub link: u8,
}

impl LightTag {
    /// A light in no group that reaches every object.
    pub const NONE: LightTag = LightTag { group: NO_GROUP, link: NO_LINK };

    /// The group's index, if the light is in one.
    #[inline]
    pub fn group_index(self) -> Option<usize> {
        let g = usize::from(self.group);
        (g < MAX_LIGHT_GROUPS).then_some(g)
    }

    /// Whether the light reaches an object whose link mask is `mask` (the bits of the linked
    /// lights that do not reach it).
    #[inline]
    pub fn reaches_mask(self, mask: u32) -> bool {
        usize::from(self.link) >= MAX_LINKED_LIGHTS || mask & (1u32 << self.link) == 0
    }
}

impl Default for LightTag {
    fn default() -> Self {
        LightTag::NONE
    }
}

/// A direction towards a light, drawn for next-event estimation.
#[derive(Clone, Copy, Debug)]
pub struct LightSample {
    /// Unit direction from the shaded point towards the light.
    pub wi: Vec3A,
    pub distance: f32,
    pub radiance: Rgb,
    /// Density over solid angle (lights with area) or the probability of choosing the light
    /// (`delta` lights), selection included.
    pub pdf: f32,
    pub delta: bool,
    /// The light's entry in [`Lights::selection_cdf`].
    pub entry: u32,
}

/// How lights with a position are chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightSampling {
    /// By the light tree: nearby and bright lights are preferred at every shading point.
    #[default]
    Tree,
    /// By power alone, the same everywhere.
    Power,
}

/// An image of the surroundings with its sampling tables.
#[derive(Clone, Debug)]
pub struct EnvMap {
    pub image: Image,
    /// Rotation about the vertical axis, as a fraction of a turn added to `u`.
    pub turn: f32,
    /// Running sums: one row of `width` per image row, then normalized.
    conditional: Vec<f32>,
    marginal: Vec<f32>,
    /// Mean luminance over the sphere.
    pub mean_luminance: f32,
}

impl EnvMap {
    /// `None` when the image has no light in it. With `compensated`, the sampling table holds
    /// each pixel's brightness above the image's mean instead of its brightness: directions the
    /// surface's own sampling already covers well get no light samples, which lowers the variance
    /// of the combined estimator (Karlík et al., "MIS Compensation: Optimizing Sampling Techniques
    /// in Multiple Importance Sampling", 2019). A compensated table is only correct together with
    /// BSDF sampling ([`crate::Strategy::Mis`]).
    pub fn new(image: Image, rotation: f32, compensated: bool) -> Option<EnvMap> {
        let plain = EnvMap::tabulate(image.clone(), rotation, 0.0)?;
        if !compensated {
            return Some(plain);
        }
        let mean = plain.mean_luminance;
        Some(EnvMap::tabulate(image, rotation, mean).map_or(plain, |mut m| {
            m.mean_luminance = mean;
            m
        }))
    }

    fn tabulate(image: Image, rotation: f32, subtract: f32) -> Option<EnvMap> {
        let (w, h) = (image.width() as usize, image.height() as usize);
        if w == 0 || h == 0 {
            return None;
        }
        let mut conditional = Vec::with_capacity(w * h);
        let mut marginal = Vec::with_capacity(h);
        let (mut total, mut weight) = (0.0f64, 0.0f64);
        for y in 0..h {
            let sin = ((y as f32 + 0.5) / h as f32 * PI).sin();
            let mut row = 0.0f64;
            for x in 0..w {
                let p = image.get(x as i64, y as i64, true);
                let l = luminance(Vec3A::new(p[0], p[1], p[2]));
                row += f64::from(if l.is_finite() { (l - subtract).max(0.0) } else { 0.0 });
                conditional.push(row as f32);
            }
            total += row * f64::from(sin);
            weight += w as f64 * f64::from(sin);
            marginal.push(total as f32);
            if row > 0.0 {
                for c in &mut conditional[y * w..] {
                    *c /= row as f32;
                }
            }
        }
        if total <= 0.0 || !total.is_finite() {
            return None;
        }
        for m in &mut marginal {
            *m /= total as f32;
        }
        let turn = if rotation.is_finite() { (rotation / (2.0 * PI)).rem_euclid(1.0) } else { 0.0 };
        Some(EnvMap { image, turn, conditional, marginal, mean_luminance: (total / weight) as f32 })
    }

    /// The sampling tables, for an implementation that samples the image elsewhere (a GPU):
    /// the running sum over rows, then one running sum of `width` entries per row.
    pub fn sampling_tables(&self) -> (&[f32], &[f32]) {
        (&self.marginal, &self.conditional)
    }

    #[inline]
    fn uv(&self, dir: Vec3A) -> Vec2 {
        let u = dir.z.atan2(dir.x) / (2.0 * PI) + 0.5 - self.turn;
        Vec2::new(u.rem_euclid(1.0), dir.y.clamp(-1.0, 1.0).acos() / PI)
    }

    /// Radiance arriving from `dir`.
    #[inline]
    pub fn radiance(&self, dir: Vec3A) -> Rgb {
        // The pixel under the direction, unfiltered: exactly the pixels the sampling table knows,
        // so no light falls where the table has no probability.
        let uv = self.uv(dir);
        let (w, h) = (self.image.width(), self.image.height());
        let p = self.image.get(((uv.x * w as f32) as i64).min(i64::from(w) - 1), ((uv.y * h as f32) as i64).min(i64::from(h) - 1), false);
        let c = Vec3A::new(p[0], p[1], p[2]);
        if c.is_finite() { c.max(Vec3A::ZERO) } else { Vec3A::ZERO }
    }

    /// Probability of the pixel under `uv`, as a density over the unit square.
    #[inline]
    fn pdf_uv(&self, uv: Vec2) -> f32 {
        let (w, h) = (self.image.width() as usize, self.image.height() as usize);
        let (x, y) = (((uv.x * w as f32) as usize).min(w - 1), ((uv.y * h as f32) as usize).min(h - 1));
        let step = |table: &[f32], i: usize, first: usize| {
            table.get(i).copied().unwrap_or(0.0) - if i > first { table.get(i - 1).copied().unwrap_or(0.0) } else { 0.0 }
        };
        step(&self.marginal, y, 0) * step(&self.conditional, y * w + x, y * w) * (w * h) as f32
    }

    /// Density over solid angle with which [`EnvMap::sample`] returns `dir`.
    #[inline]
    pub fn pdf(&self, dir: Vec3A) -> f32 {
        let sin = (1.0 - dir.y * dir.y).max(0.0).sqrt();
        if sin <= 1e-6 { 0.0 } else { self.pdf_uv(self.uv(dir)) / (2.0 * PI * PI * sin) }
    }

    /// A direction drawn in proportion to brightness, and its density over solid angle.
    #[inline]
    pub fn sample(&self, u: Vec2) -> (Vec3A, f32) {
        let (w, h) = (self.image.width() as usize, self.image.height() as usize);
        let pick = |table: &[f32], r: f32| -> (usize, f32) {
            let i = table.partition_point(|c| *c <= r).min(table.len().saturating_sub(1));
            let lo = if i > 0 { table.get(i - 1).copied().unwrap_or(0.0) } else { 0.0 };
            let span = table.get(i).copied().unwrap_or(1.0) - lo;
            (i, if span > 0.0 { ((r - lo) / span).clamp(0.0, 0.999_999) } else { 0.5 })
        };
        let (y, fy) = pick(&self.marginal, u.y);
        let (x, fx) = pick(self.conditional.get(y * w..(y + 1) * w).unwrap_or(&[]), u.x);
        let uv = Vec2::new((x as f32 + fx) / w as f32, (y as f32 + fy) / h as f32);
        let (theta, phi) = (uv.y * PI, (uv.x + self.turn - 0.5) * 2.0 * PI);
        let dir = Vec3A::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
        (dir, self.pdf(dir))
    }
}

#[derive(Clone, Copy, Debug)]
struct TreeNode {
    centre: Vec3A,
    /// Squared radius of the sphere around the node's lights.
    radius2: f32,
    power: f32,
    /// Interior: the two children. Leaf (`right == u32::MAX`): `left` is the light.
    left: u32,
    right: u32,
}

/// The hierarchy over lights that have a position.
#[derive(Clone, Debug, Default)]
struct LightTree {
    nodes: Vec<TreeNode>,
    /// Light → the left/right turns from the root to its leaf (bit `i` set = right at depth `i`).
    paths: Vec<u64>,
}

struct TreeLight {
    lo: Vec3A,
    hi: Vec3A,
    power: f32,
}

impl LightTree {
    fn build(lights: &[TreeLight]) -> LightTree {
        let mut tree = LightTree { nodes: Vec::with_capacity(lights.len() * 2), paths: vec![0; lights.len()] };
        if lights.is_empty() {
            return tree;
        }
        let mut order: Vec<u32> = (0..lights.len() as u32).collect();
        tree.split(lights, &mut order, 0, 0);
        tree
    }

    fn split(&mut self, lights: &[TreeLight], order: &mut [u32], path: u64, depth: u32) -> u32 {
        let (mut lo, mut hi, mut power) = (Vec3A::splat(f32::INFINITY), Vec3A::splat(f32::NEG_INFINITY), 0.0f32);
        for i in order.iter() {
            if let Some(l) = lights.get(*i as usize) {
                lo = lo.min(l.lo);
                hi = hi.max(l.hi);
                power += l.power.max(0.0);
            }
        }
        let me = self.nodes.len() as u32;
        self.nodes.push(TreeNode { centre: (lo + hi) * 0.5, radius2: (hi - lo).length_squared() * 0.25, power, left: 0, right: u32::MAX });
        if order.len() <= 1 || depth >= 63 {
            let light = order.first().copied().unwrap_or(0);
            if let Some(n) = self.nodes.get_mut(me as usize) {
                n.left = light;
            }
            if let Some(p) = self.paths.get_mut(light as usize) {
                *p = path;
            }
            return me;
        }
        let extent = hi - lo;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        let mid = order.len() / 2;
        let centre = |i: &u32| lights.get(*i as usize).map_or(0.0, |l| (l.lo[axis] + l.hi[axis]) * 0.5);
        order.select_nth_unstable_by(mid, |a, b| centre(a).total_cmp(&centre(b)));
        let (a, b) = order.split_at_mut(mid);
        let left = self.split(lights, a, path, depth + 1);
        let right = self.split(lights, b, path | (1 << depth), depth + 1);
        if let Some(n) = self.nodes.get_mut(me as usize) {
            n.left = left;
            n.right = right;
        }
        me
    }

    #[inline]
    fn importance(&self, node: u32, p: Vec3A) -> f32 {
        let Some(n) = self.nodes.get(node as usize) else { return 0.0 };
        // Inside the node's sphere distance says nothing; treat the lights as one radius away.
        n.power / (n.centre - p).length_squared().max(n.radius2).max(1e-12)
    }

    /// Probability of going left at `node` when shading `p`.
    #[inline]
    fn left_probability(&self, node: &TreeNode, p: Vec3A) -> f32 {
        let (a, b) = (self.importance(node.left, p), self.importance(node.right, p));
        if a + b > 0.0 && (a + b).is_finite() { a / (a + b) } else { 0.5 }
    }

    /// A light and the probability with which it was chosen.
    #[inline]
    fn sample(&self, p: Vec3A, mut u: f32) -> Option<(u32, f32)> {
        let mut node = self.nodes.first()?;
        let mut pdf = 1.0;
        for _ in 0..64 {
            if node.right == u32::MAX {
                return Some((node.left, pdf));
            }
            let pl = self.left_probability(node, p);
            let next = if u < pl {
                u /= pl;
                pdf *= pl;
                node.left
            } else {
                u = (u - pl) / (1.0 - pl);
                pdf *= 1.0 - pl;
                node.right
            };
            node = self.nodes.get(next as usize)?;
        }
        None
    }

    /// Probability with which [`LightTree::sample`] returns `light` when shading `p`.
    #[inline]
    fn pdf(&self, light: u32, p: Vec3A) -> f32 {
        let Some(mut path) = self.paths.get(light as usize).copied() else { return 0.0 };
        let Some(mut node) = self.nodes.first() else { return 0.0 };
        let mut pdf = 1.0;
        for _ in 0..64 {
            if node.right == u32::MAX {
                return if node.left == light { pdf } else { 0.0 };
            }
            let pl = self.left_probability(node, p);
            let next = if path & 1 == 0 {
                pdf *= pl;
                node.left
            } else {
                pdf *= 1.0 - pl;
                node.right
            };
            path >>= 1;
            match self.nodes.get(next as usize) {
                Some(n) => node = n,
                None => return 0.0,
            }
        }
        0.0
    }
}

/// Everything that emits, with the tables used to choose one light per shading point.
#[derive(Clone, Debug, Default)]
pub struct Lights {
    pub emissive: Vec<EmissiveTri>,
    /// Point and spot lights first, then directional lights and suns.
    pub analytic: Vec<Light>,
    /// The group and link of each analytic light (missing ones are [`LightTag::NONE`]).
    pub analytic_tags: Vec<LightTag>,
    /// The group and link of the environment.
    pub env_tag: LightTag,
    /// Constant radiance arriving from every direction that leaves the scene.
    pub environment: Vec3,
    /// An image of the surroundings; replaces `environment` when present.
    pub env_map: Option<EnvMap>,
    /// The least share (0 to 1) of the light samples that go to lights with a position, whatever
    /// their power. By power alone the sky over a wide scene leaves almost none for a fire that
    /// lights only what is near it, and its light arrives as rare bright dots.
    pub near_share: f32,
    /// Triangle index → index into `emissive` (`u32::MAX` for the rest).
    tri_slot: Vec<u32>,
    /// Running sum of selection probabilities by power: emissive triangles, analytic lights,
    /// environment.
    cdf: Vec<f32>,
    /// How many entries of `cdf` have a position (and so are in the tree).
    positional: usize,
    tree: LightTree,
    /// Suns with a disk: axis, tangent of the angular radius, irradiance, selection probability,
    /// group and link.
    suns: Vec<(Vec3A, f32, Vec3A, f32, LightTag)>,
}

/// Smallest tangent of a sun's angular radius that counts as a disk rather than a point.
const SUN_DISK_MIN: f32 = 1e-6;

/// Density over solid angle of a point of a sun's disk, `cos` away from its axis: the disk is
/// sampled evenly on the plane one unit along the axis.
#[inline]
fn sun_density(tan_radius: f32, cos: f32) -> f32 {
    1.0 / (PI * tan_radius * tan_radius * cos * cos * cos)
}

const NO_SLOT: u32 = u32::MAX;

impl Lights {
    pub fn is_empty(&self) -> bool {
        self.cdf.is_empty()
    }

    pub fn has_environment(&self) -> bool {
        self.env_map.is_some() || self.environment.max_element() > 0.0
    }

    pub(crate) fn build(&mut self, positions: &[[Vec3; 3]], scene_radius: f32) {
        // Lights with a position come first, so one range of the table belongs to the tree; each
        // light keeps its tag.
        self.analytic_tags.resize(self.analytic.len(), LightTag::NONE);
        let mut tagged: Vec<(Light, LightTag)> = self.analytic.iter().copied().zip(self.analytic_tags.iter().copied()).collect();
        tagged.sort_by_key(|(l, _)| l.positional().is_none());
        (self.analytic, self.analytic_tags) = tagged.into_iter().unzip();
        let mut power = Vec::with_capacity(self.emissive.len() + self.analytic.len() + 1);
        let mut tree_lights = Vec::new();
        self.tri_slot = vec![NO_SLOT; positions.len()];
        for (slot, e) in self.emissive.iter().enumerate() {
            if let Some(s) = self.tri_slot.get_mut(e.tri as usize) {
                *s = slot as u32;
            }
            let sides = if e.two_sided { 2.0 } else { 1.0 };
            let p = luminance(e.radiance.into()) * e.area * PI * sides;
            power.push(p);
            let t = positions.get(e.tri as usize).copied().unwrap_or([Vec3::ZERO; 3]);
            tree_lights.push(TreeLight { lo: Vec3A::from(t[0].min(t[1]).min(t[2])), hi: Vec3A::from(t[0].max(t[1]).max(t[2])), power: p });
        }
        let r2 = scene_radius * scene_radius;
        for l in &self.analytic {
            let p = match *l {
                Light::Point { intensity, .. } => luminance(intensity.into()) * 4.0 * PI,
                Light::Spot { intensity, cone_angle, .. } => luminance(intensity.into()) * 2.0 * PI * (1.0 - cone_angle.clamp(0.0, PI).cos()),
                Light::Directional { irradiance, .. } | Light::Sun { irradiance, .. } => luminance(irradiance.into()) * PI * r2,
            };
            power.push(p);
            if let Some(at) = l.positional() {
                tree_lights.push(TreeLight { lo: at.into(), hi: at.into(), power: p });
            }
        }
        self.positional = tree_lights.len();
        self.tree = LightTree::build(&tree_lights);
        let env = self.env_map.as_ref().map_or(luminance(self.environment.into()), |m| m.mean_luminance);
        if env > 0.0 {
            power.push(env * 4.0 * PI * PI * r2);
        }
        let sum = |p: &[f32]| p.iter().map(|p| f64::from(p.max(0.0))).sum::<f64>();
        let (near, far) = power.split_at_mut(self.positional);
        let (n, f) = (sum(near), sum(far));
        let share = if self.near_share.is_finite() { f64::from(self.near_share.clamp(0.0, 0.95)) } else { 0.0 };
        if n > 0.0 && f > 0.0 && n < share * (n + f) {
            // Fewer samples for the lights without a position, at the same total.
            let down = (n / f * (1.0 - share) / share) as f32;
            far.iter_mut().for_each(|p| *p *= down);
        }
        let total = sum(&power);
        self.cdf.clear();
        if total <= 0.0 || !total.is_finite() {
            // Lights that carry no measurable power are chosen uniformly.
            let n = power.len();
            self.cdf.extend((1..=n).map(|i| i as f32 / n as f32));
        } else {
            let mut acc = 0.0f64;
            for p in &power {
                acc += f64::from(p.max(0.0));
                self.cdf.push((acc / total) as f32);
            }
            if let Some(last) = self.cdf.last_mut() {
                *last = 1.0;
            }
        }
        self.suns.clear();
        for (j, l) in self.analytic.iter().enumerate() {
            if let Light::Sun { direction, irradiance, angular_radius } = *l {
                let (axis, tan) = (Vec3A::from(direction).normalize_or_zero(), angular_radius.clamp(0.0, 0.5).tan());
                if axis != Vec3A::ZERO && tan > SUN_DISK_MIN {
                    let tag = self.analytic_tags.get(j).copied().unwrap_or_default();
                    self.suns.push((axis, tan, irradiance.into(), self.pmf(self.emissive.len() + j), tag));
                }
            }
        }
    }

    /// Radiance of the sun disks around `dir` (a direction that leaves the scene), and the
    /// density over solid angle with which [`Lights::sample`] picks `dir` on them.
    #[inline]
    pub fn sun_radiance(&self, dir: Vec3A) -> (Rgb, f32) {
        let (mut radiance, mut pdf) = (Vec3A::ZERO, 0.0);
        for (axis, tan, irradiance, pmf, _) in &self.suns {
            let cos = dir.dot(*axis);
            if cos > 0.0 && (1.0 - cos * cos).max(0.0) <= tan * tan * cos * cos {
                let density = sun_density(*tan, cos);
                radiance += *irradiance * density;
                pdf += pmf * density;
            }
        }
        (radiance, pdf)
    }

    /// Each sun disk around `dir` on its own: its radiance and its tag (what
    /// [`Lights::sun_radiance`] adds up), for light linking and light groups.
    #[inline]
    pub fn sun_hits(&self, dir: Vec3A) -> impl Iterator<Item = (Rgb, LightTag)> + '_ {
        self.suns.iter().filter_map(move |(axis, tan, irradiance, _, tag)| {
            let cos = dir.dot(*axis);
            (cos > 0.0 && (1.0 - cos * cos).max(0.0) <= tan * tan * cos * cos).then(|| (*irradiance * sun_density(*tan, cos), *tag))
        })
    }

    /// The tag of entry `entry` of [`Lights::selection_cdf`]: an emissive triangle's, an analytic
    /// light's or the environment's.
    #[inline]
    pub fn tag(&self, entry: u32) -> LightTag {
        let e = entry as usize;
        if let Some(t) = self.emissive.get(e) {
            return t.tag;
        }
        match e.checked_sub(self.emissive.len()).and_then(|j| self.analytic_tags.get(j)) {
            Some(t) => *t,
            None => self.env_tag,
        }
    }

    /// The tag of the emissive triangle `tri` (none for a triangle that does not emit).
    #[inline]
    pub fn tri_tag(&self, tri: u32) -> LightTag {
        self.emissive_slot(tri).and_then(|s| self.emissive.get(s as usize)).map_or(LightTag::NONE, |e| e.tag)
    }

    /// The running sum of selection probabilities by power, in the order emissive triangles,
    /// analytic lights, environment.
    pub fn selection_cdf(&self) -> &[f32] {
        &self.cdf
    }

    /// The emissive slot of a triangle, if it emits.
    pub fn emissive_slot(&self, tri: u32) -> Option<u32> {
        self.tri_slot.get(tri as usize).copied().filter(|s| *s != NO_SLOT)
    }

    /// Probability with which entry `entry` of [`Lights::selection_cdf`] is chosen by power.
    #[inline]
    pub fn pmf(&self, entry: usize) -> f32 {
        let hi = self.cdf.get(entry).copied().unwrap_or(0.0);
        let lo = if entry == 0 { 0.0 } else { self.cdf.get(entry - 1).copied().unwrap_or(0.0) };
        hi - lo
    }

    /// How many entries of [`Lights::selection_cdf`] have a position (and so are in the tree);
    /// they come first.
    pub fn positional_count(&self) -> usize {
        self.positional
    }

    /// The light tree as plain words, eight per node, for an implementation that descends it
    /// elsewhere (a GPU): the bits of the centre (3 floats), the squared radius and the power,
    /// then the left and right child (a leaf has `u32::MAX` on the right and its light on the
    /// left), then zero. The second list holds, per light, the left/right turns from the root to
    /// its leaf (bit `i` set = right at depth `i`).
    pub fn tree_words(&self) -> (Vec<u32>, &[u64]) {
        let mut words = Vec::with_capacity(self.tree.nodes.len() * 8);
        for n in &self.tree.nodes {
            words.extend([n.centre.x.to_bits(), n.centre.y.to_bits(), n.centre.z.to_bits(), n.radius2.to_bits(), n.power.to_bits(), n.left, n.right, 0]);
        }
        (words, &self.tree.paths)
    }

    /// Probability that a light with a position is chosen at all.
    #[inline]
    pub fn positional_mass(&self) -> f32 {
        if self.positional == 0 { 0.0 } else { self.cdf.get(self.positional - 1).copied().unwrap_or(0.0) }
    }

    /// Probability of choosing positional light `entry` when shading `p`.
    #[inline]
    fn select_pdf(&self, entry: usize, p: Vec3A, mode: LightSampling) -> f32 {
        match mode {
            LightSampling::Power => self.pmf(entry),
            LightSampling::Tree => self.positional_mass() * self.tree.pdf(entry as u32, p),
        }
    }

    /// Density over solid angle with which [`Lights::sample`] reaches a point on emissive
    /// triangle `tri` from `p`, at `distance`, under the angle whose cosine is `cos_light`.
    #[inline]
    pub fn pdf_triangle(&self, tri: u32, p: Vec3A, distance: f32, cos_light: f32, mode: LightSampling) -> f32 {
        let Some(slot) = self.emissive_slot(tri) else { return 0.0 };
        let Some(e) = self.emissive.get(slot as usize) else { return 0.0 };
        let cos = cos_light.abs();
        if cos <= 0.0 || e.area <= 0.0 {
            return 0.0;
        }
        self.select_pdf(slot as usize, p, mode) * distance * distance / (e.area * cos)
    }

    /// Density with which [`Lights::sample`] picks direction `dir` leaving the scene.
    #[inline]
    pub fn pdf_environment(&self, dir: Vec3A) -> f32 {
        if !self.has_environment() {
            return 0.0;
        }
        let pmf = self.pmf(self.cdf.len().saturating_sub(1));
        pmf * self.env_map.as_ref().map_or(1.0 / (4.0 * PI), |m| m.pdf(dir))
    }

    /// Radiance arriving from `dir` from outside the scene.
    #[inline]
    pub fn environment_radiance(&self, dir: Vec3A) -> Rgb {
        self.env_map.as_ref().map_or(self.environment.into(), |m| m.radiance(dir))
    }

    /// Radiance an emissive triangle sends towards a viewer on its front (`front`) or back side.
    #[inline]
    pub fn emitted(&self, tri: u32, front: bool) -> Option<Rgb> {
        let e = self.emissive.get(self.emissive_slot(tri)? as usize)?;
        (front || e.two_sided).then(|| e.radiance.into())
    }

    /// Choose a light for the shading point `p` with `pick`: its entry in
    /// [`Lights::selection_cdf`] and the probability with which it was chosen.
    #[inline]
    pub fn pick(&self, p: Vec3A, pick: f32, mode: LightSampling) -> Option<(u32, f32)> {
        if self.cdf.is_empty() {
            return None;
        }
        let mass = self.positional_mass();
        let (entry, pmf) = if mode == LightSampling::Tree && pick < mass {
            let (light, pdf) = self.tree.sample(p, pick / mass)?;
            (light, pdf * mass)
        } else {
            let entry = self.cdf.partition_point(|c| *c <= pick).min(self.cdf.len() - 1);
            (entry as u32, self.pmf(entry))
        };
        (pmf > 0.0).then_some((entry, pmf))
    }

    /// Probability with which [`Lights::pick`] chooses `entry` when shading `p`.
    #[inline]
    pub fn selection_pdf(&self, entry: u32, p: Vec3A, mode: LightSampling) -> f32 {
        let entry = entry as usize;
        if entry < self.positional { self.select_pdf(entry, p, mode) } else { self.pmf(entry) }
    }

    /// Choose a light with `pick` and a point on it with `u`, as seen from `p`.
    #[inline]
    pub fn sample(&self, positions: &[[Vec3; 3]], p: Vec3A, pick: f32, u: Vec2, mode: LightSampling) -> Option<LightSample> {
        let (entry, pmf) = self.pick(p, pick, mode)?;
        let lp = self.point(positions, entry, p, u)?;
        Some(LightSample { wi: lp.wi, distance: lp.distance, radiance: lp.contrib * lp.to_solid, pdf: pmf * lp.density * lp.to_solid, delta: lp.delta, entry })
    }

    /// The point `u` of light `entry` as seen from `p`, whatever chose the light. `None` when
    /// the point sends nothing towards `p` (it faces away, or the light has no area).
    #[inline]
    pub fn point(&self, positions: &[[Vec3; 3]], entry: u32, p: Vec3A, u: Vec2) -> Option<LightPoint> {
        let entry = entry as usize;
        if let Some(e) = self.emissive.get(entry) {
            let t = positions.get(e.tri as usize)?;
            let (p0, p1, p2) = (Vec3A::from(t[0]), Vec3A::from(t[1]), Vec3A::from(t[2]));
            let (b1, b2) = uniform_triangle(u);
            let q = p0 + (p1 - p0) * b1 + (p2 - p0) * b2;
            let d = q - p;
            let dist2 = d.length_squared();
            if dist2 <= 0.0 {
                return None;
            }
            let distance = dist2.sqrt();
            let wi = d / distance;
            let n = (p1 - p0).cross(p2 - p0).normalize_or_zero();
            let cos = -wi.dot(n);
            if cos == 0.0 || (cos < 0.0 && !e.two_sided) || e.area <= 0.0 {
                return None;
            }
            let cos = cos.abs();
            return Some(LightPoint {
                wi,
                distance,
                contrib: Vec3A::from(e.radiance) * (cos / dist2),
                density: 1.0 / e.area,
                to_solid: dist2 / cos,
                delta: false,
            });
        }
        if let Some(l) = self.analytic.get(entry - self.emissive.len()) {
            let delta = |wi: Vec3A, distance: f32, contrib: Rgb| Some(LightPoint { wi, distance, contrib, density: 1.0, to_solid: 1.0, delta: true });
            return match *l {
                Light::Point { position, intensity } => {
                    let d = Vec3A::from(position) - p;
                    let dist2 = d.length_squared();
                    if dist2 > 0.0 { delta(d / dist2.sqrt(), dist2.sqrt(), Vec3A::from(intensity) / dist2) } else { None }
                }
                Light::Spot { position, direction, intensity, cone_angle, blend } => {
                    let d = Vec3A::from(position) - p;
                    let dist2 = d.length_squared();
                    if dist2 <= 0.0 {
                        return None;
                    }
                    let wi = d / dist2.sqrt();
                    let falloff = spot_falloff(-wi.dot(Vec3A::from(direction).normalize_or_zero()), cone_angle, blend);
                    if falloff > 0.0 { delta(wi, dist2.sqrt(), Vec3A::from(intensity) * (falloff / dist2)) } else { None }
                }
                Light::Directional { direction, irradiance } => {
                    let wi = Vec3A::from(direction).normalize_or_zero();
                    if wi != Vec3A::ZERO { delta(wi, f32::INFINITY, irradiance.into()) } else { None }
                }
                Light::Sun { direction, irradiance, angular_radius } => {
                    let axis = Vec3A::from(direction).normalize_or_zero();
                    if axis == Vec3A::ZERO {
                        return None;
                    }
                    // A point on the sun's disk; the irradiance is spread evenly over it.
                    let tan = angular_radius.clamp(0.0, 0.5).tan();
                    let d = concentric_disk(u) * tan;
                    let local = Vec3A::new(d.x, d.y, 1.0).normalize();
                    let wi = Frame::new(axis).to_world(local);
                    if tan > SUN_DISK_MIN {
                        // A disk in the sky: radiance and a density over solid angle, whose ratio
                        // is the irradiance, so BSDF sampling can be weighted against it.
                        let density = sun_density(tan, local.z);
                        Some(LightPoint { wi, distance: f32::INFINITY, contrib: Vec3A::from(irradiance) * density, density, to_solid: 1.0, delta: false })
                    } else {
                        delta(wi, f32::INFINITY, irradiance.into())
                    }
                }
            };
        }
        match &self.env_map {
            Some(map) => {
                let (wi, pdf) = map.sample(u);
                (pdf > 0.0).then(|| LightPoint { wi, distance: f32::INFINITY, contrib: map.radiance(wi), density: pdf, to_solid: 1.0, delta: false })
            }
            None => Some(LightPoint {
                wi: uniform_sphere(u),
                distance: f32::INFINITY,
                contrib: self.environment.into(),
                density: 1.0 / (4.0 * PI),
                to_solid: 1.0,
                delta: false,
            }),
        }
    }
}

/// A point on a light as seen from one shading point, in the measure the light is sampled in
/// (area for emissive triangles, solid angle for suns and the environment, a count for point
/// and spot lights). A receiver gets `bsdf × contrib` from it per unit of that measure.
#[derive(Clone, Copy, Debug)]
pub struct LightPoint {
    /// Unit direction from the shaded point towards the light.
    pub wi: Vec3A,
    pub distance: f32,
    /// Radiance times the geometry term (`cos / distance²` for an emissive triangle).
    pub contrib: Rgb,
    /// Density of the point on its light in its measure, the choice of the light excluded.
    pub density: f32,
    /// Multiply `density` by this to get a density over solid angle (`distance² / cos` for an
    /// emissive triangle, 1 otherwise).
    pub to_solid: f32,
    pub delta: bool,
}

/// How much of a spot light reaches a direction whose cosine to the axis is `cos`.
#[inline]
pub fn spot_falloff(cos: f32, cone_angle: f32, blend: f32) -> f32 {
    let outer = cone_angle.clamp(1e-3, PI);
    let inner = outer * (1.0 - blend.clamp(0.0, 1.0));
    let (co, ci) = (outer.cos(), inner.cos());
    if cos <= co {
        0.0
    } else if cos >= ci || ci - co < 1e-6 {
        1.0
    } else {
        let t = (cos - co) / (ci - co);
        t * t * (3.0 - 2.0 * t)
    }
}
