//! The gas solver: its buffers on the GPU and the list of kernel runs that make one step.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use opengrid::gpu::{Bind, Gpu, Kernel};
use opengrid::poisson::Cycle;
use opengrid::poisson_gpu::GpuMultigrid;
use opengrid::{box_kinds, sanitize_kinds};

use crate::shader::compose;
use crate::{Domain, GasError, GasFrame, GasSettings, Sources};

/// The parameters every kernel reads (see `Params` in `gas.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    dims: [u32; 4],
    grid: [f32; 4],
    lift: [f32; 4],
    swirl: [f32; 4],
    fade: [f32; 4],
    wind: [f32; 4],
    carry: [f32; 4],
    limits: [f32; 4],
    detail: [f32; 4],
}

/// A reaction that runs in every step after the sources, such as burning: a WGSL kernel of its
/// own with its parameters.
///
/// `source` is a kernel section in the style of `gas.wgsl` (put together with
/// [`crate::compose_stage`]): it sees the gas parameters as `params` at binding 0 and declares
///
/// ```text
/// @group(0) @binding(1) var<uniform> NAME: a struct of at most sixteen f32
/// @group(0) @binding(2) var<storage, read> cell kinds: array<u32>
/// @group(0) @binding(3) var<storage, read_write> temperature (K): array<f32>
/// @group(0) @binding(4) var<storage, read_write> fuel (0..1): array<f32>
/// @group(0) @binding(5) var<storage, read_write> smoke: array<f32>
/// @group(0) @binding(6) var<storage, read_write> flame (0..1, what the stage reports): array<f32>
/// @group(0) @binding(7) var<storage, read_write> gas made per second per volume: array<f32>
/// ```
///
/// and an entry point `entry` with `@workgroup_size(4, 4, 4)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub label: String,
    pub source: String,
    pub entry: String,
    pub params: [f32; 16],
}

/// A field of the solver, for tools and tests that read or write one whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Smoke,
    Temperature,
    Fuel,
    Flame,
    VelocityX,
    VelocityY,
    VelocityZ,
}

/// A kernel with the buffers one of its runs works on.
struct Run {
    kernel: usize,
    bind: wgpu::BindGroup,
}

/// The buffers.
struct Fields {
    /// The velocity, the result of carrying it, and its copy from before a projection.
    vel: [wgpu::Buffer; 3],
    vel_out: [wgpu::Buffer; 3],
    vel_before: [wgpu::Buffer; 3],
    smoke: wgpu::Buffer,
    heat: wgpu::Buffer,
    fuel: wgpu::Buffer,
    flame: wgpu::Buffer,
    made: wgpu::Buffer,
    /// Scratch for carrying one field: the forward result and the corrected one.
    forward: wgpu::Buffer,
    carried: wgpu::Buffer,
    curl: wgpu::Buffer,
    force: wgpu::Buffer,
    source: wgpu::Buffer,
    source_velocity: wgpu::Buffer,
}

/// The parameter blocks: the kernels differ in the time step they take and in the field they
/// carry, and each variant is its own small buffer.
struct Blocks {
    /// The whole step.
    step: wgpu::Buffer,
    /// The part of the step the velocity is carried and forced by (half with reflection).
    part: wgpu::Buffer,
    /// Carrying each velocity component, and a field at cell centres.
    carry_vel: [wgpu::Buffer; 3],
    carry_centre: wgpu::Buffer,
}

