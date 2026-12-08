//! A liquid on the GPU: particles that carry the water, a grid that keeps it incompressible.
//!
//! The method is the affine particle-in-cell scheme (Jiang, Schroeder, Selle, Teran and
//! Stomakhin, "The Affine Particle-In-Cell Method", 2015) on a staggered grid, in the fluid
//! framework of Zhu and Bridson, "Animating Sand as a Fluid" (2005). One step:
//!
//! 1. every particle adds its velocity (and the gradient it carries) to the eight face samples
//!    around it, per component. The sums are whole numbers added with atomics, so the result
//!    does not depend on the order the GPU runs the particles in and a run repeats bit for bit;
//! 2. faces take their summed velocity plus gravity; a free cell with particles is liquid, one
//!    without is air at zero pressure, and a cell crowded past its rest count is told to
//!    expand, which holds the volume;
//! 3. the multigrid pressure solve of [`opengrid`] makes the liquid's velocity
//!    divergence-free under that free surface;
//! 4. every particle reads its new velocity and its gradient back from the grid and moves,
//!    sliding along solid cells and leaving through open sides.
//!
//! Lengths are metres and time is seconds. The particle count is capped by [`MAX_PARTICLES`]
//! and by what the solver was made for; a slot is never reused within a run, so a particle
//! keeps its index from frame to frame (what a cache of points needs).

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use opengrid::gpu::{Bind, Gpu, GpuError, Kernel};
use opengrid::poisson::Cycle;
use opengrid::poisson_gpu::GpuMultigrid;
use opengrid::{Dims, GridError, OpenSides, box_kinds, sanitize_kinds};
use serde::{Deserialize, Serialize};

/// Most particles one liquid holds.
pub const MAX_PARTICLES: usize = 4_000_000;
/// Most interior cells of a liquid's grid.
pub const MAX_TANK_CELLS: u64 = 24_000_000;
/// How many times its rest count a cell holds before it counts as crowded and pushes back.
/// Jittered particles at rest put up to half as many again in some cells; pushing on those
/// would inflate still water.
const CROWDED_FROM: f32 = 1.75;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LiquidError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Grid(#[from] GridError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
}

/// The box the liquid lives in: cubic cells in the world.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tank {
    /// The low corner of the interior, metres.
    pub origin: Vec3,
    /// The side of a cell, metres.
    pub cell: f32,
    /// The grid, ghost border included.
    pub dims: Dims,
}

impl Tank {
    /// A tank of `interior` cells of side `cell` from `origin`. Each side is rounded up to a
    /// multiple of eight cells so the pressure solver has coarser grids to work on.
    pub fn new(origin: Vec3, cell: f32, interior: [u32; 3]) -> Result<Tank, LiquidError> {
        if !origin.is_finite() || !cell.is_finite() || cell <= 0.0 {
            return Err(LiquidError::Invalid("the tank needs a finite place and a cell size above zero".into()));
        }
        let rounded = interior.map(|n| n.clamp(8, opengrid::MAX_INTERIOR).next_multiple_of(8).min(opengrid::MAX_INTERIOR));
        let cells = rounded.iter().map(|n| u64::from(*n)).product::<u64>();
        if cells > MAX_TANK_CELLS {
            return Err(LiquidError::Invalid(format!("the liquid's grid would have {cells} cells; the most is {MAX_TANK_CELLS}: use larger cells")));
        }
        Ok(Tank { origin, cell, dims: Dims::with_interior(rounded)? })
    }

    pub fn interior(&self) -> [u32; 3] {
        self.dims.interior()
    }

    /// The size of the interior, metres.
    pub fn size(&self) -> Vec3 {
        let n = self.interior();
        Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32) * self.cell
    }

    /// Whether `p` is inside the interior. The solver's kernels decide it with the same two
    /// comparisons (`cell_of` in `liquid.wgsl`), so a particle the solver keeps is always in the
    /// tank by this test too: keep the two alike.
    pub fn contains(&self, p: Vec3) -> bool {
        let from_low = p - self.origin;
        p.is_finite() && from_low.cmpge(Vec3::ZERO).all() && from_low.cmplt(self.size()).all()
    }
}

