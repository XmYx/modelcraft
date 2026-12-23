//! A gas solver for smoke, on the GPU, with no scene, file or UI dependency.
//!
//! The gas is incompressible air carrying smoke, heat and (for a reaction stage such as fire)
//! fuel on a staggered grid. One step:
//!
//! 1. sources add smoke, heat, fuel and a push;
//! 2. the reaction stage, if any, burns ([`Stage`]; the `openfire` crate supplies one);
//! 3. the velocity is carried along itself with the corrected semi-Lagrangian scheme of Selle
//!    et al. (2008), then lifted by heat, weighed down by smoke, stirred by turbulence
//!    (curl noise, Bridson et al. 2007) and vorticity confinement (Fedkiw et al. 2001), and
//!    made divergence-free by a multigrid pressure solve ([`opengrid::poisson_gpu`]);
//! 4. with [`GasSettings::reflection`] the step is the advection-reflection scheme of Zehnder,
//!    Narain and Thomaszewski (2018): two half steps with the velocity reflected about its
//!    projection in between, which keeps the swirl a single projection per step dissipates;
//! 5. smoke, heat and fuel are carried along the projected velocity, then smoke thins and heat
//!    is lost to the air and as radiation.
//!
//! Lengths are metres, time is seconds, temperatures are kelvin. The grid has a one-cell ghost
//! border ([`opengrid::Dims`]): [`Domain`] and [`GasFrame`] speak of the interior only.
//!
//! Everything is bounded: the grid by [`opengrid::MAX_CELLS`] and [`MAX_INTERIOR_CELLS`],
//! emitters by [`MAX_EMITTERS`], every setting by [`GasSettings::sanitize`]. A value that is
//! not a number is put back to rest by the kernels. Without a GPU, [`GasSolver::new`] is not
//! reached: [`opengrid::gpu::Gpu::new`] returns `None` and the caller keeps its CPU solver.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod shader;
mod solver;
mod source;

use glam::Vec3;
use opengrid::gpu::GpuError;
use opengrid::{Dims, GridError, OpenSides};
use serde::{Deserialize, Serialize};

pub use opengrid;
pub use shader::compose_stage;
pub use solver::{Field, GasSolver, GasState, Stage};
pub use source::{Emitter, Shape, Sources, rasterize};

/// Most interior cells one gas grid holds (the GPU's largest buffer may allow fewer).
pub const MAX_INTERIOR_CELLS: u64 = 40_000_000;
/// Most emitters one gas has.
pub const MAX_EMITTERS: usize = 64;
/// Room temperature, kelvin.
pub const ROOM_K: f32 = 293.15;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GasError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Grid(#[from] GridError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
}

/// Where the gas lives: a box of cubic cells in the world.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Domain {
    /// The low corner of the interior, metres.
    pub origin: Vec3,
    /// The side of a cell, metres.
    pub cell: f32,
    /// The grid, ghost border included.
    pub dims: Dims,
}

impl Domain {
    /// A domain of `interior` cells of side `cell` from `origin`. Each side is rounded up to a
    /// multiple of eight cells so the pressure solver has coarser grids to work on.
    pub fn new(origin: Vec3, cell: f32, interior: [u32; 3]) -> Result<Domain, GasError> {
        if !origin.is_finite() || !cell.is_finite() || cell <= 0.0 {
            return Err(GasError::Invalid("the gas domain needs a finite place and a cell size above zero".into()));
        }
        let rounded = interior.map(|n| n.clamp(8, opengrid::MAX_INTERIOR).next_multiple_of(8).min(opengrid::MAX_INTERIOR));
        let cells = rounded.iter().map(|n| u64::from(*n)).product::<u64>();
        if cells > MAX_INTERIOR_CELLS {
            return Err(GasError::Invalid(format!("the gas grid would have {cells} cells; the most is {MAX_INTERIOR_CELLS}: lower the resolution")));
        }
        Ok(Domain { origin, cell, dims: Dims::with_interior(rounded)? })
    }

