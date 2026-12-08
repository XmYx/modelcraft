//! The pressure equation on a grid of cell kinds, solved by geometric multigrid on the CPU.
//!
//! The unknown is one pressure per [`FLUID`] cell. For a fluid cell `c` with face neighbours `n`:
//!
//! ```text
//! Σ over n that are not solid of (p_c − p_n) = b_c,   with p_n = −p_c where n is air
//! ```
//!
//! which is the seven-point Laplacian with no flow through solid faces (a Neumann condition) and
//! zero pressure on the face between a fluid cell and an air cell (a Dirichlet condition: the
//! air cell mirrors its neighbour), multiplied by `−h²`. A caller that wants `∇²q = d` passes
//! `b = −h² d`, and takes the pressure gradient across a fluid-air face as `2 p_c / h`.
//!
//! The zero is put on the face, not at the air cell's centre, because a face is at the same
//! place on every level of the hierarchy below: with the zero at cell centres the open side of
//! a box moves outward by half a cell per level, the coarse grids solve a different problem
//! and the cycle stalls near 0.9 per pass (measured before this was changed).
//!
//! The solver is a V-cycle (Brandt, "Multi-level adaptive solutions to boundary-value problems",
//! 1977; Trottenberg, Oosterlee and Schüller, "Multigrid", 2001): red-black Gauss–Seidel
//! smoothing, the residual averaged onto a grid of half the resolution, that grid solved the
//! same way, and its correction interpolated back trilinearly. The ghost border is kept one
//! cell thick on every level, so walls and open sides stay where they are; inside, a coarse
//! cell is air if any of its eight cells is air, else fluid if any is fluid, else solid (the
//! rule of McAdams, Sifakis and Teran, "A parallel multigrid Poisson solver for fluids
//! simulation on large grids", 2010).
//!
//! Every function here has a WGSL twin in `poisson.wgsl` that does the same arithmetic in the
//! same order; the tests compare the two.

use crate::{AIR, Dims, FLUID, GridError, SOLID, sanitize_kinds};

/// One level of the hierarchy.
#[derive(Clone, Debug)]
pub struct Level {
    pub dims: Dims,
    pub kind: Vec<u32>,
    /// The pressure (on coarser levels, the correction).
    pub p: Vec<f32>,
    /// The right-hand side.
    pub b: Vec<f32>,
    /// The residual `b − A p`.
    pub r: Vec<f32>,
}

impl Level {
    fn new(dims: Dims) -> Level {
        let n = dims.cells();
        Level { dims, kind: vec![SOLID; n], p: vec![0.0; n], b: vec![0.0; n], r: vec![0.0; n] }
    }

    /// The sum of the fluid neighbours' pressures and the diagonal (one per fluid neighbour, two
    /// per air neighbour, whose mirrored pressure adds the cell's own again), for the interior
    /// cell at index `c`.
    fn stencil(&self, c: usize) -> (f32, f32) {
        let (sx, sy) = (1usize, self.dims.nx as usize);
        let sz = sy * self.dims.ny as usize;
        let (mut sum, mut diag) = (0.0f32, 0.0f32);
        for n in [c.wrapping_sub(sx), c + sx, c.wrapping_sub(sy), c + sy, c.wrapping_sub(sz), c + sz] {
            let kind = self.kind.get(n).copied().unwrap_or(SOLID);
            if kind == FLUID {
                diag += 1.0;
                sum += self.p.get(n).copied().unwrap_or(0.0);
            } else if kind != SOLID {
                diag += 2.0;
            }
        }
        (sum, diag)
    }

    /// One Gauss–Seidel half-sweep over the fluid cells whose `i + j + k` has this `parity`.
    pub fn smooth(&mut self, parity: u32, omega: f32) {
        let d = self.dims;
        for k in 1..d.nz.saturating_sub(1) {
            for j in 1..d.ny.saturating_sub(1) {
                for i in 1..d.nx.saturating_sub(1) {
                    if (i + j + k) & 1 != parity {
                        continue;
                    }
                    let c = d.index(i, j, k);
                    if self.kind.get(c).copied() != Some(FLUID) {
                        continue;
                    }
                    let (sum, diag) = self.stencil(c);
                    let (Some(b), Some(old)) = (self.b.get(c).copied(), self.p.get(c).copied()) else { continue };
                    let new = if diag > 0.0 { old + omega * ((b + sum) / diag - old) } else { 0.0 };
                    if let Some(p) = self.p.get_mut(c) {
                        *p = new;
                    }
                }
            }
        }
    }

    /// Fill the residual `r = b − A p` (zero outside the fluid).
    pub fn residual(&mut self) {
        let d = self.dims;
        for k in 0..d.nz {
            for j in 0..d.ny {
                for i in 0..d.nx {
                    let c = d.index(i, j, k);
                    let mut out = 0.0;
                    if d.is_interior(i, j, k) && self.kind.get(c).copied() == Some(FLUID) {
                        let (sum, diag) = self.stencil(c);
                        out = self.b.get(c).copied().unwrap_or(0.0) - (diag * self.p.get(c).copied().unwrap_or(0.0) - sum);
                    }
                    if let Some(r) = self.r.get_mut(c) {
                        *r = out;
                    }
                }
            }
        }
    }

