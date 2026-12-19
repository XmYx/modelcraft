//! Smoke and fire on the GPU gas solver (`opensmoke` with the `openfire` reaction), behind the
//! same bake as the classic solver.
//!
//! - [`setup`] turns the smoke settings a scene stores into the gas solver's. The stored
//!   settings are the classic solver's unitless ones, so each is read as a ratio to its classic
//!   default and scales the GPU solver's physical default: a scene that leaves a setting alone
//!   gets the tuned physical value, and doubling a setting doubles its effect on either solver.
//! - [`GasBake`] is the [`Solver`] the bake loop runs. It writes what the classic solver
//!   writes, one `(smoke, heat, flame)` point per cell of a [`Grid`], so the cache, its file
//!   and the renderer do not know which solver made it. Heat is the temperature on the scale
//!   the renderer reads back ([`COLD_K`] at zero), with full heat at the flame's hot end.
//!
//! Without a graphics adapter there is no GPU solver: [`GasBake::new`] says so and the scene's
//! classic solver is one check box away.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_sim::smoke::{COLD_K, Grid, MAX_CELLS, SmokeSettings};
use modelcraft_sim::{SimError, Solver, StepContext};
use openfire::FireSettings;
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::{Domain, Emitter, GasSettings, GasSolver, ROOM_K, Shape, rasterize};

/// What a classic setting is when nobody has touched it: the ratio of a stored setting to this
/// scales the GPU solver's own default.
mod classic {
    pub const BUOYANCY_SMOKE: f32 = 3.0;
    pub const BUOYANCY_FIRE: f32 = 5.0;
    pub const WEIGHT: f32 = 0.5;
    pub const VORTICITY: f32 = 2.0;
    pub const SMOKE_FADE: f32 = 0.1;
    pub const COOLING_SMOKE: f32 = 0.5;
    pub const COOLING_FIRE: f32 = 1.5;
    pub const BURN_RATE: f32 = 2.0;
    pub const ITERATIONS: u32 = 24;
}

/// The gas solver's input for one smoke or fire.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GasSetup {
    pub domain: Domain,
    pub gas: GasSettings,
    /// How the fuel burns; `None` for smoke without fire.
    pub fire: Option<FireSettings>,
    pub emitter: Emitter,
    /// The temperature written as full heat, kelvin.
    pub hot_k: f32,
}

/// How fast a blowing source's gas takes its speed, 1/s.
pub(crate) const JET_PUSH: f32 = 40.0;

fn invalid(m: impl Into<String>) -> SimError {
    SimError::Invalid(m.into())
}

/// The gas solver's input for the settings `s` and a source whose points lie within `lo..hi`.
pub(crate) fn setup(s: &SmokeSettings, lo: Vec3, hi: Vec3) -> Result<GasSetup, SimError> {
    let mut s = s.clone();
    s.sanitize();
    let burns = s.fuel_rate > 0.0;
    let fire = burns.then(|| {
        let d = FireSettings::default();
        // Classic ignition is a share of full heat; here it is a temperature above the room's.
        FireSettings { burn_rate: d.burn_rate * s.burn_rate / classic::BURN_RATE, ignition: ROOM_K + s.ignition * 1000.0, ..d }
    });
    let base = fire.as_ref().map(FireSettings::gas).unwrap_or_default();
    let mut gas = GasSettings {
        buoyancy: base.buoyancy * s.buoyancy / if burns { classic::BUOYANCY_FIRE } else { classic::BUOYANCY_SMOKE },
        weight: base.weight * s.weight / classic::WEIGHT,
        vorticity: base.vorticity * s.vorticity / classic::VORTICITY,
        smoke_fade: base.smoke_fade * s.smoke_fade / classic::SMOKE_FADE,
        cooling: base.cooling * s.cooling / if burns { classic::COOLING_FIRE } else { classic::COOLING_SMOKE },
        cycles: (s.iterations * 2).div_ceil(classic::ITERATIONS),
        ..base
    };
    gas.sanitize();
    let mut domain = Domain::around(lo, hi, s.domain_scale, s.resolution).map_err(|e| invalid(e.to_string()))?;
    // Off-centre by the same share of its size as the classic grid; the source stays inside.
    domain.origin = SmokeSettings::keep_source_inside(domain.origin + domain.size() * Vec3::from(s.domain_offset), domain.size(), lo, hi);
    let cells = domain.interior().iter().map(|n| *n as usize).product::<usize>();
    if cells > MAX_CELLS {
        return Err(invalid(format!("the smoke grid would have {cells} cells; the most is {MAX_CELLS}: lower the resolution")));
    }
    let emitter = Emitter {
        shape: Shape::Box { lo, hi },
        smoke: s.smoke_rate * 2.0,
        fuel: s.fuel_rate * 2.3,
        // A fire's source is its pilot light; smoke leaves its source as warm as its heat rate says.
        temperature: if burns { 1250.0 } else { gas.ambient + 55.0 * s.heat_rate },
        // A blowing source drives the gas to its speed within a few hundredths of a second, so
        // that it leaves as a jet; otherwise the gas drifts up out of it.
        velocity: s.jet().unwrap_or(Vec3::Y * if burns { 0.4 } else { 0.3 }),
        push: if s.jet().is_some() {
            JET_PUSH
        } else if burns {
            3.0
        } else {
            2.0
        },
        flicker: 0.6,
    };
    let hot_k = fire.as_ref().map(|f| f.hottest * 0.8).unwrap_or(1680.0).max(COLD_K + 100.0);
    Ok(GasSetup { domain, gas, fire, emitter, hot_k })
}