/// How the liquid behaves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiquidSettings {
    /// Gravity, m/s².
    pub gravity: [f32; 3],
    /// The fastest a particle moves, m/s (at most 30).
    pub fastest: f32,
    /// Particles in a full cell (what [`fill_box`] makes with two per side: eight).
    pub per_cell: f32,
    /// The share of a crowded cell's excess pushed out per step, 0 (off) to 1. A cell is
    /// crowded from one and three quarter times its rest count.
    pub crowding: f32,
    /// The share of its sliding speed a particle loses when it hits a wall, 0 to 1.
    pub wall_friction: f32,
    /// Which sides of the tank are open: `[-x, +x, -y, +y, -z, +z]`. Liquid that reaches an
    /// open side is gone.
    pub open: OpenSides,
    /// Multigrid cycles per pressure solve.
    pub cycles: u32,
}

impl Default for LiquidSettings {
    fn default() -> Self {
        LiquidSettings { gravity: [0.0, -9.81, 0.0], fastest: 25.0, per_cell: 8.0, crowding: 0.25, wall_friction: 0.02, open: [false; 6], cycles: 4 }
    }
}

fn fin(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { d }
}

impl LiquidSettings {
    /// Put every setting in its range; a value that is not a number becomes the default.
    pub fn sanitize(&mut self) {
        let d = LiquidSettings::default();
        for (g, dg) in self.gravity.iter_mut().zip(d.gravity) {
            *g = fin(*g, -1000.0, 1000.0, dg);
        }
        // The grid sums are 32-bit whole numbers: this bound keeps them from overflowing.
        self.fastest = fin(self.fastest, 0.1, 30.0, d.fastest);
        self.per_cell = fin(self.per_cell, 1.0, 64.0, d.per_cell);
        self.crowding = fin(self.crowding, 0.0, 1.0, d.crowding);
        self.wall_friction = fin(self.wall_friction, 0.0, 1.0, d.wall_friction);
        self.cycles = self.cycles.clamp(1, 16);
    }
}

/// The parameters every kernel reads (see `Liquid` in `liquid.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Block {
    dims: [u32; 4],
    grid: [f32; 4],
    gravity: [f32; 4],
    origin: [f32; 4],
    tune: [f32; 4],
    low: [f32; 4],
}

/// A particle as the GPU holds it (see `Particle` in `liquid.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Particle {
    place: [f32; 4],
    speed: [f32; 4],
    grad: [[f32; 4]; 3],
}

const PARTICLE_BYTES: u64 = std::mem::size_of::<Particle>() as u64;

/// A particle read back: where it is and how fast it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Droplet {
    pub position: Vec3,
    pub velocity: Vec3,
}

const WGSL: &str = include_str!("liquid.wgsl");

/// The complete WGSL of the kernel `name`: the text before the first `//# kernel` line, then
/// the kernel's own section.
fn kernel_source(name: &str) -> Option<String> {
    let mut shared = String::new();
    let mut body = String::new();
    let mut current: Option<&str> = None;
    for line in WGSL.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("//# kernel") {
            current = Some(rest.trim());
            continue;
        }
        let into = match current {
            None => &mut shared,
            Some(section) if section == name => &mut body,
            Some(_) => continue,
        };
        into.push_str(line);
        into.push('\n');
    }
    if body.is_empty() { None } else { Some(shared + &body) }
}

const SCATTER: (&str, &[Bind]) =
    ("water_scatter", &[Bind::Uniform, Bind::Read, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write]);
const FACES: (&str, &[Bind]) = ("water_faces", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write]);
const CLASSIFY: (&str, &[Bind]) = ("water_classify", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write, Bind::Write]);
const DIVERGENCE: (&str, &[Bind]) = ("water_divergence", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write]);
const GRADIENT: (&str, &[Bind]) = ("water_gradient", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write, Bind::Write, Bind::Write]);
const GATHER: (&str, &[Bind]) = ("water_gather", &[Bind::Uniform, Bind::Write, Bind::Read, Bind::Read, Bind::Read, Bind::Read]);

/// A kernel with the buffers it runs on.
struct Run {
    kernel: Kernel,
    binds: Vec<wgpu::BindGroup>,
}

/// A liquid on the GPU.
pub struct LiquidSolver {
    gpu: Arc<Gpu>,
    tank: Tank,
    settings: LiquidSettings,
    multigrid: GpuMultigrid,
    capacity: usize,
    used: usize,
    particles: wgpu::Buffer,
    /// The sums the particles add to, per axis, and the particle count per cell.
    sums: Vec<wgpu::Buffer>,
    base_kind: wgpu::Buffer,
    /// The parameter blocks: one for the whole step and one per axis.
    blocks: Vec<wgpu::Buffer>,
    scatter: Run,
    faces: Run,
    classify: Run,
    divergence: Run,
    gradient: Run,
    gather: Run,
    time: f32,
}