    /// The domain for a source with bounds `lo..hi`: `scale` times its size across and four
    /// times that in height, standing on the source with a little room below it, `resolution`
    /// cells along its longest side.
    pub fn around(lo: Vec3, hi: Vec3, scale: f32, resolution: u32) -> Result<Domain, GasError> {
        if !lo.is_finite() || !hi.is_finite() || !scale.is_finite() {
            return Err(GasError::Invalid("the gas's source has a point that is not a finite position".into()));
        }
        let size = (hi - lo).max(Vec3::splat(1e-3));
        let across = size.x.max(size.z) * scale.clamp(1.0, 100.0);
        let extent = Vec3::new(across, (across * 1.6).max(size.y * scale.clamp(1.0, 100.0)), across);
        let resolution = resolution.clamp(8, opengrid::MAX_INTERIOR);
        let cell = extent.max_element() / resolution as f32;
        let interior = [(extent.x / cell).ceil() as u32, (extent.y / cell).ceil() as u32, (extent.z / cell).ceil() as u32];
        let centre = (lo + hi) * 0.5;
        let below = (size.y * 0.5).max(cell * 2.0);
        let mut domain = Domain::new(Vec3::ZERO, cell, interior)?;
        let span = domain.size();
        domain.origin = Vec3::new(centre.x - span.x * 0.5, lo.y - below, centre.z - span.z * 0.5);
        Ok(domain)
    }

    /// Interior cells along each side.
    pub fn interior(&self) -> [u32; 3] {
        self.dims.interior()
    }

    /// The size of the interior, metres.
    pub fn size(&self) -> Vec3 {
        let n = self.interior();
        Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32) * self.cell
    }

    /// The centre of interior cell `(i, j, k)` in the world.
    pub fn centre(&self, i: u32, j: u32, k: u32) -> Vec3 {
        self.origin + (Vec3::new(i as f32, j as f32, k as f32) + Vec3::splat(0.5)) * self.cell
    }
}

/// How the gas behaves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GasSettings {
    /// The temperature of the air, kelvin.
    pub ambient: f32,
    /// Gravity, m/s².
    pub gravity: f32,
    /// How much of the physical lift of hot gas is applied (1: gas at twice the ambient
    /// temperature rises at one gravity).
    pub buoyancy: f32,
    /// How hard smoke weighs the gas down, m/s² per unit of smoke.
    pub weight: f32,
    /// Swirl put back each step (vorticity confinement), 0 for none.
    pub vorticity: f32,
    /// Turbulence where there is smoke or heat: its acceleration (m/s²), the size of its
    /// largest eddies (m) and how fast it changes (1/s).
    pub turbulence: f32,
    pub turbulence_size: f32,
    pub turbulence_rate: f32,
    /// Sizes of eddy, each half the last, and the strength of each against the one before it.
    pub turbulence_octaves: u32,
    pub turbulence_gain: f32,
    /// Share of the smoke lost per second.
    pub smoke_fade: f32,
    /// Share of the heat above ambient lost to the air per second.
    pub cooling: f32,
    /// Heat lost as radiation, kelvin per second at [`GasSettings::hottest`]; it falls with the
    /// fourth power of the temperature, so it matters for flames and not for warm smoke.
    pub radiative_cooling: f32,
    /// The hottest the gas gets, kelvin.
    pub hottest: f32,
    /// How fast the gas in a source warms toward the temperature the source holds, 1/s. A fast
    /// jet leaves its nozzle within milliseconds and needs a high rate to leave it hot.
    pub source_heating: f32,
    /// Wind (m/s) and how fast the gas takes it up (1/s; 0 for no wind).
    pub wind: [f32; 3],
    pub wind_drag: f32,
    /// How fast clean air away from the smoke and the heat comes to rest, as a share of its
    /// speed per second (0: never). The domain is a box cut out of a still room; this stands in
    /// for the still air beyond it, which the open sides alone do not. Not applied with wind.
    pub still_air: f32,
    /// Which sides of the domain are open to the air: `[-x, +x, -y, +y, -z, +z]`.
    pub open: OpenSides,
    /// Correct and limit the advection (sharper smoke for one more pass per field).
    pub sharp_advection: bool,
    /// Two half steps with a reflection in between (keeps swirl; two pressure solves per step).
    pub reflection: bool,
    /// Multigrid cycles per pressure solve.
    pub cycles: u32,
    /// The fastest the gas moves, m/s.
    pub fastest: f32,
}

