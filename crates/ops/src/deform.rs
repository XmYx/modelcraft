//! Deformers: functions of position that bend, twist, taper, ripple, round, bulge, squash,
//! smooth, displace or shrink-wrap a mesh. A deformer works in its own frame (`to_local` /
//! `to_parent` matrices supplied by the scene) along its Y axis, over a box: the mesh's own
//! extent, or one the deformer carries ([`Limits`]).
//!
//! The pointwise deformers (bend to squash) are functions of one point. Smoothing and
//! displacement also need the mesh's connections and normals, and shrink-wrapping a target
//! surface, which a [`Context`] supplies. Falloff fields weigh them all through
//! [`Context::weight`].
//!
//! The formula deformer moves each point by the value of a formula (the expression language of
//! the animation crate) over where the point is and the time. It parses its formula once per
//! evaluation and caps its work at [`MAX_FORMULA_WORK`] steps (points times formula nodes).

use glam::{Mat4, Vec3};
use modelcraft_anim::expr::Expr;
use serde::{Deserialize, Serialize};

use crate::PolyMesh;
use crate::bvh::TriBvh;

/// Most smoothing passes one deformer makes.
pub const MAX_SMOOTH_ITERATIONS: u32 = 100;
/// Most noise octaves a displacement adds up.
pub const MAX_OCTAVES: u32 = 6;
/// Most steps one formula deformer takes in one evaluation: the points times the nodes of its
/// formula. A deformer over it leaves the mesh alone and says so ([`Deformer::problem`]).
pub const MAX_FORMULA_WORK: usize = 1 << 26;
/// Most points one wrap deformer binds (each holds 36 bytes).
pub const MAX_WRAP_POINTS: usize = 2_000_000;
/// Most relaxing passes a collision deformer makes.
pub const MAX_COLLIDE_PASSES: u32 = 50;
/// Most corners an exploded mesh holds: every face gets its own corners, so this caps the copy.
pub const MAX_EXPLODE_CORNERS: usize = 8_000_000;
/// Most polyline points an along-spline deformer reads.
pub const MAX_CURVE_POINTS: usize = 1_000_000;

/// The direction a formula deformer moves points along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Along {
    /// The surface normal at the point.
    #[default]
    Normal,
    /// The deformer's own X, Y or Z axis.
    X,
    Y,
    Z,
    /// Away from the deformer's Y axis.
    Radial,
}

impl Along {
    pub const ALL: [Along; 5] = [Along::Normal, Along::X, Along::Y, Along::Z, Along::Radial];
    pub fn id(self) -> &'static str {
        match self {
            Along::Normal => "normal",
            Along::X => "x",
            Along::Y => "y",
            Along::Z => "z",
            Along::Radial => "radial",
        }
    }
}

/// The time a deformer is evaluated at, for formulas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Time {
    pub frame: f64,
    pub seconds: f64,
}

/// The names a formula deformer reads.
pub const FORMULA_NAMES: &[&str] = &["x", "y", "z", "r", "t", "i", "n", "time", "frame"];

fn default_formula() -> String {
    "sin(y * 4 + time * 3) * 0.1".into()
}
fn one() -> f32 {
    1.0
}
fn half() -> f32 {
    0.5
}
fn tenth() -> f32 {
    0.1
}
fn five() -> u32 {
    5
}

/// Most wrinkles one wrinkle deformer folds.
pub const MAX_WRINKLES: u32 = 1000;
fn y_axis() -> Along {
    Along::Y
}

/// How far the deformation reaches along the deformer's box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitMode {
    /// Full effect inside the box, and the end value held beyond it: a bend carries on straight,
    /// a twist keeps its last angle. The way the deformers always worked.
    #[default]
    Limited,
    /// The effect carries on past the box in the same way: a twist keeps turning.
    Unlimited,
    /// Only points inside the box are touched; the others stay put.
    WithinBox,
}

pub const LIMIT_MODES: &[&str] = &["limited", "unlimited", "within_box"];

impl LimitMode {
    pub fn name(self) -> &'static str {
        match self {
            LimitMode::Limited => "limited",
            LimitMode::Unlimited => "unlimited",
            LimitMode::WithinBox => "within_box",
        }
    }
    pub fn from_name(n: &str) -> Option<LimitMode> {
        [LimitMode::Limited, LimitMode::Unlimited, LimitMode::WithinBox].into_iter().find(|m| m.name() == n)
    }
}

/// The box a deformer works over and how it treats what lies outside.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default)]
    pub mode: LimitMode,
    /// Use the box that just fits the mesh (in the deformer's frame) instead of `size`.
    #[serde(default = "yes")]
    pub fit_to_parent: bool,
    /// The box's full size, centred on the deformer's origin, when it does not fit the mesh.
    #[serde(default = "two")]
    pub size: Vec3,
    /// On a deformer inside a group: act on every mesh in the group, each in the deformer's
    /// frame and over its box (`size`, the same for every mesh), so the group deforms as one.
    /// Off, a deformer in a group does nothing, as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub whole_group: bool,
}

fn yes() -> bool {
    true
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn two() -> Vec3 {
    Vec3::splat(2.0)
}

impl Default for Limits {
    fn default() -> Self {
        Limits { mode: LimitMode::Limited, fit_to_parent: true, size: two(), whole_group: false }
    }
}

impl Limits {
    pub fn sanitized(self) -> Limits {
        let s = |v: f32| if v.is_finite() { v.abs().clamp(1e-4, 100_000.0) } else { 2.0 };
        Limits { size: Vec3::new(s(self.size.x), s(self.size.y), s(self.size.z)), ..self }
    }
}

/// What a displacement reads its height from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplaceSource {
    /// Seeded fractal noise.
    #[default]
    Noise,
    /// The falloff fields inside the deformer: their weight is the height, so a field shapes a
    /// bump rather than limiting where the deformer acts.
    Field,
}

/// Which side of the target a collision deformer keeps the points on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollideSide {
    /// Points that went into the target are pushed back out: the target dents the mesh.
    #[default]
    Outside,
    /// Points that left the target are pulled back in: the mesh stays inside it.
    Inside,
}

/// Where one point of a wrapped mesh sits relative to the target surface when it was bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WrapPoint {
    /// The target triangle nearest the point.
    pub tri: u32,
    /// The nearest place on it, as the weights of its second and third corners.
    pub uv: [f32; 2],
    /// The point seen from that place, in the triangle's own frame (along its first edge, its
    /// normal, and the third direction).
    pub local: [f32; 3],
    /// The point itself when it was bound.
    pub at: [f32; 3],
}

/// What binding a wrap deformer records: each point's place on the target as it was then.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WrapBind {
    /// How many triangles the target had; a target whose shape changed needs binding again.
    pub triangles: u32,
    pub points: Vec<WrapPoint>,
}

impl WrapBind {
    pub fn heap_bytes(&self) -> usize {
        self.points.len() * std::mem::size_of::<WrapPoint>()
    }
}

/// The frame of a triangle a wrap measures in: its first corner, its first edge direction, its
/// normal and the direction across both. `None` for a flat or broken triangle.
fn tri_frame([a, b, c]: [Vec3; 3]) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
    let e1 = (b - a).normalize_or_zero();
    let n = (b - a).cross(c - a).normalize_or_zero();
    if e1 == Vec3::ZERO || n == Vec3::ZERO || !a.is_finite() {
        return None;
    }
    Some((a, e1, n, n.cross(e1)))
}

/// Bind `points` to the surface of `target` (both in the same space): each point records the
/// nearest place on the target and where it sits from there. More than [`MAX_WRAP_POINTS`]
/// points, or an empty target, gives `None`.
pub fn bind_wrap(points: &[Vec3], target: &TriBvh) -> Option<WrapBind> {
    if points.len() > MAX_WRAP_POINTS || target.is_empty() || target.len() > u32::MAX as usize {
        return None;
    }
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        let hit = target.closest(*p);
        let bound = hit.and_then(|h| {
            let t = target.triangle(h.tri)?;
            let (a, e1, n, e2) = tri_frame(t)?;
            let (u, v) = barycentric(h.point, t);
            let d = *p - (a + (t[1] - a) * u + (t[2] - a) * v);
            Some(WrapPoint { tri: h.tri, uv: [u, v], local: [d.dot(e1), d.dot(n), d.dot(e2)], at: p.to_array() })
        });
        // A point with no usable triangle stays where the deformers before put it.
        out.push(bound.unwrap_or(WrapPoint { tri: u32::MAX, uv: [0.0; 2], local: [0.0; 3], at: p.to_array() }));
    }
    Some(WrapBind { triangles: target.len() as u32, points: out })
}

/// The weights of the second and third corners of `t` at `p` (a point on its plane).
fn barycentric(p: Vec3, [a, b, c]: [Vec3; 3]) -> (f32, f32) {
    let (e1, e2, d) = (b - a, c - a, p - a);
    let (d11, d12, d22) = (e1.dot(e1), e1.dot(e2), e2.dot(e2));
    let (d1, d2) = (d.dot(e1), d.dot(e2));
    let den = d11 * d22 - d12 * d12;
    if den.abs() < 1e-20 {
        return (0.0, 0.0);
    }
    ((d22 * d1 - d12 * d2) / den, (d11 * d2 - d12 * d1) / den)
}