    /// The largest residual, by magnitude (call [`Level::residual`] first).
    pub fn residual_max(&self) -> f32 {
        self.r.iter().fold(0.0f32, |m, r| m.max(r.abs()))
    }
}

/// Along one axis, the first fine cell under coarse cell `c` and how many there are: the border
/// maps to the border, an interior cell to two interior cells.
fn children(c: u32, coarse: u32, fine: u32) -> (u32, u32) {
    if c == 0 {
        (0, 1)
    } else if c + 1 == coarse {
        (fine.saturating_sub(1), 1)
    } else {
        (2 * c - 1, 2)
    }
}

/// The kinds of the coarse grid from the fine one.
pub fn coarsen_kind(fine: &Level, coarse: &mut Level) {
    let (f, c) = (fine.dims, coarse.dims);
    for k in 0..c.nz {
        for j in 0..c.ny {
            for i in 0..c.nx {
                let ((x0, xn), (y0, yn), (z0, zn)) = (children(i, c.nx, f.nx), children(j, c.ny, f.ny), children(k, c.nz, f.nz));
                let (mut air, mut fluid) = (false, false);
                for z in z0..z0 + zn {
                    for y in y0..y0 + yn {
                        for x in x0..x0 + xn {
                            match fine.kind.get(f.index(x, y, z)).copied() {
                                Some(AIR) => air = true,
                                Some(FLUID) => fluid = true,
                                _ => {}
                            }
                        }
                    }
                }
                if let Some(slot) = coarse.kind.get_mut(c.index(i, j, k)) {
                    *slot = if air {
                        AIR
                    } else if fluid {
                        FLUID
                    } else {
                        SOLID
                    };
                }
            }
        }
    }
}

/// The fine residual onto the coarse right-hand side; the coarse correction starts at zero.
///
/// With both operators multiplied by their own `−h²`, the average of eight residuals times the
/// ratio of the squared spacings (four) is half their sum.
pub fn restrict(fine: &Level, coarse: &mut Level) {
    let (f, c) = (fine.dims, coarse.dims);
    for k in 0..c.nz {
        for j in 0..c.ny {
            for i in 0..c.nx {
                let at = c.index(i, j, k);
                let mut out = 0.0;
                if c.is_interior(i, j, k) && coarse.kind.get(at).copied() == Some(FLUID) {
                    let (x0, y0, z0) = (2 * i - 1, 2 * j - 1, 2 * k - 1);
                    for z in z0..z0 + 2 {
                        for y in y0..y0 + 2 {
                            for x in x0..x0 + 2 {
                                out += fine.r.get(f.index(x, y, z)).copied().unwrap_or(0.0);
                            }
                        }
                    }
                    out *= 0.5;
                }
                if let (Some(b), Some(p)) = (coarse.b.get_mut(at), coarse.p.get_mut(at)) {
                    *b = out;
                    *p = 0.0;
                }
            }
        }
    }
}

/// Add the coarse correction to the fine pressure, interpolated trilinearly between the eight
/// nearest coarse cell centres. A coarse air cell counts as the mirror of the fine cell's own
/// parent (zero on the face between them); a coarse solid cell counts as the parent itself,
/// which is what no flow through the wall means.
pub fn prolong(coarse: &Level, fine: &mut Level) {
    let (f, c) = (fine.dims, coarse.dims);
    for k in 1..f.nz.saturating_sub(1) {
        for j in 1..f.ny.saturating_sub(1) {
            for i in 1..f.nx.saturating_sub(1) {
                let at = f.index(i, j, k);
                if fine.kind.get(at).copied() != Some(FLUID) {
                    continue;
                }
                let parent = [i.div_ceil(2), j.div_ceil(2), k.div_ceil(2)];
                // An odd fine index is the lower of its parent's two cells: its other
                // neighbours are below.
                let toward = [i, j, k].map(|v| if v & 1 == 1 { -1i64 } else { 1i64 });
                let pc = c.index(parent[0], parent[1], parent[2]);
                let here = if coarse.kind.get(pc).copied() == Some(FLUID) { coarse.p.get(pc).copied().unwrap_or(0.0) } else { 0.0 };
                let mut acc = 0.0f32;
                for dz in 0..2i64 {
                    for dy in 0..2i64 {
                        for dx in 0..2i64 {
                            let q = [
                                (i64::from(parent[0]) + dx * toward[0]) as u32,
                                (i64::from(parent[1]) + dy * toward[1]) as u32,
                                (i64::from(parent[2]) + dz * toward[2]) as u32,
                            ];
                            let qc = c.index(q[0], q[1], q[2]);
                            let value = match coarse.kind.get(qc).copied() {
                                Some(FLUID) => coarse.p.get(qc).copied().unwrap_or(0.0),
                                Some(AIR) => -here,
                                _ => here,
                            };
                            let weight = (if dx == 1 { 0.25 } else { 0.75 }) * (if dy == 1 { 0.25 } else { 0.75 }) * (if dz == 1 { 0.25 } else { 0.75 });
                            acc += weight * value;
                        }
                    }
                }
                if let Some(p) = fine.p.get_mut(at) {
                    *p += acc;
                }
            }
        }
    }
}