const KERNELS: [(&str, &[Bind]); 11] = [
    ("gas_emit", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write, Bind::Write, Bind::Write]),
    ("gas_emit_velocity", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write, Bind::Write, Bind::Write]),
    ("gas_curl", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Write]),
    ("gas_cell_force", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write]),
    ("gas_forces", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write, Bind::Write, Bind::Write]),
    ("gas_divergence", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write]),
    ("gas_gradient", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Write, Bind::Write, Bind::Write]),
    ("gas_advect_forward", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write]),
    ("gas_advect_correct", &[Bind::Uniform, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Read, Bind::Write]),
    ("gas_reflect", &[Bind::Uniform, Bind::Read, Bind::Write]),
    ("gas_settle", &[Bind::Uniform, Bind::Read, Bind::Write, Bind::Write, Bind::Write]),
];
const EMIT: usize = 0;
const EMIT_VELOCITY: usize = 1;
const CURL: usize = 2;
const CELL_FORCE: usize = 3;
const FORCES: usize = 4;
const DIVERGENCE: usize = 5;
const GRADIENT: usize = 6;
const ADVECT_FORWARD: usize = 7;
const ADVECT_CORRECT: usize = 8;
const REFLECT: usize = 9;
const SETTLE: usize = 10;
/// The reaction stage's kernel comes after the solver's own.
const STAGE: usize = 11;
const STAGE_BINDS: [Bind; 8] = [Bind::Uniform, Bind::Uniform, Bind::Read, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write];

/// Carrying one field: the forward pass, the correcting pass, and where the result goes back.
struct Carry {
    forward: Run,
    correct: Run,
}

/// Every kernel run of a step, bound to its buffers once.
struct Runs {
    emit: Run,
    emit_velocity: Run,
    stage: Option<Run>,
    curl: Run,
    cell_force: Run,
    forces: Run,
    divergence: Run,
    gradient: Run,
    /// The velocity carried along itself, per component.
    carry_velocity: Vec<Carry>,
    /// The reflected velocity carried along the projected one, per component.
    carry_reflected: Vec<Carry>,
    /// Smoke, heat and fuel carried along the velocity.
    carry_centre: Vec<Carry>,
    reflect: Vec<Run>,
    settle: Run,
}

/// All a gas needs to carry on from where it stands ([`GasSolver::state`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GasState {
    pub time: f32,
    pub steps: u32,
    /// The velocity's components, smoke, temperature, fuel, flame and the gas made, each over the
    /// whole grid with its ghost border.
    pub fields: Vec<Vec<f32>>,
}

/// A gas on the GPU.
pub struct GasSolver {
    gpu: Arc<Gpu>,
    domain: Domain,
    settings: GasSettings,
    multigrid: GpuMultigrid,
    kernels: Vec<Kernel>,
    fields: Fields,
    blocks: Blocks,
    runs: Runs,
    pushes: bool,
    time: f32,
    steps: u32,
    seed: u32,
}

