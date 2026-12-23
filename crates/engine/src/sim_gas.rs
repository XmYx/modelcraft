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
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::sparse_volume::{GridClass, from_mesh};
use modelcraft_sim::smoke::{COLD_K, Grid, HOT_RISE_K, MAX_CELLS, MAX_PLUME_CELLS, Plume, SmokeSettings};
use modelcraft_sim::{MAX_FRAME_POINTS, SimError, Solver, StepContext};
use openfire::FireSettings;
use opensmoke::opengrid::gpu::Gpu;
use opensmoke::{Domain, Emitter, Field, GasSettings, GasSolver, GasState, ROOM_K, Shape, Sources, rasterize};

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
    /// Where the emitter's gas is thrown from (see [`Plume::thrown_from`]).
    pub thrown_from: Option<Vec3>,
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
    if let Some(p) = &s.plume {
        return plume_setup(&s, p);
    }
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
        expansion: 0.0,
        flicker: 0.6,
    };
    let hot_k = fire.as_ref().map(|f| f.hottest * 0.8).unwrap_or(1680.0).max(COLD_K + 100.0);
    Ok(GasSetup { domain, gas, fire, emitter, thrown_from: None, hot_k })
}

/// The gas solver's input for smoke at the size of the world, in the units it is given in. The
/// emitter fills no cells yet: [`mesh_mask`] says where the source is.
fn plume_setup(s: &SmokeSettings, p: &Plume) -> Result<GasSetup, SimError> {
    let (lo, hi) = (Vec3::from_array(p.low), Vec3::from_array(p.high));
    let size = hi - lo;
    let cell = size.max_element() / s.resolution as f32;
    let interior = (size / cell).ceil().to_array().map(|n| n as u32);
    let domain = Domain::new(lo, cell, interior).map_err(|e| invalid(e.to_string()))?;
    let cells = domain.interior().iter().map(|n| *n as usize).product::<usize>();
    if cells > MAX_PLUME_CELLS {
        return Err(invalid(format!("the smoke grid would have {cells} cells; the most is {MAX_PLUME_CELLS}: lower the resolution")));
    }
    let mut gas = GasSettings {
        buoyancy: p.buoyancy,
        weight: p.weight,
        vorticity: p.vorticity,
        turbulence: p.turbulence,
        turbulence_size: p.turbulence_size,
        turbulence_rate: p.turbulence_rate,
        turbulence_octaves: p.turbulence_octaves,
        turbulence_gain: p.turbulence_gain,
        smoke_fade: p.smoke_fade,
        cooling: p.cooling,
        wind: p.wind,
        wind_drag: p.wind_drag,
        still_air: p.still_air,
        cycles: (s.iterations * 2).div_ceil(classic::ITERATIONS),
        ..GasSettings::default()
    };
    let fire = p.fire.as_ref().map(|f| FireSettings {
        ignition: f.ignition,
        burn_rate: f.burn_rate,
        heat: f.heat,
        hottest: f.hottest,
        expansion: f.expansion,
        soot: f.soot,
        ember: f.soot_glow,
        burn_glow: f.burn_glow,
    });
    if let Some(f) = &p.fire {
        gas.hottest = f.hottest;
        gas.radiative_cooling = f.radiation;
        // What leaves a nozzle is as hot as the nozzle however fast it leaves: the gas takes the
        // source's temperature at least as fast as its speed.
        gas.source_heating = gas.source_heating.max(p.push);
    }
    gas.sanitize();
    let emitter = Emitter {
        shape: Shape::Mask { coverage: Vec::new() },
        smoke: p.smoke,
        fuel: p.fire.as_ref().map_or(0.0, |f| f.fuel),
        temperature: p.temperature,
        velocity: Vec3::from_array(p.velocity),
        push: p.push,
        expansion: p.expansion,
        flicker: p.flicker,
    };
    // A fire's heat is written on the renderer's own scale, so what glows is at its real kelvin.
    let hot_k = if fire.is_some() { COLD_K + HOT_RISE_K } else { 1680.0 };
    Ok(GasSetup { domain, gas, fire, emitter, thrown_from: p.thrown_from.map(Vec3::from_array), hot_k })
}

/// Turn the velocity the sources give the gas so that it leads straight away from `from`, as fast
/// as before.
pub(crate) fn throw_from(domain: &Domain, sources: &mut Sources, from: Vec3) {
    let [nx, ny, nz] = domain.interior();
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let Some(v) = sources.velocity.get_mut(domain.dims.index(i + 1, j + 1, k + 1)) else { continue };
                let speed = Vec3::new(v[0], v[1], v[2]).length();
                let away = (domain.centre(i, j, k) - from).normalize_or_zero();
                if v[3] > 0.0 && away != Vec3::ZERO {
                    [v[0], v[1], v[2]] = (away * speed).to_array();
                }
            }
        }
    }
}