/// How hard one V-cycle works.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cycle {
    /// Smoothing sweeps before going down a level, and after coming back up.
    pub pre: u32,
    pub post: u32,
    /// Sweeps on the coarsest level, which stand in for an exact solve.
    pub coarsest: u32,
    /// Relaxation weight of the smoother (1 is plain Gauss–Seidel).
    pub omega: f32,
}

impl Default for Cycle {
    fn default() -> Self {
        Cycle { pre: 2, post: 2, coarsest: 24, omega: 1.0 }
    }
}

impl Cycle {
    pub fn sanitized(self) -> Cycle {
        Cycle {
            pre: self.pre.clamp(1, 16),
            post: self.post.clamp(1, 16),
            coarsest: self.coarsest.clamp(1, 256),
            omega: if self.omega.is_finite() { self.omega.clamp(0.5, 1.9) } else { 1.0 },
        }
    }
}

/// The multigrid solver on the CPU.
#[derive(Clone, Debug)]
pub struct Multigrid {
    levels: Vec<Level>,
    pub cycle: Cycle,
}

impl Multigrid {
    /// A solver for a grid of `dims` whose cells are of these `kinds` (see [`crate::box_kinds`]).
    pub fn new(dims: Dims, kinds: &[u32]) -> Result<Multigrid, GridError> {
        let mut mg = Multigrid { levels: dims.levels().into_iter().map(Level::new).collect(), cycle: Cycle::default() };
        mg.set_kinds(kinds)?;
        Ok(mg)
    }

    /// Replace the cell kinds (obstacles moved, or a liquid's surface did).
    pub fn set_kinds(&mut self, kinds: &[u32]) -> Result<(), GridError> {
        let Some(top) = self.levels.first_mut() else { return Ok(()) };
        if kinds.len() != top.dims.cells() {
            return Err(GridError::WrongLength { cells: top.dims.cells(), given: kinds.len() });
        }
        top.kind.copy_from_slice(kinds);
        sanitize_kinds(top.dims, &mut top.kind);
        for l in 1..self.levels.len() {
            let (fine, coarse) = self.levels.split_at_mut(l);
            if let (Some(fine), Some(coarse)) = (fine.last(), coarse.first_mut()) {
                coarsen_kind(fine, coarse);
            }
        }
        Ok(())
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    pub fn level(&self, l: usize) -> Option<&Level> {
        self.levels.get(l)
    }

    /// Start a solve of `A p = b` from zero pressure.
    pub fn begin(&mut self, b: &[f32]) -> Result<(), GridError> {
        let Some(top) = self.levels.first_mut() else { return Ok(()) };
        if b.len() != top.dims.cells() {
            return Err(GridError::WrongLength { cells: top.dims.cells(), given: b.len() });
        }
        for (slot, v) in top.b.iter_mut().zip(b) {
            *slot = if v.is_finite() { *v } else { 0.0 };
        }
        top.p.iter_mut().for_each(|p| *p = 0.0);
        Ok(())
    }

    /// One V-cycle on the current pressure.
    pub fn v_cycle(&mut self) {
        let cycle = self.cycle.sanitized();
        let last = self.levels.len().saturating_sub(1);
        for l in 0..last {
            let (fine, coarse) = self.levels.split_at_mut(l + 1);
            let (Some(fine), Some(coarse)) = (fine.last_mut(), coarse.first_mut()) else { return };
            for _ in 0..cycle.pre {
                fine.smooth(0, cycle.omega);
                fine.smooth(1, cycle.omega);
            }
            fine.residual();
            restrict(fine, coarse);
        }
        if let Some(bottom) = self.levels.last_mut() {
            for _ in 0..cycle.coarsest {
                bottom.smooth(0, cycle.omega);
                bottom.smooth(1, cycle.omega);
            }
        }
        for l in (0..last).rev() {
            let (fine, coarse) = self.levels.split_at_mut(l + 1);
            let (Some(fine), Some(coarse)) = (fine.last_mut(), coarse.first()) else { return };
            prolong(coarse, fine);
            for _ in 0..cycle.post {
                fine.smooth(1, cycle.omega);
                fine.smooth(0, cycle.omega);
            }
        }
    }

    /// Solve `A p = b` with `cycles` V-cycles from zero and return the pressure.
    pub fn solve(&mut self, b: &[f32], cycles: u32) -> Result<&[f32], GridError> {
        self.begin(b)?;
        for _ in 0..cycles.min(64) {
            self.v_cycle();
        }
        Ok(self.pressure())
    }

    /// The pressure on the finest level.
    pub fn pressure(&self) -> &[f32] {
        self.levels.first().map(|l| l.p.as_slice()).unwrap_or(&[])
    }

    /// The largest residual of the finest level, recomputed.
    pub fn residual_max(&mut self) -> f32 {
        match self.levels.first_mut() {
            Some(top) => {
                top.residual();
                top.residual_max()
            }
            None => 0.0,
        }
    }
}