/// How a shrink-wrap finds its place on the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapMode {
    /// The nearest point of the target surface.
    #[default]
    Closest,
    /// Along the deformer's Y axis, to the nearest surface either way.
    Project,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Deformer {
    /// Bend around Z by `angle` degrees over the height.
    Bend { angle: f32 },
    /// Rotate around Y by up to `angle` degrees at the top.
    Twist { angle: f32 },
    /// Scale X and Z by `1 + amount` at the top.
    Taper { amount: f32 },
    /// Sine ripple along Y: `amplitude` in scene units, `frequency` in waves per unit.
    Ripple { amplitude: f32, frequency: f32 },
    /// Pull every point towards the mean radius (`amount` 0..1).
    Round { amount: f32 },
    /// Slide points sideways in proportion to their height above the bottom: `x` and `z` are how
    /// far the top moves per unit of height (the bottom stays put).
    Shear { x: f32, z: f32 },
    /// Swell the middle: points move away from the Y axis by up to `amount` of their distance,
    /// most at mid-height, not at all at either end.
    Bulge { amount: f32 },
    /// Squash (`amount` below 0) or stretch (above) along Y about the box centre, keeping the
    /// volume: the other two axes scale by `1 / sqrt(1 + amount)`.
    Squash { amount: f32 },
    /// Move every point towards the average of its neighbours, `iterations` times, by `strength`.
    Smooth { iterations: u32, strength: f32 },
    /// Smooth only what the deformers before this one did: the offset of each point from where it
    /// started is smoothed, so the mesh's own fine detail stays.
    DeltaSmooth { iterations: u32, strength: f32 },
    /// Smooth the surface while keeping its volume: each pass draws the points towards their
    /// neighbours and then pushes them back out a little further (Taubin's two-step smoothing), so
    /// bumps fade but the shape does not shrink as with Smooth.
    Relax { iterations: u32, strength: f32 },
    /// Push points along their normals by noise (or by the fields' weight) of up to `amplitude`.
    Displace { amplitude: f32, scale: f32, octaves: u32, seed: u32, source: DisplaceSource },
    /// Pull points onto the surface of the target object, keeping `offset` away from it.
    ShrinkWrap { mode: WrapMode, offset: f32 },
    /// Keep the points on one side of the target object's surface, `offset` away from it; then
    /// relax the points that were not pushed, `passes` times, so the dent spreads softly (a
    /// relaxed point that crosses the surface is pushed back).
    Collide {
        #[serde(default)]
        side: CollideSide,
        #[serde(default)]
        offset: f32,
        #[serde(default)]
        passes: u32,
    },
    /// Make the mesh follow the target object (a cage or any surface) as it moves and changes
    /// shape: each point keeps where it sat from the target when it was bound, by `strength`.
    Wrap {
        #[serde(default = "one")]
        strength: f32,
        /// The binding (none until the deformer is bound).
        #[serde(default)]
        bind: Option<std::sync::Arc<WrapBind>>,
    },
    /// Bend the mesh along a spline: the deformer's `axis` is laid along the curve from `offset`
    /// (0 its start, 1 its end), and the two other axes follow the curve's turning frame, rolled
    /// by `roll` degrees. With `stretch` the mesh's length fits the whole curve. The target
    /// object is a spline.
    AlongSpline {
        #[serde(default = "y_axis")]
        axis: Along,
        #[serde(default)]
        offset: f32,
        #[serde(default)]
        stretch: bool,
        #[serde(default)]
        roll: f32,
    },
    /// Break the mesh into its faces and send them away from the deformer's origin: by
    /// `distance` at full `strength` (keyable, 0 to 1), falling by `gravity` along the deformer's
    /// -Y, each face turned by up to `spin` degrees about a seeded random axis. It changes the
    /// mesh's points, so it runs after the rest of the stack.
    Explode {
        #[serde(default = "half")]
        strength: f32,
        #[serde(default = "one")]
        distance: f32,
        #[serde(default)]
        spin: f32,
        #[serde(default)]
        gravity: f32,
        #[serde(default)]
        seed: u32,
    },
    /// Wave the mesh like a flag or grass in the wind: points move along the deformer's Z by
    /// `amplitude`, growing from nothing at the bottom of the box to full at the top, in waves
    /// `wavelength` long running along X at `speed` units per second, with a faster `flutter`
    /// (a fraction of the amplitude) on top.
    Wind {
        #[serde(default = "tenth")]
        amplitude: f32,
        #[serde(default = "one")]
        wavelength: f32,
        #[serde(default = "one")]
        speed: f32,
        #[serde(default)]
        flutter: f32,
    },
    /// Melt the mesh onto the bottom of its box: by `amount` (0 to 1, keyable) points sink
    /// toward the floor, unevenly by seeded noise, and spread outward there by `spread`.
    Melt {
        #[serde(default = "half")]
        amount: f32,
        #[serde(default = "half")]
        spread: f32,
        #[serde(default)]
        seed: u32,
    },
    /// Push every point out along its normal by `amount` (in by a negative amount), so the mesh
    /// swells or thins evenly.
    Inflate {
        #[serde(default = "tenth")]
        amount: f32,
    },
    /// Make the mesh follow a spline (the target) where it runs close to it: each point within
    /// `radius` of the curve as it was bound moves as the nearest place on the curve has moved
    /// since, fully at the curve and fading to nothing at `radius`, by `strength`.
    Wire {
        #[serde(default = "half")]
        radius: f32,
        #[serde(default = "one")]
        strength: f32,
        /// The curve when it was bound, in the mesh's space (none until it is bound).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rest: Option<std::sync::Arc<Vec<Vec3>>>,
    },
    /// Fold the surface into `count` parallel wrinkles across the deformer's X, each up to
    /// `depth` deep along the normals, fading out toward the edges of the box in X and Z.
    Wrinkle {
        #[serde(default = "five")]
        count: u32,
        #[serde(default = "tenth")]
        depth: f32,
    },
    /// Push the points out of a sphere of `radius` around the deformer's origin, so the mesh
    /// takes a round dent or bulge where the sphere meets it; `soft` rounds the edge of the dent.
    PushSphere {
        #[serde(default = "half")]
        radius: f32,
        #[serde(default)]
        soft: f32,
    },
    /// Move each point `amount` times the value of `expr` along `along`. The formula reads `x`,
    /// `y`, `z` (the point in the deformer's frame), `r` (its distance from the deformer's
    /// origin), `t` (its height through the box, 0 at the bottom and 1 at the top), `i` and `n`
    /// (its index and the number of points), `time` (seconds) and `frame`.
    Formula {
        #[serde(default = "default_formula")]
        expr: String,
        #[serde(default)]
        along: Along,
        #[serde(default = "one")]
        amount: f32,
    },
}

pub const KINDS: &[&str] = &[
    "bend",
    "twist",
    "taper",
    "ripple",
    "round",
    "shear",
    "bulge",
    "squash",
    "smooth",
    "delta_smooth",
    "relax",
    "displace",
    "shrink_wrap",
    "collide",
    "wrap",
    "along_spline",
    "explode",
    "formula",
    "wind",
    "melt",
    "inflate",
    "wire",
    "wrinkle",
    "push_sphere",
];

impl Deformer {
    pub fn default_of(kind: &str) -> Option<Deformer> {
        Some(match kind {
            "bend" => Deformer::Bend { angle: 90.0 },
            "twist" => Deformer::Twist { angle: 90.0 },
            "taper" => Deformer::Taper { amount: -0.5 },
            "ripple" => Deformer::Ripple { amplitude: 0.1, frequency: 2.0 },
            "round" => Deformer::Round { amount: 1.0 },
            "shear" => Deformer::Shear { x: 0.5, z: 0.0 },
            "bulge" => Deformer::Bulge { amount: 0.5 },
            "squash" => Deformer::Squash { amount: 0.5 },
            "smooth" => Deformer::Smooth { iterations: 5, strength: 0.5 },
            "delta_smooth" => Deformer::DeltaSmooth { iterations: 5, strength: 0.5 },
            "relax" => Deformer::Relax { iterations: 10, strength: 1.0 },
            "displace" => Deformer::Displace { amplitude: 0.1, scale: 2.0, octaves: 3, seed: 1, source: DisplaceSource::Noise },
            "shrink_wrap" => Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.0 },
            "collide" => Deformer::Collide { side: CollideSide::Outside, offset: 0.0, passes: 3 },
            "wrap" => Deformer::Wrap { strength: 1.0, bind: None },
            "along_spline" => Deformer::AlongSpline { axis: Along::Y, offset: 0.0, stretch: true, roll: 0.0 },
            "explode" => Deformer::Explode { strength: 0.5, distance: 1.0, spin: 90.0, gravity: 0.0, seed: 1 },
            "formula" => Deformer::Formula { expr: default_formula(), along: Along::Normal, amount: 1.0 },
            "wind" => Deformer::Wind { amplitude: 0.1, wavelength: 1.0, speed: 1.0, flutter: 0.0 },
            "melt" => Deformer::Melt { amount: 0.5, spread: 0.5, seed: 1 },
            "inflate" => Deformer::Inflate { amount: 0.1 },
            "wire" => Deformer::Wire { radius: 0.5, strength: 1.0, rest: None },
            "wrinkle" => Deformer::Wrinkle { count: 5, depth: 0.1 },
            "push_sphere" => Deformer::PushSphere { radius: 0.5, soft: 0.0 },
            _ => return None,
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Deformer::Bend { .. } => "bend",
            Deformer::Twist { .. } => "twist",
            Deformer::Taper { .. } => "taper",
            Deformer::Ripple { .. } => "ripple",
            Deformer::Round { .. } => "round",
            Deformer::Shear { .. } => "shear",
            Deformer::Bulge { .. } => "bulge",
            Deformer::Squash { .. } => "squash",
            Deformer::Smooth { .. } => "smooth",
            Deformer::DeltaSmooth { .. } => "delta_smooth",
            Deformer::Relax { .. } => "relax",
            Deformer::Displace { .. } => "displace",
            Deformer::ShrinkWrap { .. } => "shrink_wrap",
            Deformer::Collide { .. } => "collide",
            Deformer::Wrap { .. } => "wrap",
            Deformer::AlongSpline { .. } => "along_spline",
            Deformer::Explode { .. } => "explode",
            Deformer::Formula { .. } => "formula",
            Deformer::Wind { .. } => "wind",
            Deformer::Melt { .. } => "melt",
            Deformer::Inflate { .. } => "inflate",
            Deformer::Wire { .. } => "wire",
            Deformer::Wrinkle { .. } => "wrinkle",
            Deformer::PushSphere { .. } => "push_sphere",
        }
    }

    /// The deformer with its formula cut to the longest the expression language reads (the
    /// numbers are cleaned where they are used).
    pub fn sanitized(&self) -> Deformer {
        match self {
            Deformer::Formula { expr, along, amount } => {
                Deformer::Formula { expr: expr.chars().take(modelcraft_anim::expr::MAX_SOURCE).collect(), along: *along, amount: finite(*amount) }
            }
            Deformer::Collide { side, offset, passes } => {
                Deformer::Collide { side: *side, offset: finite(*offset).clamp(-100_000.0, 100_000.0), passes: (*passes).min(MAX_COLLIDE_PASSES) }
            }
            // A binding too big to hold, or one that names no real triangle count, is dropped.
            Deformer::Wrap { strength, bind } => Deformer::Wrap {
                strength: finite(*strength).clamp(-10.0, 10.0),
                bind: bind.clone().filter(|b| b.points.len() <= MAX_WRAP_POINTS && b.triangles > 0),
            },
            Deformer::Wire { radius, strength, rest } => Deformer::Wire {
                radius: finite(*radius).clamp(0.0, 100_000.0),
                strength: finite(*strength).clamp(-10.0, 10.0),
                rest: rest.clone().filter(|r| r.len() <= MAX_CURVE_POINTS && r.iter().all(|p| p.is_finite())),
            },
            d => d.clone(),
        }
    }

    /// Why the deformer would leave a mesh of `points` points alone: a formula that does not
    /// parse or that needs more than [`MAX_FORMULA_WORK`] steps over that many points.
    pub fn problem(&self, points: usize) -> Option<String> {
        if let Deformer::Wire { rest: None, .. } = self {
            return Some("it is not bound yet: choose Bind in the Properties panel".into());
        }
        if let Deformer::Wrap { bind, .. } = self {
            return match bind {
                None => Some("it is not bound yet: choose Bind in the Properties panel".into()),
                Some(b) if b.points.len() != points => Some(format!("it was bound to {} points but the mesh now has {points}: bind it again", b.points.len())),
                Some(_) => None,
            };
        }
        let Deformer::Formula { expr, .. } = self else { return None };
        match Expr::parse(expr) {
            Err(e) => Some(format!("its formula does not work: {e}")),
            Ok(e) if points.saturating_mul(e.cost()) > MAX_FORMULA_WORK => {
                Some(format!("its formula needs {} steps over {points} points, more than the {MAX_FORMULA_WORK} allowed", points.saturating_mul(e.cost())))
            }
            Ok(e) => {
                e.variables().iter().find(|v| !FORMULA_NAMES.contains(&v.as_str())).map(|v| format!("its formula reads {v:?}, which a deformer does not know"))
            }
        }
    }

    /// Whether the result changes with the frame (a formula that reads the time or the frame).
    pub fn is_time_dependent(&self) -> bool {
        match self {
            // A text scan, not a parse: this runs on every cache-key check.
            Deformer::Formula { expr, .. } => modelcraft_anim::expr::mentions(expr, "time") || modelcraft_anim::expr::mentions(expr, "frame"),
            Deformer::Wind { speed, .. } => *speed != 0.0,
            _ => false,
        }
    }

    /// Whether the deformer needs a target object to do anything.
    pub fn needs_target(&self) -> bool {
        matches!(self, Deformer::ShrinkWrap { .. } | Deformer::Collide { .. } | Deformer::Wrap { .. } | Deformer::AlongSpline { .. } | Deformer::Wire { .. })
    }

    /// Whether the target is a spline object (not a mesh).
    pub fn needs_curve(&self) -> bool {
        matches!(self, Deformer::AlongSpline { .. } | Deformer::Wire { .. })
    }

    /// Whether the deformer changes the mesh's points (it runs after the rest of the stack,
    /// through [`explode`]).
    pub fn changes_topology(&self) -> bool {
        matches!(self, Deformer::Explode { .. })
    }

    /// Deform `m` in place. `to_local` maps mesh space into the deformer's frame.
    pub fn apply(&self, m: &mut PolyMesh, to_local: Mat4) {
        self.apply_weighted(m, to_local, &|_| 1.0);
    }

    /// Deform `m` in place, acting at each point with the strength `weight` gives for it (0..1,
    /// asked in the deformer's frame, before the move): 0 leaves a point alone, 1 deforms it fully
    /// and values between blend. Falloff fields supply the weight.
    pub fn apply_weighted(&self, m: &mut PolyMesh, to_local: Mat4, weight: &dyn Fn(Vec3) -> f32) {
        let mut pts = m.positions().to_vec();
        let cx = Context { to_local, limits: Limits::default(), weight, topology: Some(m), rest: None, target: None, time: Time::default(), curve: None };
        self.apply_points(&mut pts, &cx);
        let _ = m.set_positions(&pts);
    }

