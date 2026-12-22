//! Fire for the `opensmoke` gas solver, with no scene, file or UI dependency.
//!
//! Fire here is a gas that burns: an emitter adds fuel and holds a pilot temperature, fuel
//! above its ignition temperature turns into heat, soot and a larger volume of gas, the heat
//! lifts the gas and the expansion pushes it outward, and the flame cools by radiation as it
//! rises. The burning itself is one kernel ([`stage`], `fire.wgsl`) that the gas solver runs in
//! every step; everything else is the gas solver.
//!
//! - [`FireSettings`]: the combustion model in physical units, and [`FireSettings::gas`], the
//!   gas settings that suit a flame.
//! - [`Preset`]: a candle, a campfire, a torch and a blaze.
//! - [`blackbody`]: the colour of the glow from Planck's law, and [`blackbody::Glow`], the
//!   table a renderer or a preview samples by temperature.
//!
//! What a renderer needs from a frame ([`opensmoke::GasFrame`]): `smoke` is the density that
//! scatters and absorbs, `flame` is how much each cell glows (0 to 1) and `temperature` is its
//! kelvin, which sets the glow's colour and brightness as a black body.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod blackbody;

use std::sync::Arc;

use glam::Vec3;
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::{Domain, Emitter, GasError, GasSettings, GasSolver, Shape, Stage, compose_stage};
use serde::{Deserialize, Serialize};

pub use opensmoke;

/// How the fuel burns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FireSettings {
    /// The temperature fuel starts to burn at, kelvin.
    pub ignition: f32,
    /// Fuel burnt per second where it burns: higher is a shorter, fiercer flame.
    pub burn_rate: f32,
    /// The temperature rise from burning one unit of fuel, kelvin.
    pub heat: f32,
    /// The hottest the flame gets, kelvin.
    pub hottest: f32,
    /// The volume of gas made per unit of fuel burnt: the outward push of the flame.
    pub expansion: f32,
    /// Smoke left per unit of fuel burnt.
    pub soot: f32,
    /// How much hot soot glows above the burning zone (0: only burning gas glows).
    pub ember: f32,
    /// How much the burning gas itself glows (0: only hot soot does).
    pub burn_glow: f32,
}

