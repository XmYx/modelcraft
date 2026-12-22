//! Smoke and fire: a gas on a grid.
//!
//! The method is "Stable Fluids" (Stam, 1999) on a regular grid of cells around the source: each
//! step adds the source's smoke, heat and fuel, lifts hot gas (buoyancy against the smoke's
//! weight), puts back swirl with vorticity confinement ("Visual Simulation of Smoke", Fedkiw,
//! Stam and Jensen, 2001), makes the velocity divergence-free by solving the pressure Poisson
//! equation with Jacobi iterations, and carries everything along the velocity with
//! semi-Lagrangian advection (trace each cell's centre back through the velocity and sample the
//! old field there, trilinearly). Fire burns fuel: where the gas is hot enough, fuel turns into
//! heat and smoke at a rate, and the flame is where it burns. Smoke and heat fade with time.
//!
//! A source may blow (its cells' gas is set moving at the emit velocity each step, as a nozzle
//! would), the domain may sit off-centre around it, and its four sides may be open, so that a
//! sideways jet has room ahead of it and leaves the box instead of turning at a wall.
//!
//! The cache holds, for every cell, `(smoke, heat, flame)` as one point; the scene shows cells
//! above a threshold. The grid is capped at [`MAX_CELLS`] before anything is allocated, and every
//! pass is a fixed loop over the cells, so a bake repeats bit for bit.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::forces::ForceSet;
use crate::{SimError, Solver, StepContext, VolumeDetail};

/// Most cells one gas grid holds.
pub const MAX_CELLS: usize = 2_000_000;
/// Most cells along one side.
pub const MAX_SIDE: u32 = 256;
/// Most cells a [`Plume`] holds, and along one side: only the GPU solver runs one.
pub const MAX_PLUME_CELLS: usize = 32_000_000;
pub const MAX_PLUME_SIDE: u32 = 512;

/// How a cache's heat is read as a temperature when it renders: a cell with no heat is at
/// `COLD_K` kelvin and one with full heat is `HOT_RISE_K` above that. Solvers that work in
/// kelvin write their heat on this scale.
pub const COLD_K: f32 = 600.0;
pub const HOT_RISE_K: f32 = 1800.0;

/// Which solver a smoke or fire is baked with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GasEngine {
    /// The solver in this module, on the CPU. Projects from before the GPU solver load as this.
    #[default]
    Classic,
    /// The GPU gas solver (finer detail and a real combustion model; needs a graphics adapter).
    /// The settings below keep their meaning: each scales the GPU solver's physical default by
    /// its ratio to the classic default.
    Gpu,
}

/// Smoke at the size of the world, for the GPU solver: a burning depot or an eruption rather than
/// a candle. Everything is in physical units and replaces the unitless settings of the same name;
/// the source gives off gas where its (closed) mesh is, not from the box around it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plume {
    /// The box the gas lives in: its low and high corners in the world, metres.
    pub low: [f32; 3],
    pub high: [f32; 3],
    /// Smoke added per second inside the source.
    pub smoke: f32,
    /// The temperature the source holds its gas at, kelvin.
    pub temperature: f32,
    /// The velocity the source gives the gas (m/s) and how fast the gas takes it (1/s).
    pub velocity: [f32; 3],
    pub push: f32,
    /// Gas made inside the source, in volumes per second: how hard a blast swells.
    pub expansion: f32,
    /// How much the source flickers in space and time, 0 to 1.
    pub flicker: f32,
    /// Seconds the source runs (0: all the time).
    pub emit_seconds: f32,
    /// Share of the physical lift of hot gas, and how hard smoke weighs it down (m/s² per unit).
    pub buoyancy: f32,
    pub weight: f32,
    /// Swirl put back each step (vorticity confinement).
    pub vorticity: f32,
    /// Turbulence in the smoke: acceleration (m/s²), largest eddies (m), rate of change (1/s).
    pub turbulence: f32,
    pub turbulence_size: f32,
    pub turbulence_rate: f32,
    /// Sizes of eddy, each half the last, and the strength of each against the one before it.
    pub turbulence_octaves: u32,
    pub turbulence_gain: f32,
    /// Shares of the smoke and of the heat lost per second.
    pub smoke_fade: f32,
    pub cooling: f32,
    /// Wind (m/s) and how fast the gas takes it up (1/s).
    pub wind: [f32; 3],
    pub wind_drag: f32,
    /// How fast clean air comes to rest (1/s).
    pub still_air: f32,
    /// The point the gas is thrown from: it leaves the source straight away from here, as fast as
    /// `velocity` says, so a source of several pieces is a fan of jets (inside one solid piece the
    /// gas, which is incompressible, does not spread). `None` throws it all along `velocity`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thrown_from: Option<[f32; 3]>,
    /// Fuel and how it burns; `None` for smoke without fire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fire: Option<PlumeFire>,
    /// Cache the gas's velocity beside it, which a render with an open shutter needs to blur the
    /// gas along its motion (the cache takes twice the room).
    pub keep_motion: bool,
}