/// How much of each interior cell of `domain` the closed `mesh` (world space) fills, x fastest.
pub(crate) fn mesh_mask(domain: &Domain, mesh: &PolyMesh) -> Result<Vec<f32>, SimError> {
    // A source only a few cells across is measured finer than the cells, or its rim would eat it.
    let (lo, hi) = mesh.bounds();
    let voxel = domain.cell.min((hi - lo).min_element().max(domain.cell * 0.5) / 8.0);
    let band = (domain.cell / voxel).ceil() + 1.0;
    let distance = from_mesh(mesh, GridClass::Sdf, voxel, band, true).map_err(|e| invalid(format!("the smoke's source: {e}")))?;
    let [nx, ny, nz] = domain.interior();
    let mut out = Vec::with_capacity(nx as usize * ny as usize * nz as usize);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                out.push((0.5 - distance.sample(domain.centre(i, j, k)) / domain.cell).clamp(0.0, 1.0));
            }
        }
    }
    if out.iter().all(|c| *c <= 0.0) {
        return Err(invalid("the smoke's source lies outside the plume's box"));
    }
    Ok(out)
}

/// A smoke or fire ready to bake on the GPU.
pub(crate) struct GasBake {
    solver: GasSolver,
    grid: Grid,
    hot_k: f32,
    /// What the source gives off, kept to start it again when it has run out.
    sources: Sources,
    /// Seconds the source runs (0: all the time), and whether it is running.
    emit_seconds: f32,
    running: bool,
    keep_from: Option<f64>,
    /// The gas's velocity is cached too.
    keep_motion: bool,
    /// The first error the GPU reported during the run, if any.
    failed: Option<String>,
    /// Where the gas is put by at the end of a run and taken up from ([`GasBake::resume_in`]).
    state_file: Option<std::path::PathBuf>,
}

/// The first bytes of a gas put by in a file.
const STATE_MAGIC: &[u8; 8] = b"MCGAS001";

/// Write `state`, standing at frame `at`, to `path` (beside it first, so a stopped write leaves
/// nothing half done).
fn save_state(path: &std::path::Path, at: usize, state: &GasState) -> std::io::Result<()> {
    use std::io::Write;
    let partial = path.with_extension("partial");
    let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&partial)?);
    w.write_all(STATE_MAGIC)?;
    w.write_all(&(at as u64).to_le_bytes())?;
    w.write_all(&state.time.to_le_bytes())?;
    w.write_all(&state.steps.to_le_bytes())?;
    for field in &state.fields {
        w.write_all(bytemuck::cast_slice(field))?;
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_data()?;
    std::fs::rename(partial, path)
}

/// The frame and the gas in the file at `path`, for a grid of `cells` cells; `None` when it holds
/// no such thing or stands past `before`.
fn load_state(path: &std::path::Path, cells: usize, before: usize) -> Option<(usize, GasState)> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let one = cells.checked_mul(4)?;
    // Checked before anything is allocated: the header, then whole fields.
    if file.metadata().ok()?.len() != (24 + STATE_FIELDS * one) as u64 {
        return None;
    }
    let mut r = std::io::BufReader::with_capacity(1 << 20, file);
    let mut head = [0u8; 24];
    r.read_exact(&mut head).ok()?;
    let at = usize::try_from(u64::from_le_bytes(head[8..16].try_into().ok()?)).ok()?;
    if &head[..8] != STATE_MAGIC || at >= before {
        return None;
    }
    let time = f32::from_le_bytes(head[16..20].try_into().ok()?);
    let steps = u32::from_le_bytes(head[20..24].try_into().ok()?);
    let mut fields = Vec::with_capacity(STATE_FIELDS);
    for _ in 0..STATE_FIELDS {
        let mut field = vec![0f32; cells];
        r.read_exact(bytemuck::cast_slice_mut(&mut field)).ok()?;
        fields.push(field);
    }
    Some((at, GasState { time, steps, fields }))
}

/// Fields in a [`GasState`].
const STATE_FIELDS: usize = 8;

impl GasBake {
    /// The gas for the settings `s` rising from a source with these points (world space); a plume
    /// takes the source's shape from `mesh` (the same points with their faces).
    pub fn new(s: &SmokeSettings, positions: &[Vec3], mesh: &PolyMesh) -> Result<GasBake, SimError> {
        if positions.is_empty() {
            return Err(invalid("smoke needs a source with points"));
        }
        let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let mut setup = setup(s, lo, hi)?;
        if s.plume.is_some() {
            setup.emitter.shape = Shape::Mask { coverage: mesh_mask(&setup.domain, mesh)? };
        }
        let Some(gpu) = Gpu::new() else {
            return Err(invalid("the GPU solver needs a graphics adapter and this machine has none it can open: switch the GPU solver off to bake on the CPU"));
        };
        let gpu = Arc::new(gpu);
        let made = match &setup.fire {
            Some(fire) => openfire::solver(gpu, setup.domain, setup.gas.clone(), fire),
            None => GasSolver::new(gpu, setup.domain, setup.gas.clone(), None),
        };
        let mut solver = made.map_err(|e| invalid(e.to_string()))?;
        let mut sources = rasterize(&setup.domain, std::slice::from_ref(&setup.emitter));
        if let Some(from) = setup.thrown_from {
            throw_from(&setup.domain, &mut sources, from);
        }
        solver.set_sources(&sources).map_err(|e| invalid(e.to_string()))?;
        let n = setup.domain.interior();
        let grid = Grid { origin: setup.domain.origin, cell: setup.domain.cell, size: [n[0] as usize, n[1] as usize, n[2] as usize] };
        let emit_seconds = s.plume.as_ref().map_or(0.0, |p| p.emit_seconds);
        let keep_motion = s.plume.as_ref().is_some_and(|p| p.keep_motion);
        Ok(GasBake {
            solver,
            grid,
            hot_k: setup.hot_k,
            sources,
            emit_seconds,
            running: true,
            keep_from: s.keep_from,
            keep_motion,
            failed: None,
            state_file: None,
        })
    }