impl Default for GasSettings {
    fn default() -> Self {
        GasSettings {
            ambient: ROOM_K,
            gravity: 9.81,
            buoyancy: 1.0,
            weight: 0.4,
            vorticity: 0.25,
            turbulence: 0.6,
            turbulence_size: 0.25,
            turbulence_rate: 0.6,
            turbulence_octaves: 2,
            turbulence_gain: 0.5,
            smoke_fade: 0.05,
            cooling: 0.35,
            radiative_cooling: 3000.0,
            hottest: 2200.0,
            source_heating: 20.0,
            wind: [0.0; 3],
            wind_drag: 0.0,
            still_air: 1.5,
            open: [true, true, false, true, true, true],
            sharp_advection: true,
            reflection: true,
            cycles: 2,
            fastest: 120.0,
        }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl GasSettings {
    /// Put every setting in its range; a value that is not a number becomes the default.
    pub fn sanitize(&mut self) {
        let d = GasSettings::default();
        self.ambient = fin(self.ambient, 1.0, 2000.0, d.ambient);
        self.gravity = fin(self.gravity, 0.0, 1000.0, d.gravity);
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
        self.radiative_cooling = fin(self.radiative_cooling, 0.0, 1e6, d.radiative_cooling);
        self.hottest = fin(self.hottest, self.ambient + 1.0, 10_000.0, d.hottest.max(self.ambient + 1.0));
        self.source_heating = fin(self.source_heating, 0.0, 1000.0, d.source_heating);
        for (w, dw) in self.wind.iter_mut().zip(d.wind) {
            *w = fin(*w, -200.0, 200.0, dw);
        }
        self.wind_drag = fin(self.wind_drag, 0.0, 100.0, d.wind_drag);
        self.still_air = fin(self.still_air, 0.0, 100.0, d.still_air);
        if self.open.iter().all(|o| !o) {
            // A sealed box has nowhere for burning gas to expand to, and its pressure is only
            // known up to a constant: the top stays open.
            self.open[3] = true;
        }
        self.cycles = self.cycles.clamp(1, 16);
        self.fastest = fin(self.fastest, 1.0, 1000.0, d.fastest);
    }
}

/// The gas at one moment, over the interior cells (x fastest).
#[derive(Clone, Debug, PartialEq)]
pub struct GasFrame {
    /// Interior cells along each side.
    pub dims: [u32; 3],
    /// Smoke per cell.
    pub smoke: Vec<f32>,
    /// Kelvin per cell.
    pub temperature: Vec<f32>,
    /// How hard each cell burns, 0 to 1 (zero without a reaction stage).
    pub flame: Vec<f32>,
}

impl GasFrame {
    pub fn cells(&self) -> usize {
        self.smoke.len()
    }

    /// The sum of the smoke in the frame.
    pub fn total_smoke(&self) -> f64 {
        self.smoke.iter().map(|s| f64::from(*s)).sum()
    }

    /// The smoke's centre of mass in cells, or `None` for an empty frame.
    pub fn smoke_centre(&self) -> Option<Vec3> {
        let (nx, ny) = (self.dims[0] as usize, self.dims[1] as usize);
        if nx == 0 || ny == 0 {
            return None;
        }
        let (mut sum, mut total) = ([0.0f64; 3], 0.0f64);
        for (c, s) in self.smoke.iter().enumerate() {
            let s = f64::from(*s);
            let (i, j, k) = (c % nx, (c / nx) % ny, c / (nx * ny));
            sum[0] += s * (i as f64 + 0.5);
            sum[1] += s * (j as f64 + 0.5);
            sum[2] += s * (k as f64 + 0.5);
            total += s;
        }
        (total > 0.0).then(|| Vec3::new((sum[0] / total) as f32, (sum[1] / total) as f32, (sum[2] / total) as f32))
    }
}

#[cfg(test)]
mod tests;