/// How the fuel of a [`Plume`] burns, in kelvin and seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlumeFire {
    /// Fuel added per second inside the source; a cell holds at most one unit.
    pub fuel: f32,
    /// The temperature fuel starts to burn at, kelvin (the source's temperature is its pilot).
    pub ignition: f32,
    /// Fuel burnt per second where it burns: lower carries the flame further from its source.
    pub burn_rate: f32,
    /// The temperature rise from burning one unit of fuel, and the hottest the flame gets, kelvin.
    pub heat: f32,
    pub hottest: f32,
    /// Heat lost as radiation, kelvin per second at the hottest.
    pub radiation: f32,
    /// Volumes of gas made per unit of fuel burnt: the outward push of the flame.
    pub expansion: f32,
    /// Smoke left per unit of fuel burnt.
    pub soot: f32,
    /// How much hot soot glows, and how much gas glows where it burns. Soot is carried by the gas,
    /// so its glow has the gas's fine folds; the burning gas alone glows more evenly.
    pub soot_glow: f32,
    pub burn_glow: f32,
}

impl Default for PlumeFire {
    fn default() -> Self {
        PlumeFire {
            fuel: 20.0,
            ignition: 700.0,
            burn_rate: 3.0,
            heat: 1750.0,
            hottest: 2100.0,
            radiation: 5200.0,
            expansion: 1.6,
            soot: 0.8,
            soot_glow: 0.8,
            burn_glow: 0.2,
        }
    }
}

impl PlumeFire {
    pub fn sanitize(&mut self) {
        let d = PlumeFire::default();
        self.fuel = fin(self.fuel, 0.0, 1000.0, d.fuel);
        self.ignition = fin(self.ignition, 300.0, 3000.0, d.ignition);
        self.burn_rate = fin(self.burn_rate, 0.0, 200.0, d.burn_rate);
        self.heat = fin(self.heat, 0.0, 10_000.0, d.heat);
        self.hottest = fin(self.hottest, 400.0, 6000.0, d.hottest);
        self.radiation = fin(self.radiation, 0.0, 1e6, d.radiation);
        self.expansion = fin(self.expansion, 0.0, 50.0, d.expansion);
        self.soot = fin(self.soot, 0.0, 50.0, d.soot);
        self.soot_glow = fin(self.soot_glow, 0.0, 10.0, d.soot_glow);
        self.burn_glow = fin(self.burn_glow, 0.0, 1.0, d.burn_glow);
    }
}

impl Default for Plume {
    fn default() -> Self {
        Plume {
            low: [-20.0, 0.0, -20.0],
            high: [20.0, 60.0, 20.0],
            smoke: 4.0,
            temperature: 700.0,
            velocity: [0.0, 8.0, 0.0],
            push: 2.0,
            expansion: 0.0,
            flicker: 0.5,
            emit_seconds: 0.0,
            buoyancy: 1.0,
            weight: 0.4,
            vorticity: 0.3,
            turbulence: 3.0,
            turbulence_size: 5.0,
            turbulence_rate: 0.5,
            turbulence_octaves: 4,
            turbulence_gain: 0.8,
            smoke_fade: 0.0,
            cooling: 0.1,
            wind: [0.0; 3],
            wind_drag: 0.0,
            still_air: 0.1,
            thrown_from: None,
            fire: None,
            keep_motion: false,
        }
    }
}

impl Plume {
    pub fn sanitize(&mut self) {
        let d = Plume::default();
        let fin3 = |v: [f32; 3], most: f32, d: [f32; 3]| if v.iter().all(|x| x.is_finite()) { v.map(|x| x.clamp(-most, most)) } else { d };
        let (low, high) = (fin3(self.low, 1e5, d.low), fin3(self.high, 1e5, d.high));
        for a in 0..3 {
            self.low[a] = low[a].min(high[a]);
            self.high[a] = low[a].max(high[a]).max(self.low[a] + 1e-2);
        }
        self.smoke = fin(self.smoke, 0.0, 1000.0, d.smoke);
        self.temperature = fin(self.temperature, 0.0, 5000.0, d.temperature);
        self.velocity = fin3(self.velocity, 200.0, d.velocity);
        self.push = fin(self.push, 0.0, 100.0, d.push);
        self.expansion = fin(self.expansion, 0.0, 100.0, d.expansion);
        self.flicker = fin(self.flicker, 0.0, 1.0, d.flicker);
        self.emit_seconds = fin(self.emit_seconds, 0.0, 1e6, d.emit_seconds);
        self.buoyancy = fin(self.buoyancy, -100.0, 100.0, d.buoyancy);
        self.weight = fin(self.weight, -1000.0, 1000.0, d.weight);
        self.vorticity = fin(self.vorticity, 0.0, 20.0, d.vorticity);
        self.turbulence = fin(self.turbulence, 0.0, 1000.0, d.turbulence);
        self.turbulence_size = fin(self.turbulence_size, 1e-3, 1000.0, d.turbulence_size);
        self.turbulence_rate = fin(self.turbulence_rate, 0.0, 100.0, d.turbulence_rate);
        self.turbulence_octaves = self.turbulence_octaves.min(8);
        self.turbulence_gain = fin(self.turbulence_gain, 0.0, 2.0, d.turbulence_gain);
        self.smoke_fade = fin(self.smoke_fade, 0.0, 100.0, d.smoke_fade);
        self.cooling = fin(self.cooling, 0.0, 100.0, d.cooling);
        self.wind = fin3(self.wind, 200.0, d.wind);
        self.wind_drag = fin(self.wind_drag, 0.0, 100.0, d.wind_drag);
        self.still_air = fin(self.still_air, 0.0, 100.0, d.still_air);
        if self.thrown_from.is_some_and(|p| p.iter().any(|v| !v.is_finite())) {
            self.thrown_from = None;
        }
        if let Some(f) = &mut self.fire {
            f.sanitize();
        }
    }
}

