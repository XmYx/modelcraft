//! The multigrid pressure solver of [`crate::poisson`] on the GPU.
//!
//! Every level keeps its grids in storage buffers, and one V-cycle is a fixed list of kernel
//! runs recorded into the caller's command encoder, so a solve costs no readback and can sit
//! between the caller's own kernels in one submission. The caller writes the finest level's
//! cell kinds and right-hand side (from the CPU, or with a kernel of its own) and reads the
//! pressure from [`GpuMultigrid::pressure`].

use bytemuck::{Pod, Zeroable};

use crate::Dims;
use crate::gpu::{Bind, Gpu, GpuError, Kernel};
use crate::poisson::Cycle;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LevelInfo {
    fine: [u32; 4],
    coarse: [u32; 4],
    weights: [f32; 4],
}

struct GpuLevel {
    dims: Dims,
    kind: wgpu::Buffer,
    p: wgpu::Buffer,
    b: wgpu::Buffer,
    r: wgpu::Buffer,
    /// The level's bind group for each red-black parity.
    binds: Vec<wgpu::BindGroup>,
    /// The size of the level below (its own size on the coarsest level).
    below: Dims,
}

/// The kernels, in the order of `BINDS`.
struct Kernels {
    smooth: Kernel,
    residual: Kernel,
    coarsen: Kernel,
    restrict: Kernel,
    prolong: Kernel,
}

const BINDS: [Bind; 8] = [Bind::Uniform, Bind::Read, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write, Bind::Write];

/// The multigrid solver on a GPU.
pub struct GpuMultigrid {
    levels: Vec<GpuLevel>,
    kernels: Kernels,
    cycle: Cycle,
}

