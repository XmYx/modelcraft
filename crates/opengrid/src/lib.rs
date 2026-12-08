//! The grid kernel shared by the gas engine (`opensmoke`, `openfire`) and the liquid engine
//! (`openwater`), with no scene, file or UI dependency.
//!
//! - [`Dims`]: a box of cells with a one-cell ghost border. The border carries the walls: a ghost
//!   cell is [`SOLID`] (a closed wall) or [`AIR`] (an open side at zero pressure), so no kernel
//!   needs a special case at the edge of the domain. Interior cells are [`FLUID`], [`SOLID`]
//!   (an obstacle) or [`AIR`] (above a liquid's surface).
//! - [`gpu`]: a device without a window, storage buffers, compute kernels whose shader and
//!   layout errors come back as values, and readback.
//! - [`poisson`]: the pressure equation solved by geometric multigrid on the CPU. This is the
//!   reference the GPU solver is tested against and the path machines without a GPU use.
//! - [`poisson_gpu`]: the same solver as WGSL compute kernels.
//!
//! Sizes are capped before anything is allocated ([`MAX_INTERIOR`], [`MAX_CELLS`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod gpu;
pub mod poisson;
pub mod poisson_gpu;

use serde::{Deserialize, Serialize};

/// A cell the fluid fills: it has a pressure.
pub const FLUID: u32 = 0;
/// A wall or an obstacle: nothing flows through its faces.
pub const SOLID: u32 = 1;
/// Free air at zero pressure: an open side of a gas domain, or the space above a liquid.
pub const AIR: u32 = 2;

/// Most interior cells along one side.
pub const MAX_INTERIOR: u32 = 512;
/// Most cells one grid holds, ghosts included.
pub const MAX_CELLS: u64 = 48_000_000;
/// Most multigrid levels.
pub const MAX_LEVELS: usize = 10;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GridError {
    #[error("a grid of {0}×{1}×{2} cells is outside 2..={MAX_INTERIOR} per side or holds more than {MAX_CELLS} cells")]
    BadSize(u32, u32, u32),
    #[error("a grid of {cells} cells was given {given} values")]
    WrongLength { cells: usize, given: usize },
}

/// The size of a grid, ghost border included: `nx × ny × nz` cells of which the outermost layer
/// on every side is the border. Cells are stored x fastest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dims {
    pub nx: u32,
    pub ny: u32,
    pub nz: u32,
}

impl Dims {
    /// A grid with `interior` cells inside its border.
    pub fn with_interior(interior: [u32; 3]) -> Result<Dims, GridError> {
        let bad = GridError::BadSize(interior[0], interior[1], interior[2]);
        if interior.iter().any(|n| *n < 2 || *n > MAX_INTERIOR) {
            return Err(bad);
        }
        let dims = Dims { nx: interior[0] + 2, ny: interior[1] + 2, nz: interior[2] + 2 };
        if dims.cell_count() > MAX_CELLS { Err(bad) } else { Ok(dims) }
    }

    pub fn interior(&self) -> [u32; 3] {
        [self.nx.saturating_sub(2), self.ny.saturating_sub(2), self.nz.saturating_sub(2)]
    }

    fn cell_count(&self) -> u64 {
        u64::from(self.nx) * u64::from(self.ny) * u64::from(self.nz)
    }

    /// Cells in the grid, ghosts included.
    pub fn cells(&self) -> usize {
        self.cell_count() as usize
    }

    pub fn index(&self, i: u32, j: u32, k: u32) -> usize {
        (k as usize * self.ny as usize + j as usize) * self.nx as usize + i as usize
    }

    /// Whether `(i, j, k)` is inside the border.
    pub fn is_interior(&self, i: u32, j: u32, k: u32) -> bool {
        i >= 1 && j >= 1 && k >= 1 && i + 1 < self.nx && j + 1 < self.ny && k + 1 < self.nz
    }

    pub fn as_array(&self) -> [u32; 3] {
        [self.nx, self.ny, self.nz]
    }

    /// Workgroups of 4 × 4 × 4 that cover the grid.
    pub fn groups(&self) -> [u32; 3] {
        [self.nx.div_ceil(4), self.ny.div_ceil(4), self.nz.div_ceil(4)]
    }

    /// The grid one multigrid level coarser: the interior halved, the border kept. `None` when a
    /// side is odd or would fall under two cells.
    pub fn coarser(&self) -> Option<Dims> {
        let n = self.interior();
        if n.iter().any(|s| !s.is_multiple_of(2) || *s < 4) {
            return None;
        }
        Some(Dims { nx: n[0] / 2 + 2, ny: n[1] / 2 + 2, nz: n[2] / 2 + 2 })
    }

    /// This grid and every coarser one, finest first.
    pub fn levels(&self) -> Vec<Dims> {
        let mut out = vec![*self];
        while out.len() < MAX_LEVELS {
            let Some(next) = out.last().and_then(Dims::coarser) else { break };
            out.push(next);
        }
        out
    }
}

/// Which sides of a box are open to the air: `[-x, +x, -y, +y, -z, +z]`.
pub type OpenSides = [bool; 6];

/// The cell kinds of an empty box: every interior cell is fluid, and the border is air on the
/// open sides and solid on the closed ones.
pub fn box_kinds(dims: Dims, open: OpenSides) -> Vec<u32> {
    let mut kinds = vec![FLUID; dims.cells()];
    let wall = |is_open: bool| if is_open { AIR } else { SOLID };
    for k in 0..dims.nz {
        for j in 0..dims.ny {
            for i in 0..dims.nx {
                if dims.is_interior(i, j, k) {
                    continue;
                }
                // A border cell on an edge or a corner touches no interior face; the vertical
                // sides win there so the choice is the same everywhere.
                let kind = if j == 0 {
                    wall(open[2])
                } else if j + 1 == dims.ny {
                    wall(open[3])
                } else if i == 0 {
                    wall(open[0])
                } else if i + 1 == dims.nx {
                    wall(open[1])
                } else if k == 0 {
                    wall(open[4])
                } else {
                    wall(open[5])
                };
                if let Some(slot) = kinds.get_mut(dims.index(i, j, k)) {
                    *slot = kind;
                }
            }
        }
    }
    kinds
}

/// Make `kinds` safe for the solvers: unknown values become solid, and a border cell is never
/// fluid (a fluid cell must have all six neighbours).
pub fn sanitize_kinds(dims: Dims, kinds: &mut [u32]) {
    for k in 0..dims.nz {
        for j in 0..dims.ny {
            for i in 0..dims.nx {
                let Some(slot) = kinds.get_mut(dims.index(i, j, k)) else { continue };
                if *slot > AIR || (*slot == FLUID && !dims.is_interior(i, j, k)) {
                    *slot = SOLID;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
