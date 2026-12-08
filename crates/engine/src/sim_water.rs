//! Liquids on the GPU liquid solver (`openwater`), behind the same bake as the classic solver.
//!
//! - [`setup`] turns a liquid's settings, its source mesh and the scene's colliders into the
//!   solver's input: the particles that fill the mesh (the classic solver's own fill), a box of
//!   cells around them as far as the domain size reaches (and as large as the cell budget
//!   allows), with a floor at the ground plane, open sides, and the colliders marked as solid
//!   cells.
//! - [`WaterBake`] is the [`Solver`] the bake loop runs. It writes what the classic solver
//!   writes, one point per particle in a fixed order with gone particles as [`DEAD`], so the
//!   cache, its file, the surface mesher and the renderer do not know which solver made it.
//!
//! What the GPU solver does not do yet is said where it is refused: pouring from a surface,
//! and colliders that move during the bake (they are read at the start frame).

use std::sync::Arc;

use glam::Vec3;
use modelcraft_sim::cloth::ColliderMesh;
use modelcraft_sim::liquid::{LiquidSettings, LiquidSource, fill_points};
use modelcraft_sim::{DEAD, SimError, Solver, StepContext};
use openwater::liquid::{LiquidSettings as WaterSettings, LiquidSolver, Tank};
use openwater::opengrid::gpu::Gpu;
use openwater::opengrid::{SOLID, box_kinds};

/// Most cells of the box a baked liquid lives in.
pub(crate) const CELL_BUDGET: u64 = 3_000_000;
/// Most lattice points looked at when a collider is turned into solid cells.
const COLLIDER_POINTS: usize = 2_000_000;

/// The liquid solver's input for one liquid.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WaterSetup {
    pub tank: Tank,
    pub settings: WaterSettings,
    /// Where the liquid starts: the points that fill the source mesh.
    pub particles: Vec<Vec3>,
    /// What each cell is when empty, ghost border included.
    pub kinds: Vec<u32>,
}

fn invalid(m: impl Into<String>) -> SimError {
    SimError::Invalid(m.into())
}

/// The liquid solver's input: `s` are the liquid's settings, `positions` and `triangles` its
/// source mesh in world space, and `colliders` the meshes it runs into.
pub(crate) fn setup(s: &LiquidSettings, positions: &[Vec3], triangles: &[[u32; 3]], colliders: &[ColliderMesh]) -> Result<WaterSetup, SimError> {
    let mut s = s.clone();
    s.sanitize();
    if s.source == LiquidSource::Pour {
        return Err(invalid("the GPU solver fills a mesh; a liquid that pours from a surface needs the classic solver: switch the GPU solver off"));
    }
    let particles = fill_points(positions, triangles, s.spacing, s.capacity as usize)?;
    if particles.is_empty() {
        return Err(invalid("the mesh holds no liquid at this particle spacing: make the spacing smaller, or close the mesh"));
    }
    let (lo, hi) = particles.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    // Eight particles to a cell at rest.
    let cell = s.spacing * 2.0;
    // The floor is the ground plane when the liquid starts above it.
    let ground = s.ground.filter(|g| *g <= lo.y);
    let mut reach = s.domain.min(3.0 * (hi - lo).max_element() + 4.0 * cell);
    let tank = loop {
        let floor = ground.unwrap_or(lo.y - reach);
        let (from, to) = (Vec3::new(lo.x - reach, floor, lo.z - reach), Vec3::new(hi.x + reach, hi.y + reach * 0.5 + 4.0 * cell, hi.z + reach));
        let n = ((to - from) / cell).ceil().max(Vec3::splat(8.0));
        // Sides are rounded up to eights by the tank: count them as it will.
        let rounded = [n.x, n.y, n.z].map(|v| (v as u64).next_multiple_of(8));
        if n.is_finite() && rounded.iter().all(|v| *v <= u64::from(openwater::opengrid::MAX_INTERIOR)) && rounded.iter().product::<u64>() <= CELL_BUDGET {
            break Tank::new(from, cell, [n.x as u32, n.y as u32, n.z as u32]).map_err(|e| invalid(e.to_string()))?;
        }
        if reach <= cell {
            return Err(invalid("the liquid needs more cells than the GPU solver's grid holds at this particle spacing: make the spacing larger"));
        }
        reach = (reach * 0.8).max(cell);
    };
    let open = [true, true, ground.is_none(), true, true, true];
    let dims = tank.dims;
    let mut kinds = box_kinds(dims, open);
    let [ix, iy, iz] = tank.interior();
    for collider in colliders {
        // The lattice points inside the collider, two to a cell along each axis, mark the
        // cells they fall in.
        let inside = match fill_points(&collider.positions, &collider.triangles, cell * 0.5, COLLIDER_POINTS) {
            Ok(points) => points,
            Err(e) => {
                log::warn!("a collider is left out of the GPU liquid: {e}");
                continue;
            }
        };
        for p in inside {
            let c = ((p - tank.origin) / cell).floor();
            if c.cmpge(Vec3::ZERO).all()
                && c.x < ix as f32
                && c.y < iy as f32
                && c.z < iz as f32
                && let Some(kind) = kinds.get_mut(dims.index(c.x as u32 + 1, c.y as u32 + 1, c.z as u32 + 1))
            {
                *kind = SOLID;
            }
        }
    }
    let settings = WaterSettings { gravity: s.gravity, wall_friction: s.viscosity, open, cycles: s.iterations + 1, ..WaterSettings::default() };
    Ok(WaterSetup { tank, settings, particles, kinds })
}

/// A liquid ready to bake on the GPU.
pub(crate) struct WaterBake {
    solver: LiquidSolver,
    particles: Vec<Vec3>,
    /// The first error the GPU reported during the run, if any.
    failed: Option<String>,
}

impl WaterBake {
    pub fn new(setup: WaterSetup) -> Result<WaterBake, SimError> {
        let Some(gpu) = Gpu::new() else {
            return Err(invalid("the GPU solver needs a graphics adapter and this machine has none it can open: switch the GPU solver off to bake on the CPU"));
        };
        let mut solver = LiquidSolver::new(Arc::new(gpu), setup.tank, setup.settings, setup.particles.len()).map_err(|e| invalid(e.to_string()))?;
        solver.set_solids(&setup.kinds).map_err(|e| invalid(e.to_string()))?;
        Ok(WaterBake { solver, particles: setup.particles, failed: None })
    }
}

impl Solver for WaterBake {
    fn point_count(&self) -> usize {
        self.particles.len()
    }

    fn reset(&mut self, _seed: u64) {
        self.solver.clear();
        self.solver.add(&self.particles, Vec3::ZERO);
        self.failed = None;
    }

    fn step(&mut self, ctx: &StepContext) {
        if self.failed.is_none()
            && let Err(e) = self.solver.step(ctx.dt)
        {
            log::error!("the GPU liquid solver stopped: {e}");
            self.failed = Some(e.to_string());
        }
    }

    fn write_points(&self, out: &mut Vec<Vec3>) {
        out.clear();
        match self.solver.read_slots() {
            Ok(slots) => out.extend(slots.iter().map(|slot| slot.map(|drop| drop.position).unwrap_or(DEAD))),
            Err(e) => log::error!("the GPU liquid solver did not hand back a frame: {e}"),
        }
        // A particle that was never added (it started outside the box) or a frame that could
        // not be read is shown as gone.
        out.resize(self.particles.len(), DEAD);
    }

    fn allows_dead(&self) -> bool {
        true
    }
}