impl Default for FireSettings {
    fn default() -> Self {
        FireSettings { ignition: 700.0, burn_rate: 3.2, heat: 1750.0, hottest: 2100.0, expansion: 1.6, soot: 0.5, ember: 0.35, burn_glow: 1.0 }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl FireSettings {
    /// Put every setting in its range; a value that is not a number becomes the default.
    pub fn sanitize(&mut self) {
        let d = FireSettings::default();
        self.ignition = fin(self.ignition, 300.0, 3000.0, d.ignition);
        self.burn_rate = fin(self.burn_rate, 0.0, 200.0, d.burn_rate);
        self.heat = fin(self.heat, 0.0, 10_000.0, d.heat);
        self.hottest = fin(self.hottest, self.ignition + 50.0, 6000.0, d.hottest.max(self.ignition + 50.0));
        self.expansion = fin(self.expansion, 0.0, 50.0, d.expansion);
        self.soot = fin(self.soot, 0.0, 50.0, d.soot);
        self.ember = fin(self.ember, 0.0, 10.0, d.ember);
        self.burn_glow = fin(self.burn_glow, 0.0, 1.0, d.burn_glow);
    }

    /// Gas settings that suit a flame of these settings: strong lift, fast radiative cooling,
    /// lively turbulence, and soot that thins as it rises.
    pub fn gas(&self) -> GasSettings {
        GasSettings {
            // Measured flame speeds (McCaffrey, "Purely Buoyant Diffusion Flames", 1979: about
            // 6.8 √z m/s on the axis) are those of gas rising at about 0.7 of its free lift: the
            // rest goes into the air it drags along, which a grid this coarse does not resolve.
            buoyancy: 0.7,
            weight: 0.15,
            vorticity: 0.5,
            turbulence: 3.5,
            turbulence_size: 0.18,
            turbulence_rate: 1.4,
            smoke_fade: 0.35,
            cooling: 0.5,
            radiative_cooling: 5200.0,
            hottest: self.hottest,
            // A flame needs the air around it still: with less than this a circulation the size
            // of the box blows a small fire flat (seen in the campfire preset at 1.5).
            still_air: 4.0,
            ..GasSettings::default()
        }
    }
}

/// The reaction stage that burns fuel in an `opensmoke` gas.
pub fn stage(settings: &FireSettings) -> Stage {
    let mut s = settings.clone();
    s.sanitize();
    let mut params = [0.0f32; 16];
    // The order of `Fire` in fire.wgsl: burn, products, then how much burning gas glows.
    for (slot, value) in params.iter_mut().zip([s.ignition, s.burn_rate, s.heat, s.expansion, s.soot, s.hottest, 120.0, s.ember, s.burn_glow]) {
        *slot = value;
    }
    Stage { label: "fire".into(), source: compose_stage(include_str!("fire.wgsl")), entry: "fire_react".into(), params }
}

/// A gas that burns: an `opensmoke` solver with the fire stage. `gas.hottest` is raised to the
/// flame temperature so the gas does not clip what the fire makes.
pub fn solver(gpu: Arc<Gpu>, domain: Domain, mut gas: GasSettings, fire: &FireSettings) -> Result<GasSolver, GasError> {
    let mut fire = fire.clone();
    fire.sanitize();
    if gas.hottest.is_finite() {
        gas.hottest = gas.hottest.max(fire.hottest);
    }
    GasSolver::new(gpu, domain, gas, Some(stage(&fire)))
}

/// Ready-made fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// A wick's steady teardrop, a few centimetres high.
    Candle,
    /// Logs on the ground: a flame about a metre high that breaks into tongues.
    Campfire,
    /// A fast narrow jet.
    Torch,
    /// A wide, sooty fire several metres high.
    Blaze,
}

/// A preset's parts: how it burns, how its gas behaves, where its fuel comes from and the box
/// it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub fire: FireSettings,
    pub gas: GasSettings,
    pub emitters: Vec<Emitter>,
    /// The low corner and the size of the room the fire needs, metres, the fuel at the origin.
    pub origin: Vec3,
    pub size: Vec3,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Candle, Preset::Campfire, Preset::Torch, Preset::Blaze];

    pub fn name(self) -> &'static str {
        match self {
            Preset::Candle => "candle",
            Preset::Campfire => "campfire",
            Preset::Torch => "torch",
            Preset::Blaze => "blaze",
        }
    }

    /// The fire with its fuel at the origin, on the ground plane `y = 0`.
    pub fn setup(self) -> Setup {
        let fire = FireSettings::default();
        match self {
            Preset::Candle => {
                let fire = FireSettings { burn_rate: 9.0, expansion: 0.4, soot: 0.05, ember: 0.2, hottest: 1700.0, heat: 1400.0, ..fire };
                let gas = GasSettings { turbulence: 0.15, turbulence_size: 0.02, vorticity: 0.1, smoke_fade: 2.0, ..fire.gas() };
                let wick = Emitter {
                    shape: Shape::Sphere { centre: Vec3::new(0.0, 0.012, 0.0), radius: 0.006 },
                    smoke: 0.0,
                    fuel: 14.0,
                    temperature: 1300.0,
                    velocity: Vec3::Y * 0.15,
                    push: 6.0,
                    expansion: 0.0,
                    flicker: 0.05,
                };
                Setup { fire, gas, emitters: vec![wick], origin: Vec3::new(-0.06, 0.0, -0.06), size: Vec3::new(0.12, 0.2, 0.12) }
            }
            Preset::Campfire => {
                let fire = FireSettings { soot: 0.25, ..fire };
                let gas = GasSettings { turbulence: 2.2, ..fire.gas() };
                // Three overlapping beds of embers, so the flame has more than one root.
                let bed = |x: f32, z: f32, r: f32| Emitter {
                    shape: Shape::Sphere { centre: Vec3::new(x, 0.06, z), radius: r },
                    smoke: 0.3,
                    fuel: 7.0,
                    temperature: 1250.0,
                    velocity: Vec3::Y * 0.4,
                    push: 3.0,
                    expansion: 0.0,
                    flicker: 0.8,
                };
                Setup {
                    fire,
                    gas,
                    emitters: vec![bed(0.0, 0.0, 0.16), bed(0.14, 0.06, 0.1), bed(-0.1, -0.12, 0.1)],
                    origin: Vec3::new(-0.9, 0.0, -0.9),
                    size: Vec3::new(1.8, 2.8, 1.8),
                }
            }
            Preset::Torch => {
                let fire = FireSettings { burn_rate: 6.0, expansion: 1.0, soot: 0.25, ..fire };
                let gas = GasSettings { turbulence: 4.0, turbulence_size: 0.08, ..fire.gas() };
                let nozzle = Emitter {
                    shape: Shape::Sphere { centre: Vec3::new(0.0, 0.05, 0.0), radius: 0.035 },
                    smoke: 0.0,
                    fuel: 22.0,
                    temperature: 1400.0,
                    velocity: Vec3::Y * 6.0,
                    push: 30.0,
                    expansion: 0.0,
                    flicker: 0.3,
                };
                Setup { fire, gas, emitters: vec![nozzle], origin: Vec3::new(-0.4, 0.0, -0.4), size: Vec3::new(0.8, 1.8, 0.8) }
            }
            Preset::Blaze => {
                let fire = FireSettings { burn_rate: 1.6, soot: 1.4, ember: 0.5, expansion: 2.2, ..fire };
                let gas = GasSettings { turbulence: 9.0, turbulence_size: 0.5, turbulence_rate: 1.0, smoke_fade: 0.12, ..fire.gas() };
                let pool = Emitter {
                    shape: Shape::Box { lo: Vec3::new(-0.9, 0.0, -0.9), hi: Vec3::new(0.9, 0.22, 0.9) },
                    smoke: 0.6,
                    fuel: 5.0,
                    temperature: 1300.0,
                    velocity: Vec3::Y * 0.6,
                    push: 2.0,
                    expansion: 0.0,
                    flicker: 1.0,
                };
                Setup { fire, gas, emitters: vec![pool], origin: Vec3::new(-3.5, 0.0, -3.5), size: Vec3::new(7.0, 11.0, 7.0) }
            }
        }
    }
}

impl Setup {
    /// The domain for this fire with `resolution` cells along its height.
    pub fn domain(&self, resolution: u32) -> Result<Domain, GasError> {
        let resolution = resolution.clamp(16, opensmoke::opengrid::MAX_INTERIOR);
        let cell = self.size.y / resolution as f32;
        let across = |metres: f32| ((metres / cell).round() as u32).max(8);
        Domain::new(self.origin, cell, [across(self.size.x), resolution, across(self.size.z)])
    }
}

#[cfg(test)]
mod tests;