impl GasSolver {
    /// A gas at rest in `domain`: an empty box with the sides of [`GasSettings::open`] open, no
    /// sources yet. `stage` is the reaction that runs each step, if any.
    pub fn new(gpu: Arc<Gpu>, domain: Domain, mut settings: GasSettings, stage: Option<Stage>) -> Result<GasSolver, GasError> {
        settings.sanitize();
        let dims = domain.dims;
        let n = dims.cells();
        if gpu.max_storage_buffers < 7 {
            return Err(GasError::Invalid(format!("this GPU binds {} storage buffers in a kernel; the gas solver needs 7", gpu.max_storage_buffers)));
        }
        let multigrid = GpuMultigrid::new(&gpu, dims, Cycle::default())?;
        let (Some(kind), Some(rhs), Some(pressure)) = (multigrid.kinds(), multigrid.rhs(), multigrid.pressure()) else {
            return Err(GasError::Invalid("the pressure solver has no grid".into()));
        };

        let mut kernels = Vec::with_capacity(KERNELS.len() + 1);
        for (name, binds) in KERNELS {
            let source = compose(name).ok_or_else(|| GasError::Invalid(format!("the gas kernel {name} is missing")))?;
            kernels.push(gpu.kernel(&format!("opensmoke {name}"), &source, name, binds)?);
        }

        let scalar = |label: &str| gpu.storage(&format!("opensmoke {label}"), n);
        let vector = |label: &str| gpu.storage_bytes(&format!("opensmoke {label}"), n as u64 * 16);
        let three = |label: &str| -> Result<[wgpu::Buffer; 3], GasError> {
            Ok([scalar(&format!("{label} x"))?, scalar(&format!("{label} y"))?, scalar(&format!("{label} z"))?])
        };
        let fields = Fields {
            vel: three("velocity")?,
            vel_out: three("carried velocity")?,
            vel_before: three("velocity before projection")?,
            smoke: scalar("smoke")?,
            heat: scalar("heat")?,
            fuel: scalar("fuel")?,
            flame: scalar("flame")?,
            made: scalar("gas made")?,
            forward: scalar("carried forward")?,
            carried: scalar("carried")?,
            curl: vector("curl")?,
            force: vector("cell force")?,
            source: vector("source")?,
            source_velocity: vector("source velocity")?,
        };
        let zero = Params::zeroed();
        let block = |label: &str| gpu.uniform(&format!("opensmoke {label}"), &zero);
        let blocks = Blocks {
            step: block("step")?,
            part: block("part step")?,
            carry_vel: [block("carry x")?, block("carry y")?, block("carry z")?],
            carry_centre: block("carry centre")?,
        };

        let run = |kernel: usize, buffers: &[&wgpu::Buffer]| -> Result<Run, GasError> {
            let k = kernels.get(kernel).ok_or_else(|| GasError::Invalid("a gas kernel is missing".into()))?;
            Ok(Run { kernel, bind: k.bind(&gpu, buffers)? })
        };
        let f = &fields;
        let [u, v, w] = &f.vel;
        // Carry `from` along the velocity into `to`, with the parameters `block`.
        let carry = |block: &wgpu::Buffer, from: &wgpu::Buffer, to: &wgpu::Buffer| -> Result<Carry, GasError> {
            Ok(Carry {
                forward: run(ADVECT_FORWARD, &[block, kind, u, v, w, from, &f.forward])?,
                correct: run(ADVECT_CORRECT, &[block, kind, u, v, w, from, &f.forward, to])?,
            })
        };
        let mut carry_velocity = Vec::with_capacity(3);
        let mut carry_reflected = Vec::with_capacity(3);
        let mut reflect = Vec::with_capacity(3);
        for c in 0..3 {
            let (Some(block), Some(vel), Some(out), Some(before)) = (blocks.carry_vel.get(c), f.vel.get(c), f.vel_out.get(c), f.vel_before.get(c)) else {
                continue;
            };
            carry_velocity.push(carry(block, vel, out)?);
            carry_reflected.push(carry(block, before, out)?);
            reflect.push(run(REFLECT, &[&blocks.step, vel, before])?);
        }
        let carry_centre = vec![
            carry(&blocks.carry_centre, &f.smoke, &f.carried)?,
            carry(&blocks.carry_centre, &f.heat, &f.carried)?,
            carry(&blocks.carry_centre, &f.fuel, &f.carried)?,
        ];

        let mut stage_kernel = None;
        let mut stage_run = None;
        if let Some(stage) = &stage {
            let label = format!("opensmoke stage {}", stage.label);
            let kernel = gpu.kernel(&label, &stage.source, &stage.entry, &STAGE_BINDS)?;
            let mut values = stage.params;
            for v in &mut values {
                if !v.is_finite() {
                    *v = 0.0;
                }
            }
            let stage_params = gpu.uniform(&label, &values)?;
            let bind = kernel.bind(&gpu, &[&blocks.step, &stage_params, kind, &f.heat, &f.fuel, &f.smoke, &f.flame, &f.made])?;
            stage_run = Some(Run { kernel: STAGE, bind });
            stage_kernel = Some(kernel);
        }

        let runs = Runs {
            emit: run(EMIT, &[&blocks.step, kind, &f.source, &f.smoke, &f.heat, &f.fuel])?,
            emit_velocity: run(EMIT_VELOCITY, &[&blocks.step, kind, &f.source_velocity, u, v, w])?,
            stage: stage_run,
            curl: run(CURL, &[&blocks.part, u, v, w, &f.curl])?,
            cell_force: run(CELL_FORCE, &[&blocks.part, kind, &f.curl, &f.smoke, &f.heat, &f.force])?,
            forces: run(FORCES, &[&blocks.part, kind, &f.smoke, &f.heat, &f.force, u, v, w])?,
            divergence: run(DIVERGENCE, &[&blocks.step, kind, u, v, w, &f.made, rhs])?,
            gradient: run(GRADIENT, &[&blocks.step, kind, pressure, u, v, w])?,
            carry_velocity,
            carry_reflected,
            carry_centre,
            reflect,
            settle: run(SETTLE, &[&blocks.step, kind, &f.smoke, &f.heat, &f.fuel])?,
        };
        if let Some(kernel) = stage_kernel {
            kernels.push(kernel);
        }

        let mut solver = GasSolver { gpu, domain, settings, multigrid, kernels, fields, blocks, runs, pushes: false, time: 0.0, steps: 0, seed: 0 };
        let open = solver.settings.open;
        solver.set_kinds(&box_kinds(dims, open))?;
        solver.reset(0);
        Ok(solver)
    }