impl LiquidSolver {
    /// An empty tank with room for `capacity` particles (1 to [`MAX_PARTICLES`]).
    pub fn new(gpu: Arc<Gpu>, tank: Tank, mut settings: LiquidSettings, capacity: usize) -> Result<LiquidSolver, LiquidError> {
        settings.sanitize();
        let capacity = capacity.clamp(1, MAX_PARTICLES);
        let dims = tank.dims;
        let n = dims.cells();
        if gpu.max_storage_buffers < 8 {
            return Err(LiquidError::Invalid(format!("this GPU binds {} storage buffers in a kernel; the liquid solver needs 8", gpu.max_storage_buffers)));
        }
        let multigrid = GpuMultigrid::new(&gpu, dims, Cycle::default())?;
        let (Some(kind), Some(rhs), Some(pressure)) = (multigrid.kinds(), multigrid.rhs(), multigrid.pressure()) else {
            return Err(LiquidError::Invalid("the pressure solver has no grid".into()));
        };
        let particles = gpu.storage_bytes("openwater particles", capacity as u64 * PARTICLE_BYTES)?;
        let grid = |label: &str| gpu.storage(&format!("openwater {label}"), n);
        // momentum and weight for x, y and z, then the crowd count.
        let sums = vec![grid("momentum x")?, grid("weight x")?, grid("momentum y")?, grid("weight y")?, grid("momentum z")?, grid("weight z")?, grid("crowd")?];
        let vel = [grid("velocity x")?, grid("velocity y")?, grid("velocity z")?];
        let made = grid("made")?;
        let base_kind = gpu.storage_from("openwater base kinds", &box_kinds(dims, settings.open))?;
        let zero = Block::zeroed();
        let mut blocks = Vec::with_capacity(4);
        for label in ["step", "x", "y", "z"] {
            blocks.push(gpu.uniform(&format!("openwater block {label}"), &zero)?);
        }
        let build = |spec: (&str, &[Bind]), sets: &[&[&wgpu::Buffer]]| -> Result<Run, LiquidError> {
            let source = kernel_source(spec.0).ok_or_else(|| LiquidError::Invalid(format!("the liquid kernel {} is missing", spec.0)))?;
            let kernel = gpu.kernel(&format!("openwater {}", spec.0), &source, spec.0, spec.1)?;
            let mut binds = Vec::with_capacity(sets.len());
            for set in sets {
                binds.push(kernel.bind(&gpu, set)?);
            }
            Ok(Run { kernel, binds })
        };
        let (Some(step), Some(bx), Some(by), Some(bz)) = (blocks.first(), blocks.get(1), blocks.get(2), blocks.get(3)) else {
            return Err(LiquidError::Invalid("the liquid's parameter blocks are missing".into()));
        };
        let [mu, wu, mv, wv, mw, ww, crowd] = sums.as_slice() else {
            return Err(LiquidError::Invalid("the liquid's grids are missing".into()));
        };
        let [u, v, w] = &vel;
        let scatter = build(SCATTER, &[&[step, &particles, mu, wu, mv, wv, mw, ww, crowd]])?;
        let faces = build(FACES, &[&[bx, mu, wu, u], &[by, mv, wv, v], &[bz, mw, ww, w]])?;
        let classify = build(CLASSIFY, &[&[step, crowd, &base_kind, kind, &made]])?;
        let divergence = build(DIVERGENCE, &[&[step, kind, u, v, w, &made, rhs]])?;
        let gradient = build(GRADIENT, &[&[step, kind, pressure, u, v, w]])?;
        let gather = build(GATHER, &[&[step, &particles, kind, u, v, w]])?;
        let mut solver = LiquidSolver {
            gpu,
            tank,
            settings,
            multigrid,
            capacity,
            used: 0,
            particles,
            sums,
            base_kind,
            blocks,
            scatter,
            faces,
            classify,
            divergence,
            gradient,
            gather,
            time: 0.0,
        };
        solver.clear();
        Ok(solver)
    }

    pub fn tank(&self) -> &Tank {
        &self.tank
    }

    pub fn settings(&self) -> &LiquidSettings {
        &self.settings
    }