/// The settings of one smoke or fire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SmokeSettings {
    /// The solver that bakes it.
    #[serde(default)]
    pub engine: GasEngine,
    /// Cells along the longest side of the domain.
    pub resolution: u32,
    /// The domain: this many times the source's size, sitting on it.
    pub domain_scale: f32,
    /// Smoke added per second where the source is.
    pub smoke_rate: f32,
    /// Heat added per second where the source is.
    pub heat_rate: f32,
    /// Fuel added per second where the source is (0: smoke only, no fire).
    pub fuel_rate: f32,
    /// How hard heat lifts the gas, m/s² per unit of heat.
    pub buoyancy: f32,
    /// How hard smoke weighs the gas down, m/s² per unit of smoke.
    pub weight: f32,
    /// Swirl put back each step.
    pub vorticity: f32,
    /// Share of the smoke lost per second.
    pub smoke_fade: f32,
    /// Share of the heat lost per second.
    pub cooling: f32,
    /// Fuel burnt per second where it burns.
    pub burn_rate: f32,
    /// Heat above which fuel burns.
    pub ignition: f32,
    /// Pressure iterations per step (more is less compressible and slower).
    pub iterations: u32,
    /// How thick the smoke renders: light scattered per metre at one unit of smoke.
    #[serde(default = "default_render_density")]
    pub render_density: f32,
    /// How bright the flame renders: light given off per metre at one unit of flame.
    #[serde(default = "default_glow")]
    pub glow: f32,
    /// The flame lights the scene around it: its glow is sampled as a light, not only met by
    /// chance. Off in files from before it existed, whose renders stay as they were.
    #[serde(default)]
    pub lights: bool,
    /// Velocity the source gives the gas, m/s in the world (zero: the gas leaves it only by its
    /// own lift). A nozzle pointing sideways with a fast speed makes a jet, like a flamethrower's.
    #[serde(default)]
    pub emit_velocity: [f32; 3],
    /// Where the domain sits around the source, as a share of its size along each axis (zero:
    /// centred across and resting on the source). A jet wants its room ahead of the nozzle.
    #[serde(default)]
    pub domain_offset: [f32; 3],
    /// Let gas leave through the domain's four sides instead of turning at closed walls.
    #[serde(default)]
    pub open_sides: bool,
    /// The share of light the smoke scatters, by channel (white: pale grey smoke; dark: sooty
    /// smoke that swallows light; tinted: coloured smoke). It renders as dense either way.
    #[serde(default = "default_smoke_color")]
    pub smoke_color: [f32; 3],
    /// Which way the smoke scatters light, -1 (back) to 1 (on, as fine smoke does with sunlight
    /// behind it); 0 is every way alike.
    #[serde(default = "default_smoke_anisotropy")]
    pub anisotropy: f32,
    /// Light white smoke still absorbs, as a share of what it scatters: 0.15 greys thick smoke; 0
    /// leaves the darkening to its colour alone, as in a bright cloud.
    #[serde(default = "default_smoke_absorption", skip_serializing_if = "is_default_absorption")]
    pub smoke_absorption: f32,
    /// Folds finer than the grid's cells, carved in while it renders. They stay in place in the
    /// grid while the smoke moves through them, so they suit a still, or slow smoke.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<VolumeDetail>,
    /// Physical settings for smoke at the size of the world (GPU solver only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plume: Option<Box<Plume>>,
    /// Keep the frames from this one on: earlier ones are simulated and not cached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_from: Option<f64>,
}

fn default_render_density() -> f32 {
    20.0
}

fn default_glow() -> f32 {
    1.0
}