    /// Deform `pts` (positions of the mesh `cx.topology`, in mesh space) in place.
    pub fn apply_points(&self, pts: &mut [Vec3], cx: &Context) {
        if !cx.to_local.is_finite() || cx.to_local.determinant().abs() < 1e-12 || pts.is_empty() {
            return;
        }
        match self {
            Deformer::Smooth { iterations, strength } => smooth(pts, cx, *iterations, *strength, false),
            Deformer::DeltaSmooth { iterations, strength } => smooth(pts, cx, *iterations, *strength, true),
            Deformer::Relax { iterations, strength } => relax(pts, cx, *iterations, *strength),
            Deformer::Displace { amplitude, scale, octaves, seed, source } => displace(pts, cx, *amplitude, *scale, *octaves, *seed, *source),
            Deformer::ShrinkWrap { mode, offset } => shrink_wrap(pts, cx, *mode, *offset),
            Deformer::Collide { side, offset, passes } => collide(pts, cx, *side, *offset, *passes),
            Deformer::Wrap { strength, bind } => {
                if let Some(b) = bind {
                    wrap(pts, cx, *strength, b);
                }
            }
            Deformer::AlongSpline { axis, offset, stretch, roll } => along_spline(pts, cx, *axis, *offset, *stretch, *roll),
            // Runs on the whole mesh after the stack ([`explode`]).
            Deformer::Explode { .. } => {}
            Deformer::Formula { expr, along, amount } => formula(pts, cx, expr, *along, *amount),
            Deformer::Inflate { amount } => inflate(pts, cx, *amount),
            Deformer::Wire { radius, strength, rest } => {
                if let (Some(rest), Some(curve)) = (rest, cx.curve) {
                    wire(pts, cx, *radius, *strength, rest, curve);
                }
            }
            Deformer::Wrinkle { count, depth } => wrinkle(pts, cx, *count, *depth),
            _ => self.pointwise(pts, cx),
        }
    }

    fn pointwise(&self, pts: &mut [Vec3], cx: &Context) {
        let back = cx.to_local.inverse();
        let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
        let limits = cx.limits.sanitized();
        let (lo, hi) = if limits.fit_to_parent {
            local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
        } else {
            (-limits.size * 0.5, limits.size * 0.5)
        };
        let h = (hi.y - lo.y).max(1e-6);
        let mean_r = local.iter().map(|p| p.length()).sum::<f32>() / local.len() as f32;
        let mid_y = (lo.y + hi.y) * 0.5;
        let seconds = if cx.time.seconds.is_finite() { (cx.time.seconds % 1.0e6) as f32 } else { 0.0 };
        let f = |p: Vec3| -> Vec3 {
            let t_raw = (p.y - lo.y) / h;
            let t = if limits.mode == LimitMode::Unlimited { t_raw } else { t_raw.clamp(0.0, 1.0) };
            match *self {
                Deformer::Bend { angle } => {
                    let a = finite(angle).to_radians();
                    if a.abs() < 1e-5 {
                        return p;
                    }
                    let r = h / a;
                    let th = a * t;
                    let over = p.y - lo.y - h * t; // beyond the top continues straight
                    let x = r - (r - p.x) * th.cos() - over * th.sin();
                    let y = lo.y + (r - p.x) * th.sin() + over * th.cos();
                    Vec3::new(x, y, p.z)
                }
                Deformer::Twist { angle } => {
                    let th = finite(angle).to_radians() * t;
                    let (s, c) = th.sin_cos();
                    Vec3::new(p.x * c + p.z * s, p.y, -p.x * s + p.z * c)
                }
                Deformer::Taper { amount } => {
                    let k = 1.0 + finite(amount) * t;
                    Vec3::new(p.x * k, p.y, p.z * k)
                }
                Deformer::Ripple { amplitude, frequency } => {
                    let w = (p.y * finite(frequency) * std::f32::consts::TAU).sin() * finite(amplitude);
                    let radial = Vec3::new(p.x, 0.0, p.z).normalize_or_zero();
                    p + radial * w
                }
                Deformer::Round { amount } => p.lerp(p.normalize_or_zero() * mean_r, finite(amount).clamp(0.0, 1.0)),
                Deformer::Shear { x, z } => {
                    let up = p.y - lo.y;
                    Vec3::new(p.x + finite(x) * up, p.y, p.z + finite(z) * up)
                }
                Deformer::Bulge { amount } => {
                    let swell = (4.0 * t * (1.0 - t)).max(0.0);
                    let k = (1.0 + finite(amount) * swell).max(0.0);
                    Vec3::new(p.x * k, p.y, p.z * k)
                }
                Deformer::Squash { amount } => {
                    let a = finite(amount).clamp(-0.95, 10.0);
                    let side = 1.0 / (1.0 + a).sqrt();
                    Vec3::new(p.x * side, mid_y + (p.y - mid_y) * (1.0 + a), p.z * side)
                }
                Deformer::Wind { amplitude, wavelength, speed, flutter } => {
                    let len = finite(wavelength).abs().max(1e-3);
                    let phase = std::f32::consts::TAU * (p.x / len - finite(speed) * seconds / len);
                    let wave = phase.sin() + finite(flutter) * (phase * 3.7 + p.y * 2.3).sin();
                    p + Vec3::Z * (finite(amplitude) * t.max(0.0) * wave)
                }
                Deformer::Melt { amount, spread, seed } => {
                    let a = finite(amount).clamp(0.0, 1.0);
                    // Each point sinks by its own share: between 60 % and 100 % of the amount.
                    let sink = (a * (0.6 + 0.4 * fbm(p * 1.7, 2, seed))).clamp(0.0, 1.0);
                    let y = lo.y + (p.y - lo.y) * (1.0 - sink);
                    // Spread most where the point ends up near the floor.
                    let low = 1.0 - ((y - lo.y) / h).clamp(0.0, 1.0);
                    let k = 1.0 + finite(spread).clamp(0.0, 100.0) * a * low;
                    Vec3::new(p.x * k, y, p.z * k)
                }
                Deformer::PushSphere { radius, soft } => {
                    let r = finite(radius).clamp(0.0, 100_000.0);
                    let k = finite(soft).clamp(0.0, 100_000.0);
                    let d = p.length();
                    if d < 1e-9 {
                        return p;
                    }
                    // A rounded largest of the point's distance and the radius: points inside go
                    // to the sphere, and with `soft` the edge of the dent blends in.
                    let out = if k <= 0.0 {
                        d.max(r)
                    } else {
                        let h = (0.5 + 0.5 * (r - d) / k).clamp(0.0, 1.0);
                        d + (r - d) * h + k * h * (1.0 - h)
                    };
                    p * (out / d)
                }
                // The smoothing, displacement and wrapping deformers never reach here.
                _ => p,
            }
        };
        let inside = |p: Vec3| p.cmpge(lo).all() && p.cmple(hi).all();
        let moved: Vec<Vec3> = local
            .into_iter()
            .map(|p| {
                if limits.mode == LimitMode::WithinBox && !inside(p) {
                    return back.transform_point3(p);
                }
                let w = clean_weight((cx.weight)(p));
                let q = if w >= 1.0 {
                    f(p)
                } else if w <= 0.0 {
                    p
                } else {
                    p.lerp(f(p), w)
                };
                back.transform_point3(q)
            })
            .collect();
        for (p, q) in pts.iter_mut().zip(moved) {
            *p = q;
        }
    }
}

/// What a deformer needs besides the points.
pub struct Context<'a> {
    /// Maps mesh space into the deformer's frame.
    pub to_local: Mat4,
    pub limits: Limits,
    /// The strength at a point (asked in the deformer's frame): falloff fields supply it.
    pub weight: &'a dyn Fn(Vec3) -> f32,
    /// The mesh's connections and faces (its own positions are not read, `pts` are).
    pub topology: Option<&'a PolyMesh>,
    /// The points as they were before the deformers of the stack ran (delta smoothing).
    pub rest: Option<&'a [Vec3]>,
    /// The surface a shrink-wrap pulls onto, already in the deformed mesh's space.
    pub target: Option<&'a TriBvh>,
    /// The time, for formulas.
    pub time: Time,
    /// The curve an along-spline deformer follows, as points in the deformed mesh's space.
    pub curve: Option<&'a [Vec3]>,
}

fn clean_weight(w: f32) -> f32 {
    if w.is_finite() { w.clamp(0.0, 1.0) } else { 1.0 }
}

/// The weight at each point of `pts`, asked in the deformer's frame, with the box masking
/// applied when the deformer only acts within its box.
fn weights(pts: &[Vec3], cx: &Context) -> Vec<f32> {
    let limits = cx.limits.sanitized();
    let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
    let (lo, hi) = if limits.fit_to_parent {
        local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    } else {
        (-limits.size * 0.5, limits.size * 0.5)
    };
    local
        .iter()
        .map(|p| if limits.mode == LimitMode::WithinBox && !(p.cmpge(lo).all() && p.cmple(hi).all()) { 0.0 } else { clean_weight((cx.weight)(*p)) })
        .collect()
}

/// Each vertex's neighbours as one flat list and the offsets into it (so a million-point mesh
/// does not allocate a million small lists).
fn neighbours(m: &PolyMesh, n: usize) -> (Vec<u32>, Vec<u32>) {
    let mut offsets = Vec::with_capacity(n + 1);
    let mut list: Vec<u32> = Vec::with_capacity(n * 6);
    offsets.push(0);
    for v in 0..n as u32 {
        list.extend(m.vertex_neighbors(v));
        offsets.push(list.len() as u32);
    }
    (offsets, list)
}

/// Taubin's two factors for one relaxing pass: a shrinking step `LAMBDA` towards the neighbours,
/// then an inflating step `MU` (negative and a little larger) away from them, so the surface
/// smooths without shrinking ("A signal processing approach to fair surface design", SIGGRAPH 1995).
const RELAX_LAMBDA: f32 = 0.5;
const RELAX_MU: f32 = -0.53;

fn smooth(pts: &mut [Vec3], cx: &Context, iterations: u32, strength: f32, delta: bool) {
    let strength = finite(strength).clamp(0.0, 1.0);
    smooth_steps(pts, cx, iterations, &[strength], delta);
}

fn relax(pts: &mut [Vec3], cx: &Context, iterations: u32, strength: f32) {
    let strength = finite(strength).clamp(0.0, 1.0);
    smooth_steps(pts, cx, iterations, &[RELAX_LAMBDA * strength, RELAX_MU * strength], false);
}

/// `iterations` passes, each moving every point towards the average of its neighbours by each of
/// `factors` in turn (a negative factor moves it away).
fn smooth_steps(pts: &mut [Vec3], cx: &Context, iterations: u32, factors: &[f32], delta: bool) {
    let Some(m) = cx.topology else { return };
    if m.vertex_count() != pts.len() {
        return;
    }
    let iterations = iterations.min(MAX_SMOOTH_ITERATIONS);
    if iterations == 0 || factors.iter().all(|f| *f == 0.0) {
        return;
    }
    let rest = match (delta, cx.rest) {
        (true, Some(r)) if r.len() == pts.len() => Some(r),
        (true, _) => return,
        _ => None,
    };
    let w = weights(pts, cx);
    let (offsets, nb) = neighbours(m, pts.len());
    // Smooth the points themselves, or their offsets from the rest points.
    let mut cur: Vec<Vec3> = match rest {
        Some(r) => pts.iter().zip(r).map(|(p, q)| *p - *q).collect(),
        None => pts.to_vec(),
    };
    let mut next = cur.clone();
    for _ in 0..iterations {
        for factor in factors {
            for i in 0..cur.len() {
                let n = &nb[offsets[i] as usize..offsets[i + 1] as usize];
                if n.is_empty() {
                    next[i] = cur[i];
                    continue;
                }
                let avg = n.iter().filter_map(|j| cur.get(*j as usize)).copied().sum::<Vec3>() / n.len() as f32;
                next[i] = cur[i] + (avg - cur[i]) * (factor * w[i]);
            }
            std::mem::swap(&mut cur, &mut next);
        }
    }
    for (i, p) in pts.iter_mut().enumerate() {
        *p = match rest {
            Some(r) => r[i] + cur[i],
            None => cur[i],
        };
    }
}