    /// Particle slots in use (live particles and those that left).
    pub fn slots(&self) -> usize {
        self.used
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Seconds simulated since the tank was last emptied.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Empty the tank.
    pub fn clear(&mut self) {
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("openwater clear") });
        enc.clear_buffer(&self.particles, 0, None);
        self.gpu.queue.submit([enc.finish()]);
        self.used = 0;
        self.time = 0.0;
    }

    /// What each cell is when empty, over the whole grid, ghost border included: solid for
    /// walls and obstacles, anything else for free space (see [`opengrid::box_kinds`]).
    pub fn set_solids(&mut self, kinds: &[u32]) -> Result<(), LiquidError> {
        let dims = self.tank.dims;
        if kinds.len() != dims.cells() {
            return Err(LiquidError::Grid(GridError::WrongLength { cells: dims.cells(), given: kinds.len() }));
        }
        let mut kinds = kinds.to_vec();
        sanitize_kinds(dims, &mut kinds);
        self.gpu.write(&self.base_kind, &kinds);
        Ok(())
    }

    /// Add particles at `positions` moving at `velocity`. Points outside the tank or not
    /// finite are skipped, and so are points past the solver's capacity. Returns how many were
    /// added.
    pub fn add(&mut self, positions: &[Vec3], velocity: Vec3) -> usize {
        let velocity = if velocity.is_finite() { velocity.clamp_length_max(self.settings.fastest) } else { Vec3::ZERO };
        let room = self.capacity - self.used.min(self.capacity);
        let fresh: Vec<Particle> = positions
            .iter()
            .filter(|p| self.tank.contains(**p))
            .take(room)
            .map(|p| Particle { place: [p.x, p.y, p.z, 1.0], speed: [velocity.x, velocity.y, velocity.z, 0.0], grad: [[0.0; 4]; 3] })
            .collect();
        if !fresh.is_empty() {
            self.gpu.queue.write_buffer(&self.particles, self.used as u64 * PARTICLE_BYTES, bytemuck::cast_slice(&fresh));
            self.used += fresh.len();
        }
        fresh.len()
    }

    fn block(&self, dt: f32, axis: f32) -> Block {
        let (s, d) = (&self.settings, self.tank.dims);
        // The grid starts one cell before the interior: at the border.
        let corner = self.tank.origin - Vec3::splat(self.tank.cell);
        Block {
            dims: [d.nx, d.ny, d.nz, self.used as u32],
            grid: [self.tank.cell, dt, axis, 0.0],
            gravity: [s.gravity[0], s.gravity[1], s.gravity[2], s.fastest],
            origin: [corner.x, corner.y, corner.z, s.per_cell],
            tune: [s.crowding, s.wall_friction, CROWDED_FROM, 0.0],
            low: [self.tank.origin.x, self.tank.origin.y, self.tank.origin.z, 0.0],
        }
    }

    fn pass<'a>(enc: &'a mut wgpu::CommandEncoder, label: &'static str) -> wgpu::ComputePass<'a> {
        enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: None })
    }

    /// Advance the liquid by `dt` seconds (clamped to a tenth of a millisecond up to a tenth of
    /// a second). A particle moves at most a cell and a half per step: use steps short enough
    /// for the speeds in the scene.
    pub fn step(&mut self, dt: f32) -> Result<(), LiquidError> {
        if !dt.is_finite() || dt <= 0.0 {
            return Err(LiquidError::Invalid("the time step must be a finite number above zero".into()));
        }
        let dt = dt.clamp(1e-4, 0.1);
        for (axis, block) in self.blocks.iter().enumerate() {
            // The first block is the whole step's; the others are the axes'.
            self.gpu.write(block, &[self.block(dt, axis.saturating_sub(1) as f32)]);
        }
        let over_grid = self.tank.dims.groups();
        let over_particles = [(self.used as u32).div_ceil(64).max(1), 1, 1];
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("openwater step") });
        for sum in &self.sums {
            enc.clear_buffer(sum, 0, None);
        }
        {
            let mut pass = Self::pass(&mut enc, "openwater to grid");
            if let Some(bind) = self.scatter.binds.first() {
                self.scatter.kernel.run(&mut pass, bind, over_particles);
            }
            for bind in &self.faces.binds {
                self.faces.kernel.run(&mut pass, bind, over_grid);
            }
            if let Some(bind) = self.classify.binds.first() {
                self.classify.kernel.run(&mut pass, bind, over_grid);
            }
        }
        self.multigrid.encode_coarsen(&mut enc);
        {
            let mut pass = Self::pass(&mut enc, "openwater divergence");
            if let Some(bind) = self.divergence.binds.first() {
                self.divergence.kernel.run(&mut pass, bind, over_grid);
            }
        }
        self.multigrid.encode_solve(&mut enc, self.settings.cycles);
        {
            let mut pass = Self::pass(&mut enc, "openwater to particles");
            if let Some(bind) = self.gradient.binds.first() {
                self.gradient.kernel.run(&mut pass, bind, over_grid);
            }
            if let Some(bind) = self.gather.binds.first() {
                self.gather.kernel.run(&mut pass, bind, over_particles);
            }
        }
        self.gpu.queue.submit([enc.finish()]);
        self.time += dt;
        Ok(())
    }

    /// Advance by `seconds` in `substeps` equal steps (1 to 256).
    pub fn advance(&mut self, seconds: f32, substeps: u32) -> Result<(), LiquidError> {
        let substeps = substeps.clamp(1, 256);
        for _ in 0..substeps {
            self.step(seconds / substeps as f32)?;
        }
        Ok(())
    }

    /// Every slot in use, in slot order: `None` for a particle that left. Blocks until the GPU
    /// is done.
    pub fn read_slots(&self) -> Result<Vec<Option<Droplet>>, LiquidError> {
        let raw: Vec<Particle> = self.gpu.read(&self.particles, self.used)?;
        Ok(raw
            .iter()
            .map(|p| {
                let position = Vec3::new(p.place[0], p.place[1], p.place[2]);
                let velocity = Vec3::new(p.speed[0], p.speed[1], p.speed[2]);
                (p.place[3] >= 0.5 && position.is_finite() && velocity.is_finite()).then_some(Droplet { position, velocity })
            })
            .collect())
    }

    /// The positions of the live particles. Blocks until the GPU is done.
    pub fn read_positions(&self) -> Result<Vec<Vec3>, LiquidError> {
        Ok(self.read_slots()?.into_iter().flatten().map(|d| d.position).collect())
    }
}