fn default_smoke_color() -> [f32; 3] {
    [1.0; 3]
}

fn default_smoke_absorption() -> f32 {
    0.15
}

fn is_default_absorption(v: &f32) -> bool {
    *v == default_smoke_absorption()
}

fn default_smoke_anisotropy() -> f32 {
    DEFAULT_SMOKE_ANISOTROPY
}

/// How much smoke scatters on by default (it was fixed at this before it could be set).
pub const DEFAULT_SMOKE_ANISOTROPY: f32 = 0.2;
/// The furthest the domain moves from its source, as a share of its size: the source stays inside.
pub const MAX_DOMAIN_OFFSET: f32 = 0.45;
/// The fastest a source blows, m/s.
pub const MAX_EMIT_SPEED: f32 = 100.0;

impl Default for SmokeSettings {
    fn default() -> Self {
        SmokeSettings {
            engine: GasEngine::Classic,
            resolution: 48,
            domain_scale: 4.0,
            smoke_rate: 2.0,
            heat_rate: 4.0,
            fuel_rate: 0.0,
            buoyancy: 3.0,
            weight: 0.5,
            vorticity: 2.0,
            smoke_fade: 0.1,
            cooling: 0.5,
            burn_rate: 2.0,
            ignition: 0.4,
            iterations: 24,
            render_density: default_render_density(),
            glow: default_glow(),
            lights: true,
            emit_velocity: [0.0; 3],
            domain_offset: [0.0; 3],
            open_sides: false,
            smoke_color: default_smoke_color(),
            anisotropy: DEFAULT_SMOKE_ANISOTROPY,
            smoke_absorption: default_smoke_absorption(),
            detail: None,
            plume: None,
            keep_from: None,
        }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl SmokeSettings {
    /// Settings for a fire: fuel that burns into heat and smoke.
    pub fn fire() -> SmokeSettings {
        SmokeSettings { smoke_rate: 0.5, heat_rate: 2.0, fuel_rate: 3.0, buoyancy: 5.0, cooling: 1.5, ..SmokeSettings::default() }
    }

    pub fn sanitize(&mut self) {
        let d = SmokeSettings::default();
        self.resolution = self.resolution.clamp(4, if self.plume.is_some() { MAX_PLUME_SIDE } else { MAX_SIDE });
        self.domain_scale = fin(self.domain_scale, 1.0, 100.0, d.domain_scale);
        self.smoke_rate = fin(self.smoke_rate, 0.0, 100.0, d.smoke_rate);
        self.heat_rate = fin(self.heat_rate, 0.0, 100.0, d.heat_rate);
        self.fuel_rate = fin(self.fuel_rate, 0.0, 100.0, 0.0);
        self.buoyancy = fin(self.buoyancy, -1000.0, 1000.0, d.buoyancy);
        self.weight = fin(self.weight, -1000.0, 1000.0, d.weight);
        self.vorticity = fin(self.vorticity, 0.0, 100.0, d.vorticity);
        self.smoke_fade = fin(self.smoke_fade, 0.0, 100.0, d.smoke_fade);
        self.cooling = fin(self.cooling, 0.0, 100.0, d.cooling);
        self.burn_rate = fin(self.burn_rate, 0.0, 100.0, d.burn_rate);
        self.ignition = fin(self.ignition, 0.0, 100.0, d.ignition);
        self.iterations = self.iterations.clamp(1, 200);
        self.render_density = fin(self.render_density, 0.0, 10_000.0, d.render_density);
        self.glow = fin(self.glow, 0.0, 10_000.0, d.glow);
        for v in &mut self.emit_velocity {
            *v = fin(*v, -MAX_EMIT_SPEED, MAX_EMIT_SPEED, 0.0);
        }
        for v in &mut self.domain_offset {
            *v = fin(*v, -MAX_DOMAIN_OFFSET, MAX_DOMAIN_OFFSET, 0.0);
        }
        for v in &mut self.smoke_color {
            *v = fin(*v, 0.0, 1.0, 1.0);
        }
        self.anisotropy = fin(self.anisotropy, -0.95, 0.95, DEFAULT_SMOKE_ANISOTROPY);
        self.smoke_absorption = fin(self.smoke_absorption, 0.0, 10.0, default_smoke_absorption());
        self.detail = self.detail.map(VolumeDetail::sanitized);
        if let Some(p) = &mut self.plume {
            p.sanitize();
        }
        self.keep_from = self.keep_from.filter(|f| f.is_finite());
    }

    /// How far the domain moves from where [`Grid::around`] puts it, for a source within
    /// `lo..hi`: the domain offset times the domain's size.
    pub fn domain_shift(&self, lo: Vec3, hi: Vec3) -> Vec3 {
        let extent = (hi - lo).max(Vec3::splat(1e-3)) * self.domain_scale;
        let shift = extent * Vec3::from(self.domain_offset);
        if shift.is_finite() { shift } else { Vec3::ZERO }
    }

    /// Where a domain spanning `span` from `origin` must start so that the source's box `lo..hi`
    /// stays inside it, however far its offset moved it.
    pub fn keep_source_inside(origin: Vec3, span: Vec3, lo: Vec3, hi: Vec3) -> Vec3 {
        origin.min(lo).max(hi - span)
    }

    /// The source's velocity, if it blows.
    pub fn jet(&self) -> Option<Vec3> {
        let v = Vec3::from(self.emit_velocity);
        (v.is_finite() && v != Vec3::ZERO).then_some(v)
    }
}

/// The grid a smoke runs on: its box in the world and its cells.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub origin: Vec3,
    pub cell: f32,
    pub size: [usize; 3],
}

impl Grid {
    /// The grid for a source with bounds `lo..hi`: `scale` times its size, sitting on the source
    /// with most of the room above it, `resolution` cells along its longest side.
    pub fn around(lo: Vec3, hi: Vec3, scale: f32, resolution: u32) -> Result<Grid, SimError> {
        if !lo.is_finite() || !hi.is_finite() {
            return Err(SimError::Invalid("the smoke's source has a point that is not a finite position".into()));
        }
        let extent = (hi - lo).max(Vec3::splat(1e-3)) * scale;
        let cell = extent.max_element() / resolution.max(1) as f32;
        if !cell.is_finite() || cell <= 0.0 {
            return Err(SimError::Invalid("the smoke's source has no size".into()));
        }
        let n = (extent / cell).ceil().max(Vec3::splat(2.0));
        let cells = f64::from(n.x) * f64::from(n.y) * f64::from(n.z);
        if cells > MAX_CELLS as f64 {
            return Err(SimError::Invalid(format!("the smoke grid would have {cells:.0} cells; the most is {MAX_CELLS}: lower the resolution")));
        }
        let size = [n.x as usize, n.y as usize, n.z as usize];
        let span = Vec3::new(size[0] as f32, size[1] as f32, size[2] as f32) * cell;
        // Centred on the source across, starting a little below it.
        let below = (hi.y - lo.y).max(cell);
        let origin = Vec3::new((lo.x + hi.x) * 0.5 - span.x * 0.5, lo.y - below, (lo.z + hi.z) * 0.5 - span.z * 0.5);
        Ok(Grid { origin, cell, size })
    }