/// 3D value noise in 0..1, seeded.
fn noise3(p: Vec3, seed: u32) -> f32 {
    fn lattice(x: i64, y: i64, z: i64, seed: u32) -> f32 {
        let mut h = (x as u64).wrapping_mul(0x9E37_79B1_85EB_CA87)
            ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
            ^ u64::from(seed).wrapping_mul(0x27D4_EB2F_1656_67C5);
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        (h >> 40) as f32 / (1u64 << 24) as f32
    }
    let f = p.floor();
    let t = p - f;
    let s = t * t * (Vec3::splat(3.0) - 2.0 * t);
    let (x, y, z) = (f.x as i64, f.y as i64, f.z as i64);
    let c = |dx: i64, dy: i64, dz: i64| lattice(x.wrapping_add(dx), y.wrapping_add(dy), z.wrapping_add(dz), seed);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), s.x);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), s.x);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), s.x);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), s.x);
    lerp(lerp(x00, x10, s.y), lerp(x01, x11, s.y), s.z)
}

/// Fractal value noise in 0..1: `octaves` layers of value noise, each at twice the frequency and
/// half the weight of the one before (fractional Brownian motion).
pub fn fbm(p: Vec3, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut q) = (0.0, 1.0, 0.0, p);
    for o in 0..octaves.clamp(1, MAX_OCTAVES) {
        sum += noise3(q, seed.wrapping_add(o.wrapping_mul(0x9E37_79B9))) * amp;
        norm += amp;
        amp *= 0.5;
        q *= 2.0;
    }
    (sum / norm).clamp(0.0, 1.0)
}

fn displace(pts: &mut [Vec3], cx: &Context, amplitude: f32, scale: f32, octaves: u32, seed: u32, source: DisplaceSource) {
    let amplitude = finite(amplitude).clamp(-100_000.0, 100_000.0);
    let scale = if scale.is_finite() { scale.clamp(-100_000.0, 100_000.0) } else { 1.0 };
    // Normals of the points as they are now.
    let normals: Vec<Vec3> = match cx.topology {
        Some(m) if m.vertex_count() == pts.len() => {
            let mut tmp = m.clone();
            if tmp.set_positions(pts).is_ok() { tmp.vertex_normals() } else { radial(pts) }
        }
        _ => radial(pts),
    };
    let limits = cx.limits.sanitized();
    let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
    let (lo, hi) = if limits.fit_to_parent {
        local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    } else {
        (-limits.size * 0.5, limits.size * 0.5)
    };
    for (i, p) in pts.iter_mut().enumerate() {
        let q = local[i];
        if limits.mode == LimitMode::WithinBox && !(q.cmpge(lo).all() && q.cmple(hi).all()) {
            continue;
        }
        let w = clean_weight((cx.weight)(q));
        let (height, mask) = match source {
            DisplaceSource::Noise => ((fbm(q * scale, octaves, seed) - 0.5) * 2.0, w),
            DisplaceSource::Field => (w, 1.0),
        };
        *p += normals[i] * (height * amplitude * mask);
    }
}

/// The inflate deformer: every point moves `amount` along its normal (as the points are now),
/// weighted by the fields and the box.
fn inflate(pts: &mut [Vec3], cx: &Context, amount: f32) {
    let amount = finite(amount);
    let normals: Vec<Vec3> = match cx.topology {
        Some(m) if m.vertex_count() == pts.len() => {
            let mut tmp = m.clone();
            if tmp.set_positions(pts).is_ok() { tmp.vertex_normals() } else { radial(pts) }
        }
        _ => radial(pts),
    };
    let w = weights(pts, cx);
    // Normals are in mesh space; the amount is in the deformer's units, so scale it by how the
    // deformer's frame sizes things (its average axis scale).
    let back = cx.to_local.inverse();
    let unit = (back.x_axis.truncate().length() + back.y_axis.truncate().length() + back.z_axis.truncate().length()) / 3.0;
    let unit = if unit.is_finite() { unit } else { 1.0 };
    for (i, p) in pts.iter_mut().enumerate() {
        let n = normals.get(i).copied().unwrap_or(Vec3::ZERO);
        *p += n * (amount * unit * w.get(i).copied().unwrap_or(0.0));
    }
}

/// A place on a polyline: the segment it is on and how far along it (0..1).
fn nearest_on(curve: &[Vec3], p: Vec3) -> Option<(usize, f32, f32)> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, w) in curve.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let ab = b - a;
        let len2 = ab.length_squared();
        let t = if len2 > 1e-20 { ((p - a).dot(ab) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let d2 = (a + ab * t - p).length_squared();
        if d2.is_finite() && best.is_none_or(|(_, _, bd)| d2 < bd) {
            best = Some((i, t, d2));
        }
    }
    best
}

/// The point at `fraction` (0..1) of a polyline's length.
fn at_fraction(curve: &[Vec3], fraction: f32) -> Option<Vec3> {
    let total: f32 = curve.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let mut left = fraction.clamp(0.0, 1.0) * total;
    for w in curve.windows(2) {
        let len = (w[1] - w[0]).length();
        if left <= len {
            return Some(w[0].lerp(w[1], if len > 1e-12 { left / len } else { 0.0 }));
        }
        left -= len;
    }
    curve.last().copied()
}

/// The wire deformer: see [`Deformer::Wire`]. The rest and current curves are matched point for
/// point when they have the same count, otherwise by the fraction of their length.
fn wire(pts: &mut [Vec3], cx: &Context, radius: f32, strength: f32, rest: &[Vec3], curve: &[Vec3]) {
    if rest.len() < 2 || curve.len() < 2 || rest.len() > MAX_CURVE_POINTS || curve.len() > MAX_CURVE_POINTS {
        return;
    }
    let radius = finite(radius).clamp(0.0, 100_000.0);
    let strength = finite(strength).clamp(-10.0, 10.0);
    if radius <= 0.0 || strength == 0.0 {
        return;
    }
    let same = rest.len() == curve.len();
    let lengths: Vec<f32> = rest.windows(2).map(|w| (w[1] - w[0]).length()).collect();
    let total: f32 = lengths.iter().sum();
    let w = weights(pts, cx);
    for (i, p) in pts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let Some((seg, t, d2)) = nearest_on(rest, *p) else { continue };
        let d = d2.sqrt();
        if d >= radius {
            continue;
        }
        let (Some(a), Some(b)) = (rest.get(seg).copied(), rest.get(seg + 1).copied()) else { continue };
        let was = a.lerp(b, t);
        let now = if same {
            match (curve.get(seg), curve.get(seg + 1)) {
                (Some(c), Some(e)) => c.lerp(*e, t),
                _ => continue,
            }
        } else {
            let before: f32 = lengths.iter().take(seg).sum();
            let frac = if total > 1e-12 { (before + lengths.get(seg).copied().unwrap_or(0.0) * t) / total } else { 0.0 };
            match at_fraction(curve, frac) {
                Some(c) => c,
                None => continue,
            }
        };
        // Full at the curve, fading smoothly to nothing at the radius.
        let x = 1.0 - d / radius;
        let fall = x * x * (3.0 - 2.0 * x);
        let moved = *p + (now - was) * (fall * strength * w[i]);
        if moved.is_finite() {
            *p = moved;
        }
    }
}

/// The wrinkle deformer: see [`Deformer::Wrinkle`].
fn wrinkle(pts: &mut [Vec3], cx: &Context, count: u32, depth: f32) {
    let count = count.min(MAX_WRINKLES);
    let depth = finite(depth);
    if count == 0 || depth == 0.0 {
        return;
    }
    let normals: Vec<Vec3> = match cx.topology {
        Some(m) if m.vertex_count() == pts.len() => {
            let mut tmp = m.clone();
            if tmp.set_positions(pts).is_ok() { tmp.vertex_normals() } else { radial(pts) }
        }
        _ => radial(pts),
    };
    let limits = cx.limits.sanitized();
    let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
    let (lo, hi) = if limits.fit_to_parent {
        local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    } else {
        (-limits.size * 0.5, limits.size * 0.5)
    };
    let w = weights(pts, cx);
    let (sx, sz) = ((hi.x - lo.x).max(1e-6), (hi.z - lo.z).max(1e-6));
    for (i, p) in pts.iter_mut().enumerate() {
        let q = local[i];
        let (u, v) = (((q.x - lo.x) / sx).clamp(0.0, 1.0), ((q.z - lo.z) / sz).clamp(0.0, 1.0));
        // Ridges across X, strongest in the middle of the box and gone at its edges.
        let fold = (std::f32::consts::PI * count as f32 * u).sin().abs();
        let fade = (4.0 * u * (1.0 - u)) * (4.0 * v * (1.0 - v));
        let n = normals.get(i).copied().unwrap_or(Vec3::ZERO);
        *p += n * (depth * fold * fade * w[i]);
    }
}

/// The formula deformer: see [`Deformer::Formula`]. A formula that does not parse or is over the
/// work cap leaves the points alone; a point where it gives no number (a division by zero) stays.
fn formula(pts: &mut [Vec3], cx: &Context, expr: &str, along: Along, amount: f32) {
    let Ok(e) = Expr::parse(expr) else { return };
    if pts.len().saturating_mul(e.cost()) > MAX_FORMULA_WORK || e.variables().iter().any(|v| !FORMULA_NAMES.contains(&v.as_str())) {
        return;
    }
    let amount = finite(amount).clamp(-100_000.0, 100_000.0);
    let normals: Vec<Vec3> = match (along, cx.topology) {
        (Along::Normal, Some(m)) if m.vertex_count() == pts.len() => {
            let mut tmp = m.clone();
            if tmp.set_positions(pts).is_ok() { tmp.vertex_normals() } else { radial(pts) }
        }
        (Along::Normal, _) => radial(pts),
        _ => Vec::new(),
    };
    let limits = cx.limits.sanitized();
    let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
    let (lo, hi) = if limits.fit_to_parent {
        local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    } else {
        (-limits.size * 0.5, limits.size * 0.5)
    };
    let h = (hi.y - lo.y).max(1e-6);
    let back = cx.to_local.inverse();
    let axis = |v: Vec3| back.transform_vector3(v).normalize_or_zero();
    let (ax, ay, az) = (axis(Vec3::X), axis(Vec3::Y), axis(Vec3::Z));
    let n = pts.len() as f64;
    let (seconds, frame) = (finite64(cx.time.seconds), finite64(cx.time.frame));
    for (i, p) in pts.iter_mut().enumerate() {
        let Some(q) = local.get(i).copied() else { continue };
        if limits.mode == LimitMode::WithinBox && !(q.cmpge(lo).all() && q.cmple(hi).all()) {
            continue;
        }
        let w = clean_weight((cx.weight)(q));
        if w == 0.0 {
            continue;
        }
        let t = f64::from((q.y - lo.y) / h);
        let value = e.eval(&|name| match name {
            "x" => Some(f64::from(q.x)),
            "y" => Some(f64::from(q.y)),
            "z" => Some(f64::from(q.z)),
            "r" => Some(f64::from(q.length())),
            "t" => Some(t),
            "i" => Some(i as f64),
            "n" => Some(n),
            "time" => Some(seconds),
            "frame" => Some(frame),
            _ => None,
        });
        let Ok(v) = value else { continue };
        let dir = match along {
            Along::Normal => normals.get(i).copied().unwrap_or(Vec3::ZERO),
            Along::X => ax,
            Along::Y => ay,
            Along::Z => az,
            Along::Radial => back.transform_vector3(Vec3::new(q.x, 0.0, q.z).normalize_or_zero()),
        };
        let moved = *p + dir * (v as f32 * amount * w);
        if moved.is_finite() {
            *p = moved;
        }
    }
}

fn finite64(v: f64) -> f64 {
    if v.is_finite() { v.clamp(-1.0e9, 1.0e9) } else { 0.0 }
}

/// Directions away from the centre, for a mesh whose faces are not known.
fn radial(pts: &[Vec3]) -> Vec<Vec3> {
    let c = pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32;
    pts.iter().map(|p| (*p - c).normalize_or(Vec3::Y)).collect()
}