/// A small generator for jitter, the same on every platform (the SplitMix64 sequence of
/// Steele, Lea and Flood, "Fast Splittable Pseudorandom Number Generators", 2014).
struct SplitMix(u64);

impl SplitMix {
    /// The next value in 0..1.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Particles filling the part of the box `lo..hi` that lies in `tank`: `per_side` per cell
/// along each axis (1 to 4; two gives the usual eight per cell), each moved from its lattice
/// point by up to `jitter` (0 to 1) of the lattice spacing. At most [`MAX_PARTICLES`].
pub fn fill_box(tank: &Tank, lo: Vec3, hi: Vec3, per_side: u32, jitter: f32, seed: u64) -> Vec<Vec3> {
    let mut out = Vec::new();
    if !lo.is_finite() || !hi.is_finite() {
        return out;
    }
    let per_side = per_side.clamp(1, 4);
    let jitter = if jitter.is_finite() { jitter.clamp(0.0, 1.0) } else { 0.0 };
    let spacing = tank.cell / per_side as f32;
    let (lo, hi) = (lo.min(hi).max(tank.origin), lo.max(hi).min(tank.origin + tank.size()));
    if lo.cmpge(hi).any() {
        return out;
    }
    // Lattice points at the middle of each sub-cell, counted from the tank's corner so two
    // fills side by side line up.
    let first = ((lo - tank.origin) / spacing - Vec3::splat(0.5)).ceil().max(Vec3::ZERO);
    let last = ((hi - tank.origin) / spacing - Vec3::splat(0.5)).floor();
    let count = (last - first + Vec3::ONE).max(Vec3::ZERO);
    if f64::from(count.x) * f64::from(count.y) * f64::from(count.z) > MAX_PARTICLES as f64 * 4.0 {
        return out;
    }
    let mut rng = SplitMix(seed);
    let (nx, ny, nz) = (count.x as u32, count.y as u32, count.z as u32);
    'fill: for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                if out.len() >= MAX_PARTICLES {
                    break 'fill;
                }
                let wobble = (Vec3::new(rng.next(), rng.next(), rng.next()) - Vec3::splat(0.5)) * jitter;
                let lattice = first + Vec3::new(i as f32, j as f32, k as f32) + Vec3::splat(0.5) + wobble * 0.999;
                let p = tank.origin + lattice * spacing;
                if tank.contains(p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "liquid_tests.rs"]
mod tests;