    pub fn cells(&self) -> usize {
        self.size[0] * self.size[1] * self.size[2]
    }

    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.size[1] + j) * self.size[0] + i
    }

    /// The centre of cell `(i, j, k)` in the world.
    pub fn centre(&self, i: usize, j: usize, k: usize) -> Vec3 {
        self.origin + (Vec3::new(i as f32, j as f32, k as f32) + Vec3::splat(0.5)) * self.cell
    }

    /// Cell coordinates of world point `p`, as fractions (cell centres are whole numbers).
    fn coords(&self, p: Vec3) -> Vec3 {
        (p - self.origin) / self.cell - Vec3::splat(0.5)
    }
}

/// Trilinear sample of `f` at fractional cell coordinates `c` (clamped to the grid).
fn sample(g: &Grid, f: &[f32], c: Vec3) -> f32 {
    let max = Vec3::new(g.size[0] as f32 - 1.0, g.size[1] as f32 - 1.0, g.size[2] as f32 - 1.0);
    let c = if c.is_finite() { c.clamp(Vec3::ZERO, max) } else { Vec3::ZERO };
    let (i0, j0, k0) = (c.x.floor() as usize, c.y.floor() as usize, c.z.floor() as usize);
    let (i1, j1, k1) = ((i0 + 1).min(g.size[0] - 1), (j0 + 1).min(g.size[1] - 1), (k0 + 1).min(g.size[2] - 1));
    let (tx, ty, tz) = (c.x - i0 as f32, c.y - j0 as f32, c.z - k0 as f32);
    let at = |i, j, k| f[g.index(i, j, k)];
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(l(at(i0, j0, k0), at(i1, j0, k0), tx), l(at(i0, j1, k0), at(i1, j1, k0), tx), ty),
        l(l(at(i0, j0, k1), at(i1, j0, k1), tx), l(at(i0, j1, k1), at(i1, j1, k1), tx), ty),
        tz,
    )
}

/// The smoke to simulate.
pub struct SmokeDesc {
    pub settings: SmokeSettings,
    /// The source mesh's points in world space at the start (its bounds place the grid; the
    /// cells within its box emit).
    pub positions: Vec<Vec3>,
}