fn shrink_wrap(pts: &mut [Vec3], cx: &Context, mode: WrapMode, offset: f32) {
    let Some(target) = cx.target else { return };
    if target.is_empty() {
        return;
    }
    let offset = finite(offset).clamp(-100_000.0, 100_000.0);
    let w = weights(pts, cx);
    // The deformer's Y axis seen from the mesh.
    let up = (cx.to_local.inverse().transform_vector3(Vec3::Y)).normalize_or(Vec3::Y);
    for (i, p) in pts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let hit = match mode {
            WrapMode::Closest => target.closest(*p).map(|h| (h.point, h.tri)),
            WrapMode::Project => {
                let far = 1e7;
                let a = target.ray(*p, up, far);
                let b = target.ray(*p, -up, far);
                let t = match (a, b) {
                    (Some(a), Some(b)) => Some(if a.0 <= b.0 { (a.0, a.1, 1.0) } else { (b.0, b.1, -1.0) }),
                    (Some(a), None) => Some((a.0, a.1, 1.0)),
                    (None, Some(b)) => Some((b.0, b.1, -1.0)),
                    (None, None) => None,
                };
                t.map(|(t, tri, sign)| (*p + up * (sign * t), tri))
            }
        };
        let Some((point, tri)) = hit else { continue };
        let n = target.normal(tri);
        let goal = point + n * offset;
        *p = p.lerp(goal, w[i]);
    }
}

/// Where `p` belongs when it must stay on `side` of `target`, `offset` away from the surface:
/// `None` when it is fine where it is.
fn collide_goal(p: Vec3, target: &TriBvh, side: CollideSide, offset: f32) -> Option<Vec3> {
    let hit = target.closest(p)?;
    let n = target.normal(hit.tri);
    let inside = target.contains(p);
    let wrong = match side {
        // Inside, or outside but nearer than the offset.
        CollideSide::Outside => inside || (offset > 0.0 && hit.distance < offset),
        CollideSide::Inside => !inside || (offset > 0.0 && hit.distance < offset),
    };
    if !wrong {
        return None;
    }
    // The triangle's normal points out of a closed surface built the usual way round.
    let out = if side == CollideSide::Outside { 1.0 } else { -1.0 };
    Some(hit.point + n * (offset.max(0.0) * out))
}

fn collide(pts: &mut [Vec3], cx: &Context, side: CollideSide, offset: f32, passes: u32) {
    let Some(target) = cx.target else { return };
    if target.is_empty() {
        return;
    }
    let offset = finite(offset).clamp(-100_000.0, 100_000.0);
    let w = weights(pts, cx);
    let mut pushed = vec![false; pts.len()];
    for (i, p) in pts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        if let Some(goal) = collide_goal(*p, target, side, offset) {
            *p = p.lerp(goal, w[i]);
            pushed[i] = true;
        }
    }
    // Relax: the points that were not pushed move towards their neighbours, so the dent spreads
    // into the surface around it; one that crosses the target is pushed back.
    let passes = passes.min(MAX_COLLIDE_PASSES);
    let Some(m) = cx.topology.filter(|m| m.vertex_count() == pts.len()) else { return };
    if passes == 0 || !pushed.iter().any(|p| *p) {
        return;
    }
    let (offsets, nb) = neighbours(m, pts.len());
    // Only points within reach of a pushed one move: one ring per pass.
    let mut reach = pushed.clone();
    for _ in 0..passes {
        let before = reach.clone();
        for i in 0..pts.len() {
            if !before[i] && nb[offsets[i] as usize..offsets[i + 1] as usize].iter().any(|j| before.get(*j as usize).copied().unwrap_or(false)) {
                reach[i] = true;
            }
        }
        let cur = pts.to_vec();
        for i in 0..pts.len() {
            if pushed[i] || !reach[i] || w[i] <= 0.0 {
                continue;
            }
            let n = &nb[offsets[i] as usize..offsets[i + 1] as usize];
            if n.is_empty() {
                continue;
            }
            let avg = n.iter().filter_map(|j| cur.get(*j as usize)).copied().sum::<Vec3>() / n.len() as f32;
            let mut q = cur[i].lerp(avg, 0.5 * w[i]);
            if let Some(goal) = collide_goal(q, target, side, offset) {
                q = goal;
            }
            pts[i] = q;
        }
    }
}

fn wrap(pts: &mut [Vec3], cx: &Context, strength: f32, bind: &WrapBind) {
    let Some(target) = cx.target else { return };
    if bind.points.len() != pts.len() || bind.triangles as usize != target.len() {
        return;
    }
    let strength = finite(strength).clamp(-10.0, 10.0);
    let w = weights(pts, cx);
    for (i, p) in pts.iter_mut().enumerate() {
        let b = bind.points[i];
        let Some(t) = target.triangle(b.tri) else { continue };
        let Some((a, e1, n, e2)) = tri_frame(t) else { continue };
        let [u, v] = b.uv;
        let [lx, ly, lz] = b.local;
        let now = a + (t[1] - a) * u + (t[2] - a) * v + e1 * lx + n * ly + e2 * lz;
        let delta = now - Vec3::from_array(b.at);
        if delta.is_finite() {
            *p += delta * (strength * w[i]);
        }
    }
}

/// A curve measured for walking along it: its points, the length up to each, and a turning frame
/// (normal, binormal) at each point carried along by parallel transport, so the frame never flips
/// where the curve straightens.
///
/// A curve whose last point is its first is closed: walking past either end goes round again,
/// and the frame's twist left over after one round is spread along the curve so the frame meets
/// itself at the seam.
struct Walk {
    pts: Vec<Vec3>,
    len: Vec<f32>,
    tangent: Vec<Vec3>,
    normal: Vec<Vec3>,
    closed: bool,
}

impl Walk {
    fn new(curve: &[Vec3]) -> Option<Walk> {
        let mut pts: Vec<Vec3> = Vec::with_capacity(curve.len().min(MAX_CURVE_POINTS));
        for p in curve.iter().take(MAX_CURVE_POINTS) {
            if p.is_finite() && pts.last().is_none_or(|q| (*q - *p).length_squared() > 1e-16) {
                pts.push(*p);
            }
        }
        if pts.len() < 2 {
            return None;
        }
        // Closed when the ends meet (within rounding of the curve's size) round at least three
        // other points; the end is then made exactly the start.
        let size = pts.iter().fold(1.0f32, |a, p| a.max(p.abs().max_element()));
        let closed = pts.len() >= 4 && pts[0].distance(pts[pts.len() - 1]) <= 1e-5 * size;
        if closed {
            let first = pts[0];
            let last = pts.len() - 1;
            pts[last] = first;
        }
        let n = pts.len();
        let mut len = Vec::with_capacity(n);
        let mut total = 0.0;
        len.push(0.0);
        for w in pts.windows(2) {
            total += (w[1] - w[0]).length();
            len.push(total);
        }
        let tangent: Vec<Vec3> = (0..n)
            .map(|i| {
                // On a closed curve the seam's neighbours are across it.
                let (a, b) = if closed && (i == 0 || i == n - 1) { (pts[n - 2], pts[1]) } else { (pts[i.saturating_sub(1)], pts[(i + 1).min(n - 1)]) };
                (b - a).normalize_or(Vec3::Y)
            })
            .collect();
        // A first normal across the first tangent, then carried by the smallest turn.
        let t0 = tangent[0];
        let seed = if t0.x.abs() < 0.9 { Vec3::X } else { Vec3::Z };
        let mut normal = Vec::with_capacity(n);
        normal.push(t0.cross(seed).normalize_or(Vec3::Z));
        for i in 1..n {
            let turn = glam::Quat::from_rotation_arc(tangent[i - 1], tangent[i]);
            let carried = turn * normal[i - 1];
            // Keep it square to the tangent against rounding.
            normal.push((carried - tangent[i] * carried.dot(tangent[i])).normalize_or(normal[i - 1]));
        }
        // Round a closed curve the carried frame comes back turned about the tangent: take that
        // turn back a share at a time along the length, so the last frame is the first.
        if closed && total > 0.0 {
            let (back, start) = (normal[n - 1], normal[0]);
            let twist = back.cross(start).dot(tangent[0]).atan2(back.dot(start));
            for i in 0..n {
                let t = tangent[i];
                let turned = glam::Quat::from_axis_angle(t, twist * len[i] / total) * normal[i];
                normal[i] = (turned - t * turned.dot(t)).normalize_or(normal[i]);
            }
        }
        Some(Walk { pts, len, tangent, normal, closed })
    }

    fn length(&self) -> f32 {
        self.len.last().copied().unwrap_or(0.0)
    }

    /// The point, tangent and normal at arc length `s`; past either end an open curve carries on
    /// straight along its end tangent and a closed one goes round again.
    fn at(&self, s: f32) -> (Vec3, Vec3, Vec3) {
        let n = self.pts.len();
        let s = if self.closed && self.length() > 0.0 && s.is_finite() { s.rem_euclid(self.length()) } else { s };
        if s <= 0.0 {
            return (self.pts[0] + self.tangent[0] * s, self.tangent[0], self.normal[0]);
        }
        if s >= self.length() {
            return (self.pts[n - 1] + self.tangent[n - 1] * (s - self.length()), self.tangent[n - 1], self.normal[n - 1]);
        }
        let i = self.len.partition_point(|l| *l <= s).clamp(1, n - 1);
        let (l0, l1) = (self.len[i - 1], self.len[i]);
        let f = if l1 > l0 { (s - l0) / (l1 - l0) } else { 0.0 };
        let p = self.pts[i - 1].lerp(self.pts[i], f);
        let t = self.tangent[i - 1].lerp(self.tangent[i], f).normalize_or(self.tangent[i]);
        let nn = self.normal[i - 1].lerp(self.normal[i], f);
        let nn = (nn - t * nn.dot(t)).normalize_or(self.normal[i]);
        (p, t, nn)
    }
}

fn along_spline(pts: &mut [Vec3], cx: &Context, axis: Along, offset: f32, stretch: bool, roll: f32) {
    let Some(walk) = cx.curve.and_then(Walk::new) else { return };
    let limits = cx.limits.sanitized();
    let local: Vec<Vec3> = pts.iter().map(|p| cx.to_local.transform_point3(*p)).collect();
    let (lo, hi) = if limits.fit_to_parent {
        local.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)))
    } else {
        (-limits.size * 0.5, limits.size * 0.5)
    };
    // The axis along the curve and the two across it, in the deformer's frame.
    let (k, u, v) = match axis {
        Along::X => (0, 1, 2),
        Along::Z => (2, 0, 1),
        _ => (1, 2, 0),
    };
    let span = (hi[k] - lo[k]).max(1e-6);
    let total = walk.length();
    let start = finite(offset).clamp(-10.0, 10.0) * total;
    let (rs, rc) = finite(roll).to_radians().sin_cos();
    let w = weights(pts, cx);
    for (i, p) in pts.iter_mut().enumerate() {
        if w[i] <= 0.0 {
            continue;
        }
        let q = local[i];
        let along = if stretch { (q[k] - lo[k]) / span * total } else { q[k] - lo[k] };
        let (at, t, n) = walk.at(start + along);
        let b = t.cross(n);
        let (a, c) = (q[u], q[v]);
        let (a, c) = (a * rc - c * rs, a * rs + c * rc);
        let goal = at + n * a + b * c;
        if goal.is_finite() {
            *p = p.lerp(goal, w[i]);
        }
    }
}

