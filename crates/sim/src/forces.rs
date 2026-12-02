//! Force objects: gravity, wind, turbulence, vortex, attraction and drag placed in the scene,
//! acting on every simulation that takes them (particles, cloth, hair, rigid bodies).
//!
//! A force is an object with a place in the world: its matrix sets where it is (attraction and
//! vortex centres, the start of a falloff) and which way it points (its own -Y for gravity, +X for
//! wind, +Y for a vortex axis). A bake samples each force object's matrix once per frame, so a
//! keyed force moves through the run, and the force is linear between frames across the substeps.
//!
//! A force with a `radius` fades smoothly to nothing at that distance from its centre (a
//! smoothstep, so there is no kink); zero reaches everywhere. All randomness (turbulence) is a
//! pure function of position, time and the run's seed, so a bake repeats bit for bit.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::field::{Wind, vector_noise};

/// Most force objects one bake takes.
pub const MAX_FORCES: usize = 64;
/// The strongest acceleration a force may give, m/s².
pub const MAX_STRENGTH: f32 = 10_000.0;

/// What a force does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForceKind {
    /// A constant acceleration along the object's -Y.
    #[default]
    Gravity,
    /// Air moving along the object's +X: things are dragged toward its speed.
    Wind,
    /// A smooth random push that drifts over time.
    Turbulence,
    /// A swirl around the object's +Y axis.
    Vortex,
    /// A pull toward the object's centre (a negative strength pushes away).
    Attract,
    /// Slows things down: a pull toward standing still.
    Drag,
}

impl ForceKind {
    pub const ALL: [ForceKind; 6] = [ForceKind::Gravity, ForceKind::Wind, ForceKind::Turbulence, ForceKind::Vortex, ForceKind::Attract, ForceKind::Drag];

    /// Stable id, used by the `sim add` command (`force_<id>`).
    pub fn id(self) -> &'static str {
        match self {
            ForceKind::Gravity => "gravity",
            ForceKind::Wind => "wind",
            ForceKind::Turbulence => "turbulence",
            ForceKind::Vortex => "vortex",
            ForceKind::Attract => "attract",
            ForceKind::Drag => "drag",
        }
    }

    pub fn from_id(id: &str) -> Option<ForceKind> {
        ForceKind::ALL.into_iter().find(|k| k.id() == id)
    }
}

/// Which simulations a force acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Affects {
    pub particles: bool,
    pub cloth: bool,
    pub hair: bool,
    pub rigid: bool,
}

impl Default for Affects {
    fn default() -> Affects {
        Affects { particles: true, cloth: true, hair: true, rigid: true }
    }
}

/// The settings of one force object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForceSettings {
    pub kind: ForceKind,
    /// Acceleration in m/s² (gravity, turbulence, vortex, attract); the wind's speed in m/s; drag
    /// per second.
    pub strength: f32,
    /// Where it fades out, metres from the centre (0: everywhere).
    #[serde(default)]
    pub radius: f32,
    /// Gusts of the wind: 0 (steady) to 1.
    #[serde(default)]
    pub turbulence: f32,
    /// Size of turbulence features, metres.
    #[serde(default = "two")]
    pub scale: f32,
    /// How fast turbulence changes, features per second.
    #[serde(default = "half")]
    pub speed: f32,
    #[serde(default)]
    pub affects: Affects,
}

fn two() -> f32 {
    2.0
}
fn half() -> f32 {
    0.5
}

impl ForceSettings {
    /// A force of `kind` with a strength that suits it.
    pub fn new(kind: ForceKind) -> ForceSettings {
        let strength = match kind {
            ForceKind::Gravity => 9.81,
            ForceKind::Wind => 5.0,
            ForceKind::Turbulence => 3.0,
            ForceKind::Vortex => 4.0,
            ForceKind::Attract => 5.0,
            ForceKind::Drag => 0.5,
        };
        ForceSettings { kind, strength, radius: 0.0, turbulence: 0.0, scale: 2.0, speed: 0.5, affects: Affects::default() }
    }

    /// Clamp every number into a usable range (data from a file or a command).
    pub fn sanitize(&mut self) {
        let fin = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.strength = fin(self.strength, -MAX_STRENGTH, MAX_STRENGTH, 0.0);
        self.radius = fin(self.radius, 0.0, 1e6, 0.0);
        self.turbulence = fin(self.turbulence, 0.0, 1.0, 0.0);
        self.scale = fin(self.scale, 0.01, 1e4, 2.0);
        self.speed = fin(self.speed, 0.0, 1e3, 0.5);
    }
}