/// A smoke ready to bake: it writes one point per cell, `(smoke, heat, flame)`.
pub struct SmokeSolver {
    settings: SmokeSettings,
    grid: Grid,
    /// Cells inside the source's box.
    source: Vec<u32>,
    smoke: Vec<f32>,
    heat: Vec<f32>,
    fuel: Vec<f32>,
    flame: Vec<f32>,
    vel: [Vec<f32>; 3],
    scratch: Vec<f32>,
    pressure: Vec<f32>,
    divergence: Vec<f32>,
    frame: usize,
    time: f32,
    seed: u32,
    forces: ForceSet,
}

impl SmokeSolver {
    pub fn new(mut desc: SmokeDesc) -> Result<SmokeSolver, SimError> {
        desc.settings.sanitize();
        if desc.positions.is_empty() {
            return Err(SimError::Invalid("smoke needs a source with points".into()));
        }
        let (lo, hi) = desc.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let shift = desc.settings.domain_shift(lo, hi);
        let mut grid = Grid::around(lo + shift, hi + shift, desc.settings.domain_scale, desc.settings.resolution)?;
        let span = Vec3::new(grid.size[0] as f32, grid.size[1] as f32, grid.size[2] as f32) * grid.cell;
        grid.origin = SmokeSettings::keep_source_inside(grid.origin, span, lo, hi);
        let n = grid.cells();
        let mut source = Vec::new();
        let pad = Vec3::splat(grid.cell * 0.5);
        for k in 0..grid.size[2] {
            for j in 0..grid.size[1] {
                for i in 0..grid.size[0] {
                    let c = grid.centre(i, j, k);
                    if c.cmpge(lo - pad).all() && c.cmple(hi + pad).all() {
                        source.push(grid.index(i, j, k) as u32);
                    }
                }
            }
        }
        Ok(SmokeSolver {
            settings: desc.settings,
            grid,
            source,
            smoke: vec![0.0; n],
            heat: vec![0.0; n],
            fuel: vec![0.0; n],
            flame: vec![0.0; n],
            vel: [vec![0.0; n], vec![0.0; n], vec![0.0; n]],
            scratch: vec![0.0; n],
            pressure: vec![0.0; n],
            divergence: vec![0.0; n],
            frame: 0,
            time: 0.0,
            seed: 0,
            forces: ForceSet::default(),
        })
    }

    pub fn grid(&self) -> Grid {
        self.grid
    }

    /// Let the scene's force objects push the gas.
    pub fn set_forces(&mut self, mut forces: ForceSet) {
        forces.tracks.truncate(crate::forces::MAX_FORCES);
        self.forces = forces;
    }

    /// The total smoke in the grid (for tests).
    pub fn total_smoke(&self) -> f32 {
        self.smoke.iter().sum()
    }

    /// The largest divergence measured before the last projection (for tests).
    pub fn max_divergence(&self) -> f32 {
        self.divergence.iter().fold(0.0f32, |m, d| m.max(d.abs()))
    }

    fn velocity_at(&self, p: Vec3) -> Vec3 {
        let c = self.grid.coords(p);
        Vec3::new(sample(&self.grid, &self.vel[0], c), sample(&self.grid, &self.vel[1], c), sample(&self.grid, &self.vel[2], c))
    }

    /// Carry field `which` (smoke, heat, fuel, then the three velocity components) along the
    /// velocity for `dt` (semi-Lagrangian).
    fn advect(&mut self, which: usize, dt: f32) {
        let g = self.grid;
        let mut out = std::mem::take(&mut self.scratch);
        {
            let f: &[f32] = match which {
                0 => &self.smoke,
                1 => &self.heat,
                2 => &self.fuel,
                k => &self.vel[(k - 3).min(2)],
            };
            for k in 0..g.size[2] {
                for j in 0..g.size[1] {
                    for i in 0..g.size[0] {
                        let c = g.centre(i, j, k);
                        let back = c - self.velocity_at(c) * dt;
                        out[g.index(i, j, k)] = sample(&g, f, g.coords(back));
                    }
                }
            }
        }
        let f: &mut Vec<f32> = match which {
            0 => &mut self.smoke,
            1 => &mut self.heat,
            2 => &mut self.fuel,
            k => &mut self.vel[(k - 3).min(2)],
        };
        std::mem::swap(f, &mut out);
        self.scratch = out;
    }