    pub fn domain(&self) -> &Domain {
        &self.domain
    }

    pub fn settings(&self) -> &GasSettings {
        &self.settings
    }

    /// Seconds simulated since the last reset.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// The adapter the gas runs on, for reports.
    pub fn adapter(&self) -> String {
        format!("{} ({})", self.gpu.adapter, self.gpu.backend)
    }

    /// The kind of every cell, ghost border included (see [`opengrid::box_kinds`]): where the
    /// obstacles are and which sides are open.
    pub fn set_kinds(&mut self, kinds: &[u32]) -> Result<(), GasError> {
        let dims = self.domain.dims;
        if kinds.len() != dims.cells() {
            return Err(GasError::Grid(opengrid::GridError::WrongLength { cells: dims.cells(), given: kinds.len() }));
        }
        let mut kinds = kinds.to_vec();
        sanitize_kinds(dims, &mut kinds);
        if let Some(buffer) = self.multigrid.kinds() {
            self.gpu.write(buffer, &kinds);
        }
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("opensmoke kinds") });
        self.multigrid.encode_coarsen(&mut enc);
        self.gpu.queue.submit([enc.finish()]);
        Ok(())
    }

    /// Replace the sources (see [`crate::rasterize`]).
    pub fn set_sources(&mut self, sources: &Sources) -> Result<(), GasError> {
        let n = self.domain.dims.cells();
        if sources.rates.len() != n || sources.velocity.len() != n || sources.made.len() != n {
            return Err(GasError::Grid(opengrid::GridError::WrongLength {
                cells: n,
                given: sources.rates.len().min(sources.velocity.len()).min(sources.made.len()),
            }));
        }
        self.gpu.write(&self.fields.source, &sources.rates);
        self.gpu.write(&self.fields.source_velocity, &sources.velocity);
        if self.runs.stage.is_none() {
            self.gpu.write(&self.fields.made, &sources.made);
        }
        self.pushes = sources.pushes;
        Ok(())
    }

    /// Back to rest: still air at the ambient temperature, no smoke. The seed picks the
    /// turbulence and the flicker.
    pub fn reset(&mut self, seed: u64) {
        let f = &self.fields;
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("opensmoke reset") });
        for buffer in f.vel.iter().chain(&f.vel_out).chain(&f.vel_before).chain([&f.smoke, &f.fuel, &f.flame, &f.forward, &f.carried, &f.curl, &f.force]) {
            enc.clear_buffer(buffer, 0, None);
        }
        // Without a stage the gas made is the sources' own and stays, like them.
        if self.runs.stage.is_some() {
            enc.clear_buffer(&f.made, 0, None);
        }
        self.gpu.queue.submit([enc.finish()]);
        self.gpu.write(&f.heat, &vec![self.settings.ambient; self.domain.dims.cells()]);
        self.time = 0.0;
        self.steps = 0;
        // Kept small enough to be exact as a float in the shader.
        self.seed = ((seed ^ (seed >> 32)) as u32) & 0xFFFF;
    }

    fn params(&self, dt: f32, carry: [f32; 4]) -> Params {
        let s = &self.settings;
        let d = self.domain.dims;
        Params {
            dims: [d.nx, d.ny, d.nz, self.steps],
            grid: [self.domain.cell, dt, self.time, self.seed as f32],
            lift: [s.gravity * s.buoyancy / s.ambient, s.weight, s.ambient, s.vorticity],
            swirl: [s.turbulence, 1.0 / s.turbulence_size, s.turbulence_rate, 0.2],
            fade: [s.smoke_fade, s.cooling, s.radiative_cooling, s.hottest],
            wind: [s.wind[0], s.wind[1], s.wind[2], s.wind_drag],
            carry,
            limits: [s.fastest, 100.0, if s.sharp_advection { 1.0 } else { 0.0 }, s.still_air],
            detail: [s.turbulence_octaves as f32, s.turbulence_gain, s.source_heating, 0.0],
        }
    }

    fn pass<'a>(enc: &'a mut wgpu::CommandEncoder, label: &'static str) -> wgpu::ComputePass<'a> {
        enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: None })
    }

    fn run(&self, pass: &mut wgpu::ComputePass<'_>, run: &Run) {
        if let Some(kernel) = self.kernels.get(run.kernel) {
            kernel.run(pass, &run.bind, self.domain.dims.groups());
        }
    }

    /// Carry fields along the velocity: each of `carries` in turn, its result copied over
    /// `targets`' buffer of the same position.
    fn encode_carry(&self, enc: &mut wgpu::CommandEncoder, carries: &[Carry], results: &[&wgpu::Buffer], targets: &[&wgpu::Buffer], together: bool) {
        let bytes = self.domain.dims.cells() as u64 * 4;
        if together {
            // Velocity components: all three are carried along the old velocity, then replaced.
            {
                let mut pass = Self::pass(enc, "opensmoke carry velocity");
                for carry in carries {
                    self.run(&mut pass, &carry.forward);
                    self.run(&mut pass, &carry.correct);
                }
            }
            for (result, target) in results.iter().zip(targets) {
                enc.copy_buffer_to_buffer(result, 0, target, 0, bytes);
            }
        } else {
            // Fields that share one scratch buffer: one at a time.
            for ((carry, result), target) in carries.iter().zip(results).zip(targets) {
                {
                    let mut pass = Self::pass(enc, "opensmoke carry");
                    self.run(&mut pass, &carry.forward);
                    self.run(&mut pass, &carry.correct);
                }
                enc.copy_buffer_to_buffer(result, 0, target, 0, bytes);
            }
        }
    }

    fn encode_forces(&self, enc: &mut wgpu::CommandEncoder) {
        let mut pass = Self::pass(enc, "opensmoke forces");
        self.run(&mut pass, &self.runs.curl);
        self.run(&mut pass, &self.runs.cell_force);
        self.run(&mut pass, &self.runs.forces);
    }

    fn encode_project(&self, enc: &mut wgpu::CommandEncoder) {
        {
            let mut pass = Self::pass(enc, "opensmoke divergence");
            self.run(&mut pass, &self.runs.divergence);
        }
        self.multigrid.encode_solve(enc, self.settings.cycles);
        let mut pass = Self::pass(enc, "opensmoke gradient");
        self.run(&mut pass, &self.runs.gradient);
    }

    /// Advance the gas by `dt` seconds (clamped to a millisecond up to a quarter second).
    pub fn step(&mut self, dt: f32) -> Result<(), GasError> {
        if !dt.is_finite() || dt <= 0.0 {
            return Err(GasError::Invalid("the time step must be a finite number above zero".into()));
        }
        let dt = dt.clamp(1e-4, 0.25);
        let part = if self.settings.reflection { dt * 0.5 } else { dt };
        self.gpu.write(&self.blocks.step, &[self.params(dt, [0.5, 0.5, 0.5, -1.0])]);
        self.gpu.write(&self.blocks.part, &[self.params(part, [0.5, 0.5, 0.5, -1.0])]);
        let offsets = [[0.0, 0.5, 0.5, 0.0], [0.5, 0.0, 0.5, 1.0], [0.5, 0.5, 0.0, 2.0]];
        for (block, offset) in self.blocks.carry_vel.iter().zip(offsets) {
            self.gpu.write(block, &[self.params(part, offset)]);
        }
        self.gpu.write(&self.blocks.carry_centre, &[self.params(dt, [0.5, 0.5, 0.5, -1.0])]);

        let f = &self.fields;
        let bytes = self.domain.dims.cells() as u64 * 4;
        let vel: Vec<&wgpu::Buffer> = f.vel.iter().collect();
        let vel_out: Vec<&wgpu::Buffer> = f.vel_out.iter().collect();
        let scratch = [&f.carried, &f.carried, &f.carried];
        let centre = [&f.smoke, &f.heat, &f.fuel];
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("opensmoke step") });
        {
            let mut pass = Self::pass(&mut enc, "opensmoke sources");
            self.run(&mut pass, &self.runs.emit);
            if self.pushes {
                self.run(&mut pass, &self.runs.emit_velocity);
            }
            if let Some(stage) = &self.runs.stage {
                self.run(&mut pass, stage);
            }
        }
        self.encode_carry(&mut enc, &self.runs.carry_velocity, &vel_out, &vel, true);
        self.encode_forces(&mut enc);
        if self.settings.reflection {
            for (now, before) in f.vel.iter().zip(&f.vel_before) {
                enc.copy_buffer_to_buffer(now, 0, before, 0, bytes);
            }
            self.encode_project(&mut enc);
            self.encode_carry(&mut enc, &self.runs.carry_centre, &scratch, &centre, false);
            {
                let mut pass = Self::pass(&mut enc, "opensmoke reflect");
                for reflect in &self.runs.reflect {
                    self.run(&mut pass, reflect);
                }
            }
            self.encode_carry(&mut enc, &self.runs.carry_reflected, &vel_out, &vel, true);
            self.encode_forces(&mut enc);
            self.encode_project(&mut enc);
        } else {
            self.encode_project(&mut enc);
            self.encode_carry(&mut enc, &self.runs.carry_centre, &scratch, &centre, false);
        }
        {
            let mut pass = Self::pass(&mut enc, "opensmoke settle");
            self.run(&mut pass, &self.runs.settle);
        }
        self.gpu.queue.submit([enc.finish()]);
        self.time += dt;
        self.steps = self.steps.wrapping_add(1);
        Ok(())
    }

    /// Wait until every step asked for so far has run.
    pub fn finish(&self) -> Result<(), GasError> {
        Ok(self.gpu.finish()?)
    }

    /// Advance by `seconds` in `substeps` equal steps (1 to 64).
    pub fn advance(&mut self, seconds: f32, substeps: u32) -> Result<(), GasError> {
        let substeps = substeps.clamp(1, 64);
        for _ in 0..substeps {
            self.step(seconds / substeps as f32)?;
        }
        Ok(())
    }

    fn buffer(&self, field: Field) -> &wgpu::Buffer {
        let f = &self.fields;
        match field {
            Field::Smoke => &f.smoke,
            Field::Temperature => &f.heat,
            Field::Fuel => &f.fuel,
            Field::Flame => &f.flame,
            Field::VelocityX => &f.vel[0],
            Field::VelocityY => &f.vel[1],
            Field::VelocityZ => &f.vel[2],
        }
    }

    /// One field over the whole grid, ghost border included. Blocks until the GPU is done.
    pub fn read_field(&self, field: Field) -> Result<Vec<f32>, GasError> {
        Ok(self.gpu.read(self.buffer(field), self.domain.dims.cells())?)
    }

    /// The buffers one step hands to the next; the others are worked out anew in every step.
    fn lasting(&self) -> [&wgpu::Buffer; 8] {
        let f = &self.fields;
        [&f.vel[0], &f.vel[1], &f.vel[2], &f.smoke, &f.heat, &f.fuel, &f.flame, &f.made]
    }

    /// The gas as it stands, to go on from later. Blocks until the GPU is done.
    pub fn state(&self) -> Result<GasState, GasError> {
        let n = self.domain.dims.cells();
        let fields = self.lasting().iter().map(|b| Ok(self.gpu.read(b, n)?)).collect::<Result<_, GasError>>()?;
        Ok(GasState { time: self.time, steps: self.steps, fields })
    }

    /// Stand where `state` was taken: a solver with the same domain, settings, sources and seed
    /// goes on exactly as that one did.
    pub fn restore(&mut self, state: &GasState) -> Result<(), GasError> {
        let n = self.domain.dims.cells();
        let buffers = self.lasting();
        if state.fields.len() != buffers.len() {
            return Err(GasError::Invalid(format!("a gas has {} fields, the state holds {}", buffers.len(), state.fields.len())));
        }
        if let Some(f) = state.fields.iter().find(|f| f.len() != n) {
            return Err(GasError::Grid(opengrid::GridError::WrongLength { cells: n, given: f.len() }));
        }
        if !state.time.is_finite() || state.fields.iter().flatten().any(|v| !v.is_finite()) {
            return Err(GasError::Invalid("the state holds values that are not numbers".into()));
        }
        for (buffer, values) in buffers.iter().zip(&state.fields) {
            self.gpu.write(buffer, values);
        }
        self.time = state.time;
        self.steps = state.steps;
        Ok(())
    }

    /// Replace one field over the whole grid, ghost border included. Values that are not
    /// numbers become zero.
    pub fn write_field(&mut self, field: Field, values: &[f32]) -> Result<(), GasError> {
        let n = self.domain.dims.cells();
        if values.len() != n {
            return Err(GasError::Grid(opengrid::GridError::WrongLength { cells: n, given: values.len() }));
        }
        let clean: Vec<f32> = values.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
        self.gpu.write(self.buffer(field), &clean);
        Ok(())
    }

    /// The interior of a whole-grid field.
    fn interior(&self, whole: &[f32]) -> Vec<f32> {
        let d = self.domain.dims;
        let [ix, iy, iz] = d.interior();
        let mut out = Vec::with_capacity(ix as usize * iy as usize * iz as usize);
        for k in 1..=iz {
            for j in 1..=iy {
                let start = d.index(1, j, k);
                match whole.get(start..start + ix as usize) {
                    Some(row) => out.extend_from_slice(row),
                    None => out.resize(out.len() + ix as usize, 0.0),
                }
            }
        }
        out
    }

    /// The gas as it is now. Blocks until the GPU is done.
    pub fn read_frame(&self) -> Result<GasFrame, GasError> {
        let smoke = self.interior(&self.read_field(Field::Smoke)?);
        let temperature = self.interior(&self.read_field(Field::Temperature)?);
        let flame = self.interior(&self.read_field(Field::Flame)?);
        Ok(GasFrame { dims: self.domain.interior(), smoke, temperature, flame })
    }

    /// The largest divergence of the velocity over the gas, 1/s, with the gas the reaction
    /// makes taken off. Blocks until the GPU is done.
    pub fn max_divergence(&self) -> Result<f32, GasError> {
        let Some(rhs) = self.multigrid.rhs() else { return Ok(0.0) };
        let mut enc = self.gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("opensmoke divergence") });
        {
            let mut pass = Self::pass(&mut enc, "opensmoke divergence");
            self.run(&mut pass, &self.runs.divergence);
        }
        self.gpu.queue.submit([enc.finish()]);
        let b: Vec<f32> = self.gpu.read(rhs, self.domain.dims.cells())?;
        let h2 = self.domain.cell * self.domain.cell;
        Ok(b.iter().fold(0.0f32, |m, v| m.max(v.abs())) / h2)
    }
}