/// A seeded unit vector and a number in -1..1 for face `f` (SplitMix64).
fn face_random(seed: u32, f: u32) -> (Vec3, f32) {
    let mut z = (u64::from(seed) << 32 | u64::from(f)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next = || {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = z;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    };
    let axis = Vec3::new(next(), next(), next()).normalize_or(Vec3::Y);
    (axis, next())
}

/// Break `m` into its faces and move them as an [`Deformer::Explode`] says, in the deformer's
/// frame (`to_local` maps mesh space into it). Each face keeps its UVs, colours and patch. `None`
/// when the deformer is not an explosion or the mesh has more than [`MAX_EXPLODE_CORNERS`]
/// corners (checked before anything is copied).
pub fn explode(d: &Deformer, m: &PolyMesh, to_local: Mat4, weight: &dyn Fn(Vec3) -> f32) -> Option<PolyMesh> {
    let Deformer::Explode { strength, distance, spin, gravity, seed } = d else { return None };
    if m.half_edge_count() > MAX_EXPLODE_CORNERS || !to_local.is_finite() || to_local.determinant().abs() < 1e-12 {
        return None;
    }
    let strength = finite(*strength).clamp(0.0, 1.0);
    let distance = finite(*distance).clamp(-100_000.0, 100_000.0);
    let spin = finite(*spin).clamp(-36_000.0, 36_000.0);
    let gravity = finite(*gravity).clamp(-100_000.0, 100_000.0);
    let back = to_local.inverse();
    let polys = m.to_polygons();
    let corners: usize = polys.iter().map(|p| p.verts.len()).sum();
    let mut positions = Vec::with_capacity(corners);
    let mut out = Vec::with_capacity(polys.len());
    for (f, poly) in polys.into_iter().enumerate() {
        let local: Vec<Vec3> = poly.verts.iter().map(|v| to_local.transform_point3(m.position(*v))).collect();
        let c = local.iter().copied().sum::<Vec3>() / local.len().max(1) as f32;
        let s = strength * clean_weight(weight(c));
        let (axis, r) = face_random(*seed, f as u32);
        let turn = glam::Quat::from_axis_angle(axis, (spin * s * r).to_radians());
        let away = c.normalize_or(Vec3::Y) * (distance * s) - Vec3::Y * (gravity * s * s);
        let first = positions.len() as u32;
        for p in local {
            let q = c + turn * (p - c) + away;
            positions.push(back.transform_point3(if q.is_finite() { q } else { p }));
        }
        let verts = (first..first + poly.verts.len() as u32).collect();
        out.push(crate::Polygon { verts, ..poly });
    }
    PolyMesh::build(positions, out).ok().map(|(mesh, _)| mesh)
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-1000.0, 1000.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    /// A lopsided loop out of its plane, ending where it starts.
    fn twisted_loop() -> Vec<Vec3> {
        let mut pts: Vec<Vec3> = (0..96)
            .map(|i| {
                let t = i as f32 / 96.0 * std::f32::consts::TAU;
                Vec3::new(t.cos() + 0.3 * (2.0 * t).cos(), t.sin(), 0.6 * t.sin() * (2.0 * t).cos() + 0.3 * (3.0 * t).sin())
            })
            .collect();
        pts.push(pts[0]);
        pts
    }

    #[test]
    fn a_closed_curve_goes_round_and_its_frame_meets_itself_at_the_seam() {
        let pts = twisted_loop();
        let w = Walk::new(&pts).unwrap();
        assert!(w.closed);
        let total = w.length();
        // Past either end it goes round again instead of carrying on straight.
        for s in [0.3, 1.7, 4.0] {
            assert!(w.at(total + s).0.distance(w.at(s).0) < 1e-3, "{s}");
            assert!(w.at(-s).0.distance(w.at(total - s).0) < 1e-3, "{s}");
        }
        // Carried round without the correction, this loop's frame comes back turned ...
        let mut raw = vec![w.normal[0]];
        for i in 1..w.pts.len() {
            raw.push(glam::Quat::from_rotation_arc(w.tangent[i - 1], w.tangent[i]) * raw[i - 1]);
        }
        let twist = raw[raw.len() - 1].angle_between(w.normal[0]);
        assert!(twist > 0.2, "the loop is twisted: {twist}");
        // ... but the walk's frame meets itself at the seam ...
        let (_, _, a) = w.at(1e-4);
        let (_, _, b) = w.at(total - 1e-4);
        assert!(a.angle_between(b) < 0.05, "seam {}", a.angle_between(b));
        // ... because each point takes back only its share of the twist, square to the curve.
        for i in 0..w.pts.len() {
            assert!(w.normal[i].dot(w.tangent[i]).abs() < 1e-3, "{i}");
            assert!(w.normal[i].angle_between(raw[i]) <= twist * w.len[i] / total + 0.02, "{i}");
        }
        // An open curve still carries on straight past its end.
        let open = Walk::new(&pts[..50]).unwrap();
        assert!(!open.closed);
        let (end, t, _) = open.at(open.length());
        assert!(open.at(open.length() + 1.0).0.distance(end + t) < 1e-3);
    }

    #[test]
    fn relax_smooths_without_shrinking_as_smooth_does() {
        // A bumpy sphere.
        let mut m = Primitive::Sphere { radius: 1.0, segments: 32, rings: 16 }.build().unwrap();
        Deformer::Displace { amplitude: 0.08, scale: 6.0, octaves: 2, seed: 3, source: DisplaceSource::Noise }.apply(&mut m, Mat4::IDENTITY);
        let volume = |m: &PolyMesh| -> f32 {
            let (tris, _) = m.triangulate();
            tris.iter().map(|t| m.position(t[0]).dot(m.position(t[1]).cross(m.position(t[2]))) / 6.0).sum()
        };
        // How bumpy: the spread of the distances from the centre.
        let bumpy = |m: &PolyMesh| -> f32 {
            let r: Vec<f32> = m.positions().iter().map(|p| p.length()).collect();
            let mean = r.iter().sum::<f32>() / r.len() as f32;
            (r.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / r.len() as f32).sqrt()
        };
        let (v0, b0) = (volume(&m), bumpy(&m));
        let mut relaxed = m.clone();
        Deformer::Relax { iterations: 20, strength: 1.0 }.apply(&mut relaxed, Mat4::IDENTITY);
        let mut smoothed = m.clone();
        Deformer::Smooth { iterations: 20, strength: 1.0 }.apply(&mut smoothed, Mat4::IDENTITY);
        assert!(bumpy(&relaxed) < b0 * 0.6, "relax takes the bumps away: {} of {b0}", bumpy(&relaxed));
        assert!((volume(&relaxed) - v0).abs() < v0 * 0.05, "relax keeps the volume: {} of {v0}", volume(&relaxed));
        assert!(volume(&smoothed) < v0 * 0.9, "smooth shrinks the shape: {} of {v0}", volume(&smoothed));
        // Bounded and hostile-safe.
        let mut capped = m.clone();
        Deformer::Relax { iterations: u32::MAX, strength: f32::NAN }.apply(&mut capped, Mat4::IDENTITY);
        assert!(capped.positions().iter().all(|p| p.is_finite()));
    }

    #[test]
    fn deformers_move_points_and_keep_topology() {
        let base = Primitive::Cylinder { radius: 0.5, height: 4.0, sides: 12, rings: 8, caps: true }.build().unwrap();
        for k in KINDS {
            let mut m = base.clone();
            Deformer::default_of(k).unwrap().apply(&mut m, Mat4::IDENTITY);
            m.validate().unwrap();
            assert_eq!(m.face_count(), base.face_count());
            // Delta smoothing, the deformers with a target object and the explosion (which runs
            // after the stack, through `explode`) need more than the mesh: see their own tests.
            let d = Deformer::default_of(k).unwrap();
            if *k != "delta_smooth" && !d.needs_target() && !d.changes_topology() {
                assert!(m.positions() != base.positions(), "{k} did nothing");
            }
        }
    }

    #[test]
    fn weights_scale_how_far_each_point_moves() {
        let base = Primitive::Cylinder { radius: 0.5, height: 4.0, sides: 12, rings: 8, caps: true }.build().unwrap();
        let d = Deformer::Twist { angle: 90.0 };
        let mut full = base.clone();
        d.apply(&mut full, Mat4::IDENTITY);
        let mut none = base.clone();
        d.apply_weighted(&mut none, Mat4::IDENTITY, &|_| 0.0);
        assert!(none == base, "weight 0 leaves the mesh alone");
        let mut one = base.clone();
        d.apply_weighted(&mut one, Mat4::IDENTITY, &|_| 1.0);
        assert_eq!(one, full);
        let mut half = base.clone();
        d.apply_weighted(&mut half, Mat4::IDENTITY, &|_| 0.5);
        for i in 0..base.vertex_count() as u32 {
            let mid = base.position(i).lerp(full.position(i), 0.5);
            assert!((half.position(i) - mid).length() < 1e-5);
        }
        // A weight that depends on position: only the upper half moves; bad weights count as 1.
        let mut top = base.clone();
        d.apply_weighted(&mut top, Mat4::IDENTITY, &|p| if p.y > 0.0 { 1.0 } else { 0.0 });
        for i in 0..base.vertex_count() as u32 {
            if base.position(i).y <= 0.0 {
                assert_eq!(top.position(i), base.position(i));
            }
        }
        let mut nan = base.clone();
        d.apply_weighted(&mut nan, Mat4::IDENTITY, &|_| f32::NAN);
        assert_eq!(nan, full);
        nan.validate().unwrap();
    }

    #[test]
    fn singular_frames_are_ignored() {
        let base = Primitive::Cube { size: Vec3::ONE, segments: 1 }.build().unwrap();
        let mut m = base.clone();
        Deformer::Twist { angle: 45.0 }.apply(&mut m, Mat4::ZERO);
        assert_eq!(m, base);
    }

    use crate::bvh::TriBvh;
    use proptest::prelude::*;

    fn cylinder() -> PolyMesh {
        Primitive::Cylinder { radius: 0.5, height: 4.0, sides: 12, rings: 8, caps: true }.build().unwrap()
    }

    fn run(d: Deformer, m: &PolyMesh, limits: Limits) -> Vec<Vec3> {
        let mut pts = m.positions().to_vec();
        let one = |_: Vec3| 1.0;
        d.apply_points(
            &mut pts,
            &Context { to_local: Mat4::IDENTITY, limits, weight: &one, topology: Some(m), rest: None, target: None, time: Time::default(), curve: None },
        );
        pts
    }

    fn with_curve(d: &Deformer, m: &PolyMesh, curve: &[Vec3]) -> Vec<Vec3> {
        let mut pts = m.positions().to_vec();
        let one = |_: Vec3| 1.0;
        d.apply_points(
            &mut pts,
            &Context {
                to_local: Mat4::IDENTITY,
                limits: Limits::default(),
                weight: &one,
                topology: Some(m),
                rest: None,
                target: None,
                time: Time::default(),
                curve: Some(curve),
            },
        );
        pts
    }

    #[test]
    fn a_wire_moves_the_points_near_its_curve_as_the_curve_moves() {
        let m = Primitive::Plane { width: 4.0, depth: 4.0, segments: 16 }.build().unwrap();
        // A line across the plane along X, then its middle lifted by 1.
        let rest: Vec<Vec3> = (0..=8).map(|i| Vec3::new(-2.0 + i as f32 * 0.5, 0.0, 0.0)).collect();
        let lifted: Vec<Vec3> = rest.iter().map(|p| *p + Vec3::Y * (1.0 - p.x.abs() / 2.0)).collect();
        let d = Deformer::Wire { radius: 1.0, strength: 1.0, rest: Some(std::sync::Arc::new(rest.clone())) };
        let out = with_curve(&d, &m, &lifted);
        for (p, q) in m.positions().iter().zip(&out) {
            let near = p.z.abs();
            if near < 1e-4 {
                // On the wire: exactly where the wire went.
                assert!((q.y - (1.0 - p.x.abs() / 2.0)).abs() < 1e-4, "{p} -> {q}");
            } else if near >= 1.0 {
                assert_eq!(p, q, "beyond the reach nothing moves");
            } else {
                assert!(q.y >= 0.0 && q.y <= 1.0 - p.x.abs() / 2.0 + 1e-4);
            }
        }
        // The rest curve itself changes nothing; no rest, nothing happens and it says so.
        assert_eq!(with_curve(&d, &m, &rest), m.positions().to_vec());
        let unbound = Deformer::Wire { radius: 1.0, strength: 1.0, rest: None };
        assert_eq!(with_curve(&unbound, &m, &lifted), m.positions().to_vec());
        assert!(unbound.problem(m.vertex_count()).is_some());
        // A curve with another point count is matched along its length.
        let coarse: Vec<Vec3> = [-2.0f32, 0.0, 2.0].iter().map(|x| Vec3::new(*x, 1.0 - x.abs() / 2.0, 0.0)).collect();
        let out2 = with_curve(&d, &m, &coarse);
        let mid = m.positions().iter().position(|p| p.length() < 1e-4).unwrap();
        assert!((out2[mid].y - 1.0).abs() < 1e-3);
    }

    #[test]
    fn wrinkles_fold_the_middle_and_leave_the_edges() {
        let m = Primitive::Plane { width: 2.0, depth: 2.0, segments: 40 }.build().unwrap();
        let out = run(Deformer::Wrinkle { count: 4, depth: 0.1 }, &m, Limits::default());
        let mut lifted = 0;
        for (p, q) in m.positions().iter().zip(&out) {
            assert!((q.y - p.y).abs() <= 0.1 + 1e-5);
            if (p.x.abs() - 1.0).abs() < 1e-5 || (p.z.abs() - 1.0).abs() < 1e-5 {
                assert!((q.y - p.y).abs() < 1e-5, "edges stay");
            }
            if (q.y - p.y).abs() > 0.02 {
                lifted += 1;
            }
        }
        assert!(lifted > 100, "{lifted}");
        assert_eq!(run(Deformer::Wrinkle { count: 0, depth: 0.1 }, &m, Limits::default()), m.positions().to_vec());
    }

    #[test]
    fn a_push_sphere_dents_the_mesh_to_its_surface() {
        let m = Primitive::Plane { width: 4.0, depth: 4.0, segments: 20 }.build().unwrap();
        let limits = Limits { fit_to_parent: false, size: Vec3::splat(100.0), ..Limits::default() };
        let to_local = Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0));
        let one = |_: Vec3| 1.0;
        let mut pts = m.positions().to_vec();
        let d = Deformer::PushSphere { radius: 1.0, soft: 0.0 };
        d.apply_points(&mut pts, &Context { to_local, limits, weight: &one, topology: Some(&m), rest: None, target: None, time: Time::default(), curve: None });
        for (p, q) in m.positions().iter().zip(&pts) {
            let c = Vec3::new(0.0, 0.5, 0.0);
            assert!((*q - c).length() >= 1.0 - 1e-4, "outside the sphere");
            if (*p - c).length() > 1.0 {
                assert!((*p - *q).length() < 1e-5, "outside points stay");
            }
        }
        assert!(pts.iter().any(|q| q.y < -0.4), "the dent goes down");
    }

    #[test]
    fn wind_waves_the_top_and_leaves_the_base_and_runs_with_the_time() {
        let m = cylinder();
        let at = |seconds: f64| {
            let mut pts = m.positions().to_vec();
            let one = |_: Vec3| 1.0;
            let d = Deformer::Wind { amplitude: 0.2, wavelength: 2.0, speed: 1.0, flutter: 0.0 };
            d.apply_points(
                &mut pts,
                &Context {
                    to_local: Mat4::IDENTITY,
                    limits: Limits::default(),
                    weight: &one,
                    topology: Some(&m),
                    rest: None,
                    target: None,
                    time: Time { frame: seconds * 24.0, seconds },
                    curve: None,
                },
            );
            pts
        };
        let (lo, hi) = m.positions().iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        let now = at(0.0);
        for (p, q) in m.positions().iter().zip(&now) {
            // Only Z moves, by at most the amplitude times the height through the box.
            assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6);
            let t = (p.y - lo) / (hi - lo);
            assert!((q.z - p.z).abs() <= 0.2 * t + 1e-5);
            if (p.y - lo).abs() < 1e-6 {
                assert!((q.z - p.z).abs() < 1e-6, "the base stays put");
            }
        }
        assert!(now.iter().zip(m.positions()).any(|(q, p)| (q.z - p.z).abs() > 0.05), "the top moves");
        // Half a wavelength later (one second at speed 1 over wavelength 2) the wave has flipped.
        let later = at(1.0);
        for ((a, b), p) in now.iter().zip(&later).zip(m.positions()) {
            assert!(((a.z - p.z) + (b.z - p.z)).abs() < 1e-4);
        }
        assert!(Deformer::Wind { amplitude: 0.1, wavelength: 1.0, speed: 1.0, flutter: 0.0 }.is_time_dependent());
        assert!(!Deformer::Wind { amplitude: 0.1, wavelength: 1.0, speed: 0.0, flutter: 0.0 }.is_time_dependent());
    }

    #[test]
    fn melt_sinks_points_to_the_floor_and_spreads_them_there() {
        let m = cylinder();
        let (lo, hi) = m.positions().iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        let half = run(Deformer::Melt { amount: 0.5, spread: 1.0, seed: 3 }, &m, Limits::default());
        let full = run(Deformer::Melt { amount: 1.0, spread: 1.0, seed: 3 }, &m, Limits::default());
        let none = run(Deformer::Melt { amount: 0.0, spread: 1.0, seed: 3 }, &m, Limits::default());
        assert_eq!(none, m.positions().to_vec(), "no amount, no melt");
        let top = |pts: &[Vec3]| pts.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!(top(&half) < hi - 0.1 && top(&half) > lo, "half melted sinks");
        assert!(top(&full) < top(&half), "more melts further");
        // Nothing goes below the floor, and the bottom spreads wider than it was.
        assert!(full.iter().all(|p| p.y >= lo - 1e-5));
        let width = |pts: &[Vec3]| pts.iter().map(|p| glam::Vec2::new(p.x, p.z).length()).fold(0.0, f32::max);
        assert!(width(&full) > width(m.positions()) + 0.1);
        // The same seed melts the same way.
        assert_eq!(full, run(Deformer::Melt { amount: 1.0, spread: 1.0, seed: 3 }, &m, Limits::default()));
    }

    #[test]
    fn inflate_moves_every_point_along_its_normal() {
        let m = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
        let out = run(Deformer::Inflate { amount: 0.25 }, &m, Limits::default());
        for q in &out {
            assert!((q.length() - 1.25).abs() < 0.05, "{}", q.length());
        }
        let thin = run(Deformer::Inflate { amount: -0.25 }, &m, Limits::default());
        assert!(thin.iter().all(|q| (q.length() - 0.75).abs() < 0.05));
    }

    #[test]
    fn bulge_swells_the_middle_by_its_formula_and_leaves_the_ends() {
        let m = cylinder();
        let out = run(Deformer::Bulge { amount: 0.5 }, &m, Limits::default());
        for (p, q) in m.positions().iter().zip(&out) {
            let t = (p.y + 2.0) / 4.0;
            let k = 1.0 + 0.5 * 4.0 * t * (1.0 - t);
            assert!((q.x - p.x * k).abs() < 1e-5 && (q.z - p.z * k).abs() < 1e-5 && q.y == p.y, "{p} -> {q}");
        }
        let mid = m.positions().iter().position(|p| p.y.abs() < 1e-6).unwrap();
        assert!((out[mid].x.hypot(out[mid].z) - 0.75).abs() < 1e-4, "half as much again at mid height");
    }

    #[test]
    fn squash_and_stretch_keep_the_volume() {
        let m = cylinder();
        for a in [-0.5f32, 0.5, 2.0] {
            let out = run(Deformer::Squash { amount: a }, &m, Limits::default());
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for p in &out {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            let (h, w) = (hi.y - lo.y, hi.x - lo.x);
            assert!((h - 4.0 * (1.0 + a)).abs() < 1e-4, "height {h}");
            assert!((h * w * w - 4.0 * 1.0 * 1.0).abs() < 1e-3, "volume of the bounding box stays: {}", h * w * w);
        }
        // The centre of the box stays where it was.
        let out = run(Deformer::Squash { amount: 1.0 }, &m, Limits::default());
        let mean_y: f32 = out.iter().map(|p| p.y).sum::<f32>() / out.len() as f32;
        assert!(mean_y.abs() < 1e-5);
    }

    fn bumpy_plane() -> PolyMesh {
        let mut m = Primitive::Plane { width: 4.0, depth: 4.0, segments: 8 }.build().unwrap();
        m.map_positions(|i, p| if i % 7 == 3 { p + Vec3::Y * 0.5 } else { p });
        m
    }

    fn roughness(pts: &[Vec3]) -> f32 {
        let mean = pts.iter().map(|p| p.y).sum::<f32>() / pts.len() as f32;
        pts.iter().map(|p| (p.y - mean).powi(2)).sum::<f32>()
    }

    #[test]
    fn smoothing_flattens_bumps_more_with_more_passes_and_stays_put_without_any() {
        let m = bumpy_plane();
        let base = roughness(m.positions());
        let one = roughness(&run(Deformer::Smooth { iterations: 1, strength: 0.5 }, &m, Limits::default()));
        let ten = roughness(&run(Deformer::Smooth { iterations: 10, strength: 0.5 }, &m, Limits::default()));
        assert!(one < base && ten < one, "{base} > {one} > {ten}");
        assert!(run(Deformer::Smooth { iterations: 0, strength: 1.0 }, &m, Limits::default()) == m.positions());
        assert!(run(Deformer::Smooth { iterations: 5, strength: 0.0 }, &m, Limits::default()) == m.positions());
        // A huge pass count is capped, not looped.
        let out = run(Deformer::Smooth { iterations: u32::MAX, strength: 1.0 }, &m, Limits::default());
        assert!(out.iter().all(|p| p.is_finite()));
    }

    #[test]
    fn delta_smoothing_smooths_the_change_and_keeps_the_rest() {
        let m = Primitive::Plane { width: 4.0, depth: 4.0, segments: 8 }.build().unwrap();
        // The stack so far lifted one point by 1.
        let rest = m.positions().to_vec();
        let mut lifted = rest.clone();
        lifted[40].y += 1.0;
        let one = |_: Vec3| 1.0;
        let cx = Context {
            to_local: Mat4::IDENTITY,
            limits: Limits::default(),
            weight: &one,
            topology: Some(&m),
            rest: Some(&rest),
            target: None,
            time: Time::default(),
            curve: None,
        };
        let mut out = lifted.clone();
        Deformer::DeltaSmooth { iterations: 3, strength: 0.5 }.apply_points(&mut out, &cx);
        assert!(out[40].y < 1.0 && out[40].y > 0.0, "the spike came down: {}", out[40].y);
        let spread: Vec<_> = m.vertex_neighbors(40).collect();
        assert!(spread.iter().all(|n| out[*n as usize].y > 0.0), "and its neighbours came up");
        // Points the deformers before did not move keep their rest place exactly (x and z too).
        assert!(out.iter().zip(&rest).all(|(o, r)| (o.x - r.x).abs() < 1e-6 && (o.z - r.z).abs() < 1e-6));
        // Without the rest points, or with the wrong number, nothing happens.
        let mut same = lifted.clone();
        Deformer::DeltaSmooth { iterations: 3, strength: 1.0 }.apply_points(&mut same, &Context { rest: None, ..cx });
        assert!(same == lifted);
        // No change before this deformer: the delta is zero, so nothing moves.
        let mut still = rest.clone();
        Deformer::DeltaSmooth { iterations: 3, strength: 1.0 }.apply_points(&mut still, &cx);
        assert!(still == rest);
    }

    #[test]
    fn displacement_moves_along_normals_by_at_most_the_amplitude_and_is_seeded() {
        let m = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
        let d = Deformer::Displace { amplitude: 0.2, scale: 2.0, octaves: 3, seed: 5, source: DisplaceSource::Noise };
        let out = run(d.clone(), &m, Limits::default());
        let normals = m.vertex_normals();
        let mut moved = 0;
        for ((p, q), n) in m.positions().iter().zip(&out).zip(&normals) {
            let delta = *q - *p;
            assert!(delta.length() <= 0.2 + 1e-5, "{}", delta.length());
            if delta.length() > 1e-4 {
                moved += 1;
                assert!(delta.normalize().dot(*n).abs() > 0.99, "along the normal");
            }
        }
        assert!(moved > m.vertex_count() / 2);
        assert!(run(d.clone(), &m, Limits::default()) == out, "the same seed gives the same result");
        let other = Deformer::Displace { amplitude: 0.2, scale: 2.0, octaves: 3, seed: 6, source: DisplaceSource::Noise };
        assert!(run(other, &m, Limits::default()) != out);
        // From the fields: the weight is the height, so a weight of 1 everywhere lifts every
        // point by exactly the amplitude.
        let field = Deformer::Displace { amplitude: 0.3, scale: 1.0, octaves: 1, seed: 1, source: DisplaceSource::Field };
        let lifted = run(field, &m, Limits::default());
        for ((p, q), n) in m.positions().iter().zip(&lifted).zip(&normals) {
            assert!((*q - (*p + *n * 0.3)).length() < 1e-5);
        }
    }

    #[test]
    fn shrink_wrapping_puts_points_on_the_target_closest_or_projected() {
        let target = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
        let bvh = TriBvh::from_mesh(&target, Mat4::IDENTITY);
        let ball = Primitive::Sphere { radius: 0.5, segments: 16, rings: 8 }.build().unwrap();
        let one = |_: Vec3| 1.0;
        let mut pts = ball.positions().to_vec();
        let cx = Context {
            to_local: Mat4::IDENTITY,
            limits: Limits::default(),
            weight: &one,
            topology: Some(&ball),
            rest: None,
            target: Some(&bvh),
            time: Time::default(),
            curve: None,
        };
        Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.0 }.apply_points(&mut pts, &cx);
        assert!(pts.iter().all(|p| (p.abs().max_element() - 1.0).abs() < 1e-4), "every point is on the cube's surface");
        // An offset keeps them off it, outward.
        let mut off = ball.positions().to_vec();
        Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.25 }.apply_points(&mut off, &cx);
        assert!(off.iter().all(|p| (p.abs().max_element() - 1.25).abs() < 1e-4));
        // Projected along Y: the x and z of every point are kept.
        let mut proj = ball.positions().to_vec();
        Deformer::ShrinkWrap { mode: WrapMode::Project, offset: 0.0 }.apply_points(&mut proj, &cx);
        for (p, q) in ball.positions().iter().zip(&proj) {
            assert!((p.x - q.x).abs() < 1e-5 && (p.z - q.z).abs() < 1e-5 && (q.y.abs() - 1.0).abs() < 1e-4, "{p} -> {q}");
        }
        // Weight 0 leaves it; half weight goes half way; no target does nothing.
        let zero = |_: Vec3| 0.0;
        let mut still = ball.positions().to_vec();
        Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.0 }.apply_points(&mut still, &Context { weight: &zero, ..cx });
        assert!(still == ball.positions());
        let half = |_: Vec3| 0.5;
        let mut mid = ball.positions().to_vec();
        Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.0 }.apply_points(&mut mid, &Context { weight: &half, ..cx });
        assert!(mid.iter().zip(ball.positions().iter().zip(&pts)).all(|(m, (p, wrapped))| (*m - p.lerp(*wrapped, 0.5)).length() < 1e-5));
        let mut none = ball.positions().to_vec();
        Deformer::ShrinkWrap { mode: WrapMode::Closest, offset: 0.0 }.apply_points(&mut none, &Context { target: None, ..cx });
        assert!(none == ball.positions());
    }

    #[test]
    fn limit_modes_and_the_box_change_what_is_reached() {
        let m = cylinder();
        let twist = Deformer::Twist { angle: 90.0 };
        let angle_of = |p: Vec3| p.z.atan2(p.x);
        // Points above the box when it is smaller than the mesh.
        let small = Limits { mode: LimitMode::Limited, fit_to_parent: false, size: Vec3::new(2.0, 2.0, 2.0), whole_group: false };
        let top = m.positions().iter().position(|p| (p.y - 2.0).abs() < 1e-6 && p.x > 0.4).unwrap();
        let limited = run(twist.clone(), &m, small);
        let unlimited = run(twist.clone(), &m, Limits { mode: LimitMode::Unlimited, ..small });
        let within = run(twist.clone(), &m, Limits { mode: LimitMode::WithinBox, ..small });
        let turned = |out: &[Vec3]| (angle_of(out[top]) - angle_of(m.position(top as u32))).to_degrees().abs();
        assert!((turned(&limited) - 90.0).abs() < 1e-2, "held at the end value: {}", turned(&limited));
        assert!(turned(&unlimited) > 130.0, "keeps turning: {}", turned(&unlimited));
        assert!(turned(&within) < 1e-3, "outside the box, untouched");
        // A point inside the box moves in all three modes the same way.
        let inside = m.positions().iter().position(|p| p.y.abs() < 1e-6 && p.x > 0.4).unwrap();
        assert!((limited[inside] - unlimited[inside]).length() < 1e-5 && (limited[inside] - within[inside]).length() < 1e-5);
        assert!(limited[inside] != m.position(inside as u32));
        // Fitting to the mesh is the old behaviour.
        let old = run(twist.clone(), &m, Limits::default());
        let mut reference = m.clone();
        twist.apply(&mut reference, Mat4::IDENTITY);
        assert!(old == reference.positions());
    }

    #[test]
    fn limits_serialise_with_defaults_for_old_files() {
        let l: Limits = serde_json::from_str("{}").unwrap();
        assert_eq!(l, Limits::default());
        let json = serde_json::to_string(&Limits { mode: LimitMode::WithinBox, fit_to_parent: false, size: Vec3::ONE, whole_group: false }).unwrap();
        assert!(json.contains("within_box"));
        for k in KINDS {
            let d = Deformer::default_of(k).unwrap();
            assert_eq!(serde_json::from_str::<Deformer>(&serde_json::to_string(&d).unwrap()).unwrap(), d);
            assert_eq!(d.kind(), *k);
        }
        assert!(Deformer::default_of("shrink_wrap").unwrap().needs_target());
    }

    fn any_f32() -> impl Strategy<Value = f32> {
        prop_oneof![proptest::num::f32::ANY, -10.0f32..10.0, Just(f32::NAN), Just(f32::INFINITY), Just(0.0)]
    }

    #[test]
    fn the_formula_deformer_moves_points_by_its_value_along_the_chosen_direction() {
        let m = cylinder();
        // Along the deformer's Y axis by the point's own height: every point doubles its height.
        let up = Deformer::Formula { expr: "y".into(), along: Along::Y, amount: 1.0 };
        let out = run(up, &m, Limits::default());
        for (p, q) in m.positions().iter().zip(&out) {
            assert!((q.y - 2.0 * p.y).abs() < 1e-5 && (q.x - p.x).abs() < 1e-6 && (q.z - p.z).abs() < 1e-6, "{p} -> {q}");
        }
        // Along the normal by a constant: a sphere grows by exactly that much.
        let ball = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
        let grow = Deformer::Formula { expr: "0.25".into(), along: Along::Normal, amount: 1.0 };
        let out = run(grow, &ball, Limits::default());
        assert!(out.iter().all(|q| (q.length() - 1.25).abs() < 1e-3), "{:?}", out.first());
        // `t` runs 0 to 1 up the box; radial moves away from the Y axis; amount scales.
        let flare = Deformer::Formula { expr: "t".into(), along: Along::Radial, amount: 0.5 };
        let out = run(flare, &m, Limits::default());
        let top = m.positions().iter().position(|p| (p.y - 2.0).abs() < 1e-6 && p.x > 0.4).unwrap();
        let bottom = m.positions().iter().position(|p| (p.y + 2.0).abs() < 1e-6 && p.x > 0.4).unwrap();
        assert!((out[top].x - (m.position(top as u32).x + 0.5)).abs() < 1e-4);
        assert!((out[bottom] - m.position(bottom as u32)).length() < 1e-6);
        // The time moves it; a point where the formula gives no number stays.
        let wave = Deformer::Formula { expr: "time".into(), along: Along::X, amount: 1.0 };
        assert!(wave.is_time_dependent() && !Deformer::Formula { expr: "x".into(), along: Along::X, amount: 1.0 }.is_time_dependent());
        let mut pts = m.positions().to_vec();
        let one = |_: Vec3| 1.0;
        let at = Time { frame: 48.0, seconds: 2.0 };
        wave.apply_points(
            &mut pts,
            &Context { to_local: Mat4::IDENTITY, limits: Limits::default(), weight: &one, topology: Some(&m), rest: None, target: None, time: at, curve: None },
        );
        assert!((pts[0].x - (m.position(0).x + 2.0)).abs() < 1e-5);
        let odd = Deformer::Formula { expr: "1 / (i - 3)".into(), along: Along::Y, amount: 1.0 };
        let out = run(odd, &m, Limits::default());
        assert_eq!(out[3], m.position(3), "division by zero at point 3 leaves it");
        assert!(out[4] != m.position(4));
    }

    #[test]
    fn a_formula_deformer_over_its_work_cap_or_with_unknown_names_changes_nothing() {
        let long = format!("1{}", "+1".repeat(250));
        let cost = modelcraft_anim::expr::Expr::parse(&long).unwrap().cost();
        let points = MAX_FORMULA_WORK / cost + 1;
        let d = Deformer::Formula { expr: long, along: Along::Y, amount: 1.0 };
        assert!(d.problem(points).is_some_and(|p| p.contains("steps")), "over the cap is a problem");
        assert!(d.problem(points - 1).is_none(), "one point fewer fits");
        let mut pts = vec![Vec3::ZERO; points];
        let one = |_: Vec3| 1.0;
        let cx = Context {
            to_local: Mat4::IDENTITY,
            limits: Limits::default(),
            weight: &one,
            topology: None,
            rest: None,
            target: None,
            time: Time::default(),
            curve: None,
        };
        d.apply_points(&mut pts, &cx);
        assert!(pts.iter().all(|p| *p == Vec3::ZERO), "nothing ran");
        for bad in ["@1.translate.x", "self.translate.x", "1 +"] {
            let d = Deformer::Formula { expr: bad.into(), along: Along::Y, amount: 1.0 };
            assert!(d.problem(10).is_some(), "{bad}");
            let mut pts = vec![Vec3::ONE; 10];
            d.apply_points(&mut pts, &cx);
            assert!(pts.iter().all(|p| *p == Vec3::ONE), "{bad}");
        }
        let huge = Deformer::Formula { expr: "x".repeat(100_000), along: Along::Y, amount: f32::NAN }.sanitized();
        assert!(matches!(&huge, Deformer::Formula { expr, amount, .. } if expr.len() == modelcraft_anim::expr::MAX_SOURCE && *amount == 0.0));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]
        /// Whatever the numbers, a deformer leaves every point finite and the topology alone.
        #[test]
        fn any_deformer_with_any_numbers_keeps_points_finite(
            kind in 0usize..18, a in any_f32(), b in any_f32(), n in any::<u32>(), seed in any::<u32>(),
            mode in 0usize..3, fit in any::<bool>(), size in any_f32(), w in any_f32(),
        ) {
            let m = Primitive::Sphere { radius: 1.0, segments: 8, rings: 6 }.build().unwrap();
            let d = match kind {
                0 => Deformer::Bend { angle: a },
                1 => Deformer::Twist { angle: a },
                2 => Deformer::Taper { amount: a },
                3 => Deformer::Ripple { amplitude: a, frequency: b },
                4 => Deformer::Round { amount: a },
                5 => Deformer::Shear { x: a, z: b },
                6 => Deformer::Bulge { amount: a },
                7 => Deformer::Squash { amount: a },
                8 => Deformer::Smooth { iterations: n % 200, strength: a },
                9 => Deformer::DeltaSmooth { iterations: n % 200, strength: a },
                10 => Deformer::Displace { amplitude: a, scale: b, octaves: n, seed, source: if n % 2 == 0 { DisplaceSource::Noise } else { DisplaceSource::Field } },
                11 => Deformer::ShrinkWrap { mode: if n % 2 == 0 { WrapMode::Closest } else { WrapMode::Project }, offset: a },
                13 => Deformer::Wind { amplitude: a, wavelength: b, speed: a * b, flutter: b },
                14 => Deformer::Melt { amount: a, spread: b, seed },
                15 => Deformer::Inflate { amount: a },
                16 => Deformer::Wrinkle { count: n, depth: a },
                17 => Deformer::PushSphere { radius: a, soft: b },
                _ => Deformer::Formula { expr: format!("x / (y - {b}) * {a} + i / n"), along: Along::ALL[n as usize % 5], amount: a },
            };
            let limits = Limits { mode: [LimitMode::Limited, LimitMode::Unlimited, LimitMode::WithinBox][mode], fit_to_parent: fit, size: Vec3::splat(size), whole_group: false };
            let target = TriBvh::from_mesh(&Primitive::Cube { size: Vec3::splat(1.5), segments: 1 }.build().unwrap(), Mat4::IDENTITY);
            let weight = move |_: Vec3| w;
            let mut pts = m.positions().to_vec();
            let rest = pts.clone();
            d.apply_points(&mut pts, &Context { to_local: Mat4::IDENTITY, limits, weight: &weight, topology: Some(&m), rest: Some(&rest), target: Some(&target), time: Time { frame: f64::from(b) * 24.0, seconds: f64::from(b) }, curve: None });
            prop_assert!(pts.iter().all(|p| p.is_finite()), "{d:?}");
            let mut out = m.clone();
            prop_assert!(out.set_positions(&pts).is_ok());
            prop_assert!(out.validate().is_ok());
        }
    }
}