    /// Make the velocity divergence-free (Jacobi on the pressure Poisson equation), with a closed
    /// floor, an open top and the four sides closed or, with open sides, open like the top.
    fn project(&mut self) {
        let g = self.grid;
        let (nx, ny, nz) = (g.size[0], g.size[1], g.size[2]);
        let h = g.cell;
        let open = self.settings.open_sides;
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let v = |c: usize, i: usize, j: usize, k: usize| self.vel[c][g.index(i, j, k)];
                    // Past a closed wall nothing moves; past an open side the gas keeps its speed.
                    let wall = |c: usize| if open { v(c, i, j, k) } else { 0.0 };
                    let dx = if i + 1 < nx { v(0, i + 1, j, k) } else { wall(0) } - if i > 0 { v(0, i - 1, j, k) } else { wall(0) };
                    let dy = if j + 1 < ny { v(1, i, j + 1, k) } else { v(1, i, j, k) } - if j > 0 { v(1, i, j - 1, k) } else { 0.0 };
                    let dz = if k + 1 < nz { v(2, i, j, k + 1) } else { wall(2) } - if k > 0 { v(2, i, j, k - 1) } else { wall(2) };
                    self.divergence[g.index(i, j, k)] = (dx + dy + dz) / (2.0 * h);
                }
            }
        }
        self.pressure.iter_mut().for_each(|p| *p = 0.0);
        let mut next = std::mem::take(&mut self.scratch);
        for _ in 0..self.settings.iterations {
            for k in 0..nz {
                for j in 0..ny {
                    for i in 0..nx {
                        let p = |a: usize, b: usize, c: usize| self.pressure[g.index(a, b, c)];
                        let here = p(i, j, k);
                        // Closed sides mirror the pressure; the open top (and open sides) hold it
                        // at zero.
                        let side = if open { 0.0 } else { here };
                        let sum = if i > 0 { p(i - 1, j, k) } else { side }
                            + if i + 1 < nx { p(i + 1, j, k) } else { side }
                            + if j > 0 { p(i, j - 1, k) } else { here }
                            + if j + 1 < ny { p(i, j + 1, k) } else { 0.0 }
                            + if k > 0 { p(i, j, k - 1) } else { side }
                            + if k + 1 < nz { p(i, j, k + 1) } else { side };
                        next[g.index(i, j, k)] = (sum - self.divergence[g.index(i, j, k)] * h * h) / 6.0;
                    }
                }
            }
            std::mem::swap(&mut self.pressure, &mut next);
        }
        self.scratch = next;
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = |a: usize, b: usize, c: usize| self.pressure[g.index(a, b, c)];
                    let here = p(i, j, k);
                    let side = if open { 0.0 } else { here };
                    let gx = (if i + 1 < nx { p(i + 1, j, k) } else { side }) - (if i > 0 { p(i - 1, j, k) } else { side });
                    let gy = (if j + 1 < ny { p(i, j + 1, k) } else { 0.0 }) - (if j > 0 { p(i, j - 1, k) } else { here });
                    let gz = (if k + 1 < nz { p(i, j, k + 1) } else { side }) - (if k > 0 { p(i, j, k - 1) } else { side });
                    let idx = g.index(i, j, k);
                    self.vel[0][idx] -= gx / (2.0 * h);
                    self.vel[1][idx] -= gy / (2.0 * h);
                    self.vel[2][idx] -= gz / (2.0 * h);
                    // Closed walls: nothing flows through the sides or the floor.
                    if !open && (i == 0 || i + 1 == nx) {
                        self.vel[0][idx] = 0.0;
                    }
                    if j == 0 {
                        self.vel[1][idx] = self.vel[1][idx].max(0.0);
                    }
                    if !open && (k == 0 || k + 1 == nz) {
                        self.vel[2][idx] = 0.0;
                    }
                }
            }
        }
    }

    /// A blowing source sets its cells' gas moving at its speed.
    fn blow(&mut self) {
        let Some(jet) = self.settings.jet() else { return };
        for c in &self.source {
            let c = *c as usize;
            self.vel[0][c] = jet.x;
            self.vel[1][c] = jet.y;
            self.vel[2][c] = jet.z;
        }
    }

    /// Vorticity confinement: push along the gradient of the swirl's strength, across the swirl.
    fn confine(&mut self, dt: f32) {
        let eps = self.settings.vorticity;
        if eps <= 0.0 {
            return;
        }
        let g = self.grid;
        let (nx, ny, nz) = (g.size[0], g.size[1], g.size[2]);
        let h = g.cell;
        let mut curl = std::mem::take(&mut self.scratch);
        let mut strength = vec![Vec3::ZERO; g.cells()];
        curl.iter_mut().for_each(|c| *c = 0.0);
        for k in 1..nz.saturating_sub(1) {
            for j in 1..ny.saturating_sub(1) {
                for i in 1..nx.saturating_sub(1) {
                    let v = |c: usize, i: usize, j: usize, k: usize| self.vel[c][g.index(i, j, k)];
                    let w = Vec3::new(
                        (v(2, i, j + 1, k) - v(2, i, j - 1, k)) - (v(1, i, j, k + 1) - v(1, i, j, k - 1)),
                        (v(0, i, j, k + 1) - v(0, i, j, k - 1)) - (v(2, i + 1, j, k) - v(2, i - 1, j, k)),
                        (v(1, i + 1, j, k) - v(1, i - 1, j, k)) - (v(0, i, j + 1, k) - v(0, i, j - 1, k)),
                    ) / (2.0 * h);
                    let idx = g.index(i, j, k);
                    strength[idx] = w;
                    curl[idx] = w.length();
                }
            }
        }
        for k in 1..nz.saturating_sub(1) {
            for j in 1..ny.saturating_sub(1) {
                for i in 1..nx.saturating_sub(1) {
                    let m = |a: usize, b: usize, c: usize| curl[g.index(a, b, c)];
                    let grad = Vec3::new(m(i + 1, j, k) - m(i - 1, j, k), m(i, j + 1, k) - m(i, j - 1, k), m(i, j, k + 1) - m(i, j, k - 1));
                    let Some(n) = grad.try_normalize() else { continue };
                    let idx = g.index(i, j, k);
                    let f = n.cross(strength[idx]) * (eps * h);
                    if f.is_finite() {
                        self.vel[0][idx] += f.x * dt;
                        self.vel[1][idx] += f.y * dt;
                        self.vel[2][idx] += f.z * dt;
                    }
                }
            }
        }
        self.scratch = curl;
    }
}