impl GpuMultigrid {
    /// A solver for a grid of `dims`. The cell kinds start as all solid: write
    /// [`GpuMultigrid::kinds`] and record [`GpuMultigrid::encode_coarsen`] before the first solve.
    pub fn new(gpu: &Gpu, dims: Dims, cycle: Cycle) -> Result<GpuMultigrid, GpuError> {
        let cycle = cycle.sanitized();
        let source = include_str!("poisson.wgsl");
        let kernel = |entry: &str| gpu.kernel(&format!("opengrid {entry}"), source, entry, &BINDS);
        let kernels = Kernels {
            smooth: kernel("mg_smooth")?,
            residual: kernel("mg_residual")?,
            coarsen: kernel("mg_coarsen")?,
            restrict: kernel("mg_restrict")?,
            prolong: kernel("mg_prolong")?,
        };

        struct Grids {
            dims: Dims,
            kind: wgpu::Buffer,
            p: wgpu::Buffer,
            b: wgpu::Buffer,
            r: wgpu::Buffer,
        }
        let mut grids = Vec::new();
        for (l, dims) in dims.levels().into_iter().enumerate() {
            let n = dims.cells();
            let solid = vec![crate::SOLID; n];
            grids.push(Grids {
                dims,
                kind: gpu.storage_from(&format!("opengrid kind {l}"), &solid)?,
                p: gpu.storage(&format!("opengrid pressure {l}"), n)?,
                b: gpu.storage(&format!("opengrid rhs {l}"), n)?,
                r: gpu.storage(&format!("opengrid residual {l}"), n)?,
            });
        }
        // The coarsest level has no level below: its kernels never touch these.
        let spare = [gpu.storage("opengrid spare kind", 1)?, gpu.storage("opengrid spare pressure", 1)?, gpu.storage("opengrid spare rhs", 1)?];

        let mut binds = Vec::with_capacity(grids.len());
        for (l, g) in grids.iter().enumerate() {
            let below = grids.get(l + 1);
            let below_dims = below.map(|b| b.dims).unwrap_or(g.dims);
            let (ck, cp, cb) = match below {
                Some(b) => (&b.kind, &b.p, &b.b),
                None => (&spare[0], &spare[1], &spare[2]),
            };
            let mut pair = Vec::with_capacity(2);
            for parity in 0..2u32 {
                let info = LevelInfo {
                    fine: [g.dims.nx, g.dims.ny, g.dims.nz, parity],
                    coarse: [below_dims.nx, below_dims.ny, below_dims.nz, 0],
                    weights: [cycle.omega, 0.0, 0.0, 0.0],
                };
                let uniform = gpu.uniform(&format!("opengrid level {l}"), &info)?;
                pair.push(kernels.smooth.bind(gpu, &[&uniform, &g.kind, &g.p, &g.b, &g.r, ck, cp, cb])?);
            }
            binds.push((pair, below_dims));
        }
        let levels =
            grids.into_iter().zip(binds).map(|(g, (binds, below))| GpuLevel { dims: g.dims, kind: g.kind, p: g.p, b: g.b, r: g.r, binds, below }).collect();
        Ok(GpuMultigrid { levels, kernels, cycle })
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// The size of the finest grid.
    pub fn dims(&self) -> Option<Dims> {
        self.levels.first().map(|l| l.dims)
    }

    /// The finest level's cell kinds (`u32` per cell).
    pub fn kinds(&self) -> Option<&wgpu::Buffer> {
        self.levels.first().map(|l| &l.kind)
    }

    /// The finest level's right-hand side.
    pub fn rhs(&self) -> Option<&wgpu::Buffer> {
        self.levels.first().map(|l| &l.b)
    }

    /// The finest level's pressure.
    pub fn pressure(&self) -> Option<&wgpu::Buffer> {
        self.levels.first().map(|l| &l.p)
    }

    /// The finest level's residual, filled by [`GpuMultigrid::encode_residual`].
    pub fn residual(&self) -> Option<&wgpu::Buffer> {
        self.levels.first().map(|l| &l.r)
    }

    fn run(&self, pass: &mut wgpu::ComputePass<'_>, kernel: &Kernel, level: &GpuLevel, parity: usize, over_below: bool) {
        let Some(bind) = level.binds.get(parity) else { return };
        let dims = if over_below { level.below } else { level.dims };
        kernel.run(pass, bind, dims.groups());
    }

    /// Derive every coarser level's cell kinds from the finest. Record this whenever the
    /// finest kinds changed.
    pub fn encode_coarsen(&self, enc: &mut wgpu::CommandEncoder) {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("opengrid coarsen"), timestamp_writes: None });
        for level in self.levels.iter().take(self.levels.len().saturating_sub(1)) {
            self.run(&mut pass, &self.kernels.coarsen, level, 0, true);
        }
    }

    /// Solve `A p = rhs` with `cycles` V-cycles from zero pressure.
    pub fn encode_solve(&self, enc: &mut wgpu::CommandEncoder, cycles: u32) {
        let Some(top) = self.levels.first() else { return };
        enc.clear_buffer(&top.p, 0, None);
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("opengrid solve"), timestamp_writes: None });
        let last = self.levels.len().saturating_sub(1);
        let k = &self.kernels;
        for _ in 0..cycles.clamp(1, 64) {
            for level in self.levels.iter().take(last) {
                for _ in 0..self.cycle.pre {
                    self.run(&mut pass, &k.smooth, level, 0, false);
                    self.run(&mut pass, &k.smooth, level, 1, false);
                }
                self.run(&mut pass, &k.residual, level, 0, false);
                self.run(&mut pass, &k.restrict, level, 0, true);
            }
            if let Some(bottom) = self.levels.last() {
                for _ in 0..self.cycle.coarsest {
                    self.run(&mut pass, &k.smooth, bottom, 0, false);
                    self.run(&mut pass, &k.smooth, bottom, 1, false);
                }
            }
            for level in self.levels.iter().take(last).rev() {
                self.run(&mut pass, &k.prolong, level, 0, false);
                for _ in 0..self.cycle.post {
                    self.run(&mut pass, &k.smooth, level, 1, false);
                    self.run(&mut pass, &k.smooth, level, 0, false);
                }
            }
        }
    }

    /// Fill the finest level's residual from its current pressure.
    pub fn encode_residual(&self, enc: &mut wgpu::CommandEncoder) {
        let Some(top) = self.levels.first() else { return };
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("opengrid residual"), timestamp_writes: None });
        self.run(&mut pass, &self.kernels.residual, top, 0, false);
    }
}