    /// Put the gas by in the folder `dir` when a run ends, and start from what is there when it is
    /// the same simulation at an earlier frame: a long run baked a stretch at a time then never
    /// simulates a frame twice. The file is named after everything the gas depends on but the
    /// frames that are kept.
    pub fn resume_in(&mut self, dir: &std::path::Path, s: &SmokeSettings, timing: &modelcraft_sim::SimTiming, seed: u64) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", SmokeSettings { keep_from: None, ..s.clone() }).hash(&mut h);
        (timing.start_frame.to_bits(), timing.fps.to_bits(), timing.substeps, seed, self.sources.pushes).hash(&mut h);
        for bytes in
            [bytemuck::cast_slice::<_, u8>(&self.sources.rates), bytemuck::cast_slice(&self.sources.velocity), bytemuck::cast_slice(&self.sources.made)]
        {
            bytes.hash(&mut h);
        }
        self.state_file = Some(dir.join(format!("gas-{:016x}.state", h.finish())));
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

    fn max_points(&self) -> usize {
        MAX_FRAME_POINTS
    }

    fn keep_from(&self) -> Option<f64> {
        self.keep_from
    }

    fn reset(&mut self, seed: u64) {
        self.solver.reset(seed);
        self.failed = None;
        if !self.running {
            self.failed = self.solver.set_sources(&self.sources).err().map(|e| e.to_string());
            self.running = true;
        }
    }

    fn resume(&mut self, first_kept: usize) -> Option<usize> {
        let (at, state) = load_state(self.state_file.as_ref()?, self.solver.domain().dims.cells(), first_kept)?;
        match self.solver.restore(&state) {
            Ok(()) => Some(at),
            Err(e) => {
                log::warn!("the gas put by earlier cannot be used: {e}");
                None
            }
        }
    }

    fn finished(&mut self, last: usize) {
        let Some(path) = self.state_file.as_ref().filter(|_| self.failed.is_none()) else { return };
        let saved = self.solver.state().map_err(|e| e.to_string()).and_then(|s| save_state(path, last, &s).map_err(|e| e.to_string()));
        if let Err(e) = saved {
            log::warn!("the gas could not be put by for a later run: {e}");
        }
    }

    fn step(&mut self, ctx: &StepContext) {
        if self.failed.is_some() {
            return;
        }
        if self.running && self.emit_seconds > 0.0 && self.solver.time() >= self.emit_seconds {
            self.running = false;
            let n = self.sources.rates.len();
            let spent = Sources { rates: vec![[0.0; 4]; n], velocity: vec![[0.0; 4]; n], made: vec![0.0; n], pushes: false };
            if let Err(e) = self.solver.set_sources(&spent) {
                self.failed = Some(e.to_string());
                return;
            }
        }
        // Wait for each step: frames that are not kept are never read back, and nothing else would
        // hold the queue to the GPU's pace.
        if let Err(e) = self.solver.step(ctx.dt).and_then(|()| self.solver.finish()) {
            log::error!("the GPU gas solver stopped: {e}");
            self.failed = Some(e.to_string());
        }
    }

    fn write_attributes(&self, out: &mut Vec<Vec3>) -> bool {
        if !self.keep_motion {
            return false;
        }
        out.clear();
        let field = |f: Field| self.solver.read_field(f);
        let faces = match (&self.failed, field(Field::VelocityX), field(Field::VelocityY), field(Field::VelocityZ)) {
            (None, Ok(u), Ok(v), Ok(w)) => [u, v, w],
            _ => {
                // The points of the frame say what went wrong; still air blurs nothing.
                out.resize(self.grid.cells(), Vec3::ZERO);
                return true;
            }
        };
        // Each component lives on the low face of its cell: a cell's velocity is the mean of two.
        let dims = self.solver.domain().dims;
        let [nx, ny, nz] = dims.interior();
        let at = |c: &[f32], i: u32, j: u32, k: u32| c.get(dims.index(i, j, k)).copied().unwrap_or(0.0);
        let [u, v, w] = &faces;
        out.reserve(self.grid.cells());
        for k in 1..=nz {
            for j in 1..=ny {
                for i in 1..=nx {
                    out.push(0.5 * Vec3::new(at(u, i, j, k) + at(u, i + 1, j, k), at(v, i, j, k) + at(v, i, j + 1, k), at(w, i, j, k) + at(w, i, j, k + 1)));
                }
            }
        }
        true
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