impl Solver for SmokeSolver {
    fn keep_from(&self) -> Option<f64> {
        self.settings.keep_from
    }

    fn point_count(&self) -> usize {
        self.grid.cells()
    }

    fn reset(&mut self, seed: u64) {
        for f in [&mut self.smoke, &mut self.heat, &mut self.fuel, &mut self.flame, &mut self.pressure, &mut self.divergence] {
            f.iter_mut().for_each(|x| *x = 0.0);
        }
        for v in &mut self.vel {
            v.iter_mut().for_each(|x| *x = 0.0);
        }
        self.frame = 0;
        self.time = 0.0;
        self.seed = (seed ^ (seed >> 32)) as u32;
    }

    fn begin_frame(&mut self, _frame: f64) {
        self.frame += 1;
    }

    fn step(&mut self, ctx: &StepContext) {
        let dt = ctx.dt;
        self.time += dt;
        let s = self.settings.clone();
        // The source adds smoke, heat and fuel.
        for c in &self.source {
            let c = *c as usize;
            self.smoke[c] = (self.smoke[c] + s.smoke_rate * dt).min(10.0);
            self.heat[c] = (self.heat[c] + s.heat_rate * dt).min(10.0);
            self.fuel[c] = (self.fuel[c] + s.fuel_rate * dt).min(10.0);
        }
        self.blow();
        // Burning: hot fuel turns into heat and smoke; the flame is what burns this step.
        for c in 0..self.fuel.len() {
            let burn = if self.heat[c] > s.ignition { (s.burn_rate * dt).min(self.fuel[c]) } else { 0.0 };
            self.fuel[c] -= burn;
            self.heat[c] = (self.heat[c] + burn * 1.5).min(10.0);
            self.smoke[c] = (self.smoke[c] + burn * 0.3).min(10.0);
            self.flame[c] = (burn / (s.burn_rate * dt).max(1e-9)).clamp(0.0, 1.0);
        }
        // Buoyancy, weight and force objects.
        let forces = self.forces.at(self.frame.saturating_sub(1), ctx.alpha());
        let g = self.grid;
        for k in 0..g.size[2] {
            for j in 0..g.size[1] {
                for i in 0..g.size[0] {
                    let idx = g.index(i, j, k);
                    let mut a = Vec3::Y * (s.buoyancy * self.heat[idx] - s.weight * self.smoke[idx]);
                    if !forces.is_empty() {
                        let v = Vec3::new(self.vel[0][idx], self.vel[1][idx], self.vel[2][idx]);
                        a += ForceSet::sum(&forces, g.centre(i, j, k), v, self.time, self.seed);
                    }
                    self.vel[0][idx] += a.x * dt;
                    self.vel[1][idx] += a.y * dt;
                    self.vel[2][idx] += a.z * dt;
                }
            }
        }
        self.confine(dt);
        self.project();
        // Again after the pressure solve, so the gas leaves the nozzle at full speed.
        self.blow();
        for which in 0..6 {
            self.advect(which, dt);
        }
        self.project();
        let (fade, cool) = ((-s.smoke_fade * dt).exp(), (-s.cooling * dt).exp());
        for c in 0..self.smoke.len() {
            self.smoke[c] = if self.smoke[c].is_finite() { (self.smoke[c] * fade).max(0.0) } else { 0.0 };
            self.heat[c] = if self.heat[c].is_finite() { (self.heat[c] * cool).max(0.0) } else { 0.0 };
            if !self.fuel[c].is_finite() {
                self.fuel[c] = 0.0;
            }
        }
        for v in &mut self.vel {
            for x in v.iter_mut() {
                *x = if x.is_finite() { x.clamp(-100.0, 100.0) } else { 0.0 };
            }
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        out.clear();
        out.extend((0..self.smoke.len()).map(|c| Vec3::new(self.smoke[c], self.heat[c], self.flame[c])));
    }
}