/// One force object over a bake: its settings and its world matrix at every frame of the run
/// (one matrix for a still force).
#[derive(Clone, Debug, PartialEq)]
pub struct ForceTrack {
    pub settings: ForceSettings,
    /// World matrices, one per frame from the start frame; the last one holds after the end.
    pub motion: Vec<Mat4>,
    /// The strength at every frame from the start frame when it is keyed (the last one holds
    /// after the end); empty: `settings.strength` throughout.
    pub strengths: Vec<f32>,
}

/// A force at one instant: where it is and which way it points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Force {
    pub settings: ForceSettings,
    pub centre: Vec3,
    /// The object's unit axes in the world.
    pub x: Vec3,
    pub y: Vec3,
}

impl ForceTrack {
    /// The force at frame index `i` (0: the start frame) blended `alpha` of the way to the next.
    pub fn at(&self, i: usize, alpha: f32) -> Force {
        let pick = |k: usize| self.motion.get(k.min(self.motion.len().saturating_sub(1))).copied().unwrap_or(Mat4::IDENTITY);
        let (a, b) = (pick(i), pick(i + 1));
        let centre = a.transform_point3(Vec3::ZERO).lerp(b.transform_point3(Vec3::ZERO), alpha);
        let x = a.transform_vector3(Vec3::X).lerp(b.transform_vector3(Vec3::X), alpha).normalize_or(Vec3::X);
        let y = a.transform_vector3(Vec3::Y).lerp(b.transform_vector3(Vec3::Y), alpha).normalize_or(Vec3::Y);
        let ok = centre.is_finite() && x.is_finite() && y.is_finite();
        let mut settings = self.settings;
        if let Some(last) = self.strengths.len().checked_sub(1) {
            let (s0, s1) = (self.strengths[i.min(last)], self.strengths[(i + 1).min(last)]);
            let s = s0 + (s1 - s0) * alpha.clamp(0.0, 1.0);
            settings.strength = if s.is_finite() { s.clamp(-MAX_STRENGTH, MAX_STRENGTH) } else { 0.0 };
        }
        Force { settings, centre: if ok { centre } else { Vec3::ZERO }, x: if ok { x } else { Vec3::X }, y: if ok { y } else { Vec3::Y } }
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Force {
    /// How much of the force reaches `p`: 1 at the centre, fading to 0 at the radius.
    pub fn falloff(&self, p: Vec3) -> f32 {
        let r = self.settings.radius;
        if r <= 0.0 {
            return 1.0;
        }
        1.0 - smoothstep((p - self.centre).length() / r)
    }

    /// The acceleration on a point at `p` moving at `v`, at `time` seconds into a run seeded with
    /// `seed`. Finite for finite input.
    pub fn acceleration(&self, p: Vec3, v: Vec3, time: f32, seed: u32) -> Vec3 {
        let s = &self.settings;
        let fall = self.falloff(p);
        if fall <= 0.0 || s.strength == 0.0 {
            return Vec3::ZERO;
        }
        let a = match s.kind {
            ForceKind::Gravity => -self.y * s.strength,
            ForceKind::Wind => {
                let wind = Wind { direction: self.x.to_array(), strength: s.strength.abs(), turbulence: s.turbulence, scale: s.scale, speed: s.speed };
                // Drag toward the air speed, one per second: the wind's speed is what things reach.
                wind.velocity_at(p, time, seed) - v
            }
            ForceKind::Turbulence => {
                let q = p / s.scale.max(0.01) + Vec3::splat(time * s.speed);
                vector_noise(q, seed.wrapping_add(0x7f4a)) * s.strength
            }
            ForceKind::Vortex => {
                let to = p - self.centre;
                let radial = to - self.y * to.dot(self.y);
                self.y.cross(radial).normalize_or_zero() * s.strength
            }
            ForceKind::Attract => {
                let to = self.centre - p;
                let d = to.length();
                if d < 1e-4 { Vec3::ZERO } else { to / d * s.strength }
            }
            ForceKind::Drag => -v * s.strength,
        };
        let a = a * fall;
        if a.is_finite() { a.clamp_length_max(MAX_STRENGTH * 10.0) } else { Vec3::ZERO }
    }
}

/// The forces of a bake that act on one kind of simulation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForceSet {
    pub tracks: Vec<ForceTrack>,
}

impl ForceSet {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The forces at frame index `i`, `alpha` of the way to the next frame.
    pub fn at(&self, i: usize, alpha: f32) -> Vec<Force> {
        self.tracks.iter().map(|t| t.at(i, alpha)).collect()
    }

    /// The summed acceleration of `forces` on a point.
    pub fn sum(forces: &[Force], p: Vec3, v: Vec3, time: f32, seed: u32) -> Vec3 {
        forces.iter().fold(Vec3::ZERO, |a, f| a + f.acceleration(p, v, time, seed))
    }
}