/// A smoke or fire ready to bake on the GPU.
pub(crate) struct GasBake {
    solver: GasSolver,
    grid: Grid,
    hot_k: f32,
    /// The first error the GPU reported during the run, if any.
    failed: Option<String>,
}

impl GasBake {
    /// The gas for the settings `s` rising from a source with these points (world space).
    pub fn new(s: &SmokeSettings, positions: &[Vec3]) -> Result<GasBake, SimError> {
        if positions.is_empty() {
            return Err(invalid("smoke needs a source with points"));
        }
        let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let setup = setup(s, lo, hi)?;
        let Some(gpu) = Gpu::new() else {
            return Err(invalid("the GPU solver needs a graphics adapter and this machine has none it can open: switch the GPU solver off to bake on the CPU"));
        };
        let gpu = Arc::new(gpu);
        let made = match &setup.fire {
            Some(fire) => openfire::solver(gpu, setup.domain, setup.gas.clone(), fire),
            None => GasSolver::new(gpu, setup.domain, setup.gas.clone(), None),
        };
        let mut solver = made.map_err(|e| invalid(e.to_string()))?;
        solver.set_sources(&rasterize(&setup.domain, std::slice::from_ref(&setup.emitter))).map_err(|e| invalid(e.to_string()))?;
        let n = setup.domain.interior();
        let grid = Grid { origin: setup.domain.origin, cell: setup.domain.cell, size: [n[0] as usize, n[1] as usize, n[2] as usize] };
        Ok(GasBake { solver, grid, hot_k: setup.hot_k, failed: None })
    }

    /// The grid the cache's points are the cells of.
    pub fn grid(&self) -> Grid {
        self.grid
    }
}

impl Solver for GasBake {
    fn point_count(&self) -> usize {
        self.grid.cells()
    }

    fn reset(&mut self, seed: u64) {
        self.solver.reset(seed);
        self.failed = None;
    }

    fn step(&mut self, ctx: &StepContext) {
        if self.failed.is_none()
            && let Err(e) = self.solver.step(ctx.dt)
        {
            log::error!("the GPU gas solver stopped: {e}");
            self.failed = Some(e.to_string());
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        out.clear();
        let cells = self.grid.cells();
        let frame = match (&self.failed, self.solver.read_frame()) {
            (None, Ok(frame)) if frame.cells() == cells => frame,
            (_, read) => {
                if let Err(e) = read {
                    log::error!("the GPU gas solver did not hand back a frame: {e}");
                }
                // A point that is not a number ends the bake instead of caching a wrong frame.
                out.resize(cells, Vec3::NAN);
                return;
            }
        };
        let span = self.hot_k - COLD_K;
        out.extend(
            frame
                .smoke
                .iter()
                .zip(&frame.temperature)
                .zip(&frame.flame)
                .map(|((smoke, kelvin), flame)| Vec3::new(*smoke, ((kelvin - COLD_K) / span).clamp(0.0, 1.0), *flame)),
        );
    }
}
