//! Smoke and fire simulations as participating media for the path tracer.
//!
//! A baked smoke simulation keeps, for each frame, one `(smoke, heat, flame)` value per cell of a
//! world-space grid (see `modelcraft_sim::smoke`). At the scene's frame each visible one becomes a
//! [`Medium`] filling the grid's box: the smoke amount is the density (scattering light of the smoke's
//! colour, grey by default, and absorbing the rest, scaled by the simulation's render density,
//! with its scatter direction), the flame amount is where it
//! glows (scaled by its glow), and the heat is its temperature, from a dull red at no heat to a
//! bright yellow-white at full heat, the glow coloured as a black body and at its brightest at full
//! heat. Both grids store cells x
//! fastest, so the cache's order is the medium's.
//!
//! Two things happen on the way when they are asked for:
//!
//! - **Motion blur.** With a shutter and a cache that kept the gas's velocity, each cell becomes
//!   the mean of what passes through it while the shutter is open ([`smear`]): fast flame turns
//!   into streaks along its motion, as on film. It is the light given off that is averaged, not
//!   the temperature, since a black body's brightness rises far faster than its temperature.
//! - **Firelight.** A flame that lights the scene is also a few hundred point lights that together
//!   give off what it does ([`fire_lights`]), so that surfaces and smoke around it sample it like
//!   any light. The medium says so ([`Medium::sampled`]) and paths do not count its glow twice.

use std::sync::Arc;

use craft_render_core::Light;
use craft_render_core::medium::{Field, Grid, Medium};
use craft_render_core::spectrum::blackbody_relative;
use glam::{Mat4, Vec3};
use modelcraft_scene::{ObjectId, ObjectKind, Scene, SimKind};
use modelcraft_sim::smoke::SmokeSettings;
use rayon::prelude::*;

/// Kelvin of a cell with no heat, and the rise at full heat (shared with the solvers, which
/// write their heat on this scale).
pub use modelcraft_sim::smoke::{COLD_K, HOT_RISE_K};
/// The temperature whose glow has the brightness the simulation's glow states: the hottest, so a
/// flame is never brighter than its glow and cooler flame is dimmer and redder (visible black-body
/// brightness falls far faster than temperature).
pub const REFERENCE_K: f32 = COLD_K + HOT_RISE_K;
/// Most lights one flame becomes.
pub const MAX_FIRE_LIGHTS: usize = 1024;
/// Most moments of the shutter a cell is averaged over.
const MAX_SMEAR_STEPS: f32 = 48.0;
/// Steps of the table of black-body light by heat.
const HEAT_STEPS: usize = 2048;

/// One smoke or fire as the renderer takes it.
pub struct Gas {
    pub id: ObjectId,
    pub medium: Medium,
    /// The lights its flame gives the scene (none when it does not light the scene).
    pub lights: Vec<Light>,
}

/// The light of a black body by heat (0 to 1), relative to full heat.
struct HeatLight(Vec<Vec3>);

impl HeatLight {
    fn new() -> HeatLight {
        HeatLight((0..=HEAT_STEPS).map(|i| Vec3::from(blackbody_relative(COLD_K + HOT_RISE_K * i as f32 / HEAT_STEPS as f32, REFERENCE_K))).collect())
    }

    fn at(&self, heat: f32) -> Vec3 {
        let i = (heat.clamp(0.0, 1.0) * HEAT_STEPS as f32).round() as usize;
        self.0.get(i).copied().unwrap_or(Vec3::ZERO)
    }

    /// Its brightness.
    fn luminance(&self, heat: f32) -> f32 {
        self.at(heat).dot(Vec3::new(0.2126, 0.7152, 0.0722)).max(0.0)
    }
}

fn smoke_color(settings: &SmokeSettings) -> Vec3 {
    // Channel by channel: a channel that is not a number scatters everything, as white smoke.
    Vec3::from(settings.smoke_color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 }))
}

/// Light scattered per metre at one unit of smoke: the render density, tinted by the smoke's
/// colour.
pub fn scattering(settings: &SmokeSettings) -> Vec3 {
    smoke_color(settings) * settings.render_density
}

/// Light absorbed per metre at one unit of smoke: whatever the colour does not scatter of the
/// same total, so a smoke's colour changes how dark it is, not how thick.
pub fn absorption(settings: &SmokeSettings) -> Vec3 {
    let total = settings.render_density * (1.0 + settings.smoke_absorption.max(0.0));
    (Vec3::splat(total) - scattering(settings)).max(Vec3::ZERO)
}

/// The gas averaged over an open shutter. `cells` are `(smoke, heat, flame)` on a grid of `size`
/// cells of side `cell`, `motion` their velocities (units per second), and the shutter is open
/// from `open` to `close` seconds around the frame. Each cell looks back and ahead along its own
/// velocity, as far as the gas travels in that time.
fn smear(size: [usize; 3], cell: f32, cells: &[Vec3], motion: &[Vec3], (open, close): (f32, f32), light: &HeatLight) -> Vec<Vec3> {
    let [nx, ny, nz] = size;
    if cells.len() != nx * ny * nz || motion.len() != cells.len() || cell <= 0.0 || nx == 0 || ny == 0 {
        return cells.to_vec();
    }
    // What can be averaged: smoke, the light given off, and heat weighted by that light.
    let parts: Vec<Vec3> = cells
        .par_iter()
        .map(|c| {
            let given = c.z * light.luminance(c.y);
            Vec3::new(c.x, given, given * c.y)
        })
        .collect();
    let voxel = |i: usize, j: usize, k: usize| parts.get(i + nx * (j + ny * k)).copied().unwrap_or(Vec3::ZERO);
    // Trilinear between cell centres; `p` is in cells, a centre at a whole number.
    let sample = |p: Vec3| -> Vec3 {
        let most = Vec3::new(nx as f32 - 1.0, ny as f32 - 1.0, nz as f32 - 1.0);
        if p.cmplt(Vec3::splat(-0.5)).any() || p.cmpgt(most + 0.5).any() {
            return Vec3::ZERO;
        }
        let p = p.clamp(Vec3::ZERO, most);
        let base = p.floor();
        let f = p - base;
        let (i, j, k) = (base.x as usize, base.y as usize, base.z as usize);
        let (i1, j1, k1) = ((i + 1).min(nx - 1), (j + 1).min(ny - 1), (k + 1).min(nz - 1));
        let row = |j: usize, k: usize| voxel(i, j, k).lerp(voxel(i1, j, k), f.x);
        row(j, k).lerp(row(j1, k), f.y).lerp(row(j, k1).lerp(row(j1, k1), f.y), f.z)
    };
    let span = close - open;
    (0..cells.len())
        .into_par_iter()
        .map(|c| {
            let at = Vec3::new((c % nx) as f32, ((c / nx) % ny) as f32, (c / (nx * ny)) as f32);
            let v = motion.get(c).copied().unwrap_or(Vec3::ZERO) / cell;
            let travel = v.length() * span;
            if !travel.is_finite() || travel < 0.05 {
                return cells.get(c).copied().unwrap_or(Vec3::ZERO);
            }
            let steps = travel.ceil().clamp(2.0, MAX_SMEAR_STEPS) as usize;
            let mut sum = Vec3::ZERO;
            for s in 0..steps {
                let t = open + span * (s as f32 + 0.5) / steps as f32;
                sum += sample(at - v * t);
            }
            let mean = sum / steps as f32;
            if mean.y <= 0.0 {
                return Vec3::new(mean.x, 0.0, 0.0);
            }
            let heat = mean.z / mean.y;
            let full = light.luminance(heat);
            Vec3::new(mean.x, heat, if full > 0.0 { mean.y / full } else { 0.0 })
        })
        .collect()
}

/// Point lights that together give off what a flame does. The grid is cut into blocks, as small as
/// [`MAX_FIRE_LIGHTS`] allows, and each block that glows is a light at the centre of its glow.
/// The gas itself still dims them on the way, as it dims the glow a camera sees.
fn fire_lights(grid: &modelcraft_sim::smoke::Grid, cells: &[Vec3], glow: f32, light: &HeatLight) -> Vec<Light> {
    let [nx, ny, nz] = grid.size;
    if cells.len() != nx * ny * nz || glow.is_nan() || glow <= 0.0 || nx == 0 || ny == 0 || nz == 0 {
        return Vec::new();
    }
    let volume = grid.cell * grid.cell * grid.cell;
    let mut side = 8usize;
    loop {
        let blocks = [nx.div_ceil(side), ny.div_ceil(side), nz.div_ceil(side)];
        // Per block: the light it gives off (radiance per length, times volume) and its middle.
        let lit: Vec<(Vec3, Vec3)> = (0..blocks[0] * blocks[1] * blocks[2])
            .into_par_iter()
            .filter_map(|b| {
                let (bi, bj, bk) = (b % blocks[0], (b / blocks[0]) % blocks[1], b / (blocks[0] * blocks[1]));
                let (mut sum, mut middle, mut weight) = (Vec3::ZERO, Vec3::ZERO, 0.0f32);
                for k in bk * side..((bk + 1) * side).min(nz) {
                    for j in bj * side..((bj + 1) * side).min(ny) {
                        for i in bi * side..((bi + 1) * side).min(nx) {
                            let c = cells.get(grid.index(i, j, k)).copied().unwrap_or(Vec3::ZERO);
                            if c.z > 0.0 {
                                let given = light.at(c.y) * c.z;
                                let w = given.element_sum();
                                sum += given;
                                middle += grid.centre(i, j, k) * w;
                                weight += w;
                            }
                        }
                    }
                }
                (weight > 0.0 && weight.is_finite()).then(|| (sum * volume * glow, middle / weight))
            })
            .collect();
        let brightest = lit.iter().map(|(p, _)| p.element_sum()).fold(0.0f32, f32::max);
        // Blocks a thousand times dimmer than the brightest are the flame's faint skin.
        let kept: Vec<Light> = lit
            .iter()
            .filter(|(p, at)| p.element_sum() > brightest * 1e-3 && p.is_finite() && at.is_finite())
            .map(|(p, at)| Light::Point { position: *at, intensity: *p })
            .collect();
        if kept.len() <= MAX_FIRE_LIGHTS || side >= nx.max(ny).max(nz) {
            return kept;
        }
        side += side.div_ceil(4);
    }
}

/// The visible smoke and fire simulations at the scene's frame. Simulations without a bake are left
/// out. `shutter` is the frames at which it opens and closes, for motion blur.
pub fn smoke_media(scene: &Scene, shutter: Option<(f64, f64)>) -> Vec<Gas> {
    let mut out = Vec::new();
    let mut table: Option<HeatLight> = None;
    for o in scene.objects() {
        if !scene.visible(o.id) {
            continue;
        }
        let ObjectKind::Sim { sim } = &o.kind else { continue };
        let (SimKind::Smoke(settings), Some(cache), Some(grid)) = (&sim.kind, &sim.cache, &sim.grid) else { continue };
        let mut cells: Vec<Vec3> = Vec::new();
        if !cache.sample(scene.anim.frame, &mut cells) || cells.len() != grid.cells() {
            continue;
        }
        cells.par_iter_mut().for_each(|c| *c = Vec3::from_array(c.to_array().map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 })));
        let light = table.get_or_insert_with(HeatLight::new);
        if let (Some((open, close)), Some(motion)) = (shutter, &sim.attributes) {
            let mut velocity: Vec<Vec3> = Vec::new();
            let seconds = |frame: f64| ((frame - scene.anim.frame) / cache.fps.max(1e-3)) as f32;
            if close > open && motion.sample(scene.anim.frame, &mut velocity) {
                cells = smear(grid.size, grid.cell, &cells, &velocity, (seconds(open), seconds(close)), light);
            }
        }
        let dims = grid.size.map(|n| n as u32);
        let channel = |pick: &dyn Fn(Vec3) -> f32| -> Option<Arc<Grid>> {
            let values: Vec<f32> = cells.iter().map(|c| pick(*c)).collect();
            Grid::from_dense(dims, &values).ok().map(Arc::new)
        };
        let (Some(smoke), Some(flame)) = (channel(&|c| c.x), channel(&|c| c.z)) else {
            log::warn!("{}: its smoke grid is too large to render", o.name);
            continue;
        };
        let size = Vec3::new(dims[0] as f32, dims[1] as f32, dims[2] as f32) * grid.cell;
        let glows = flame.max() > 0.0;
        // Only a glow has a use for the temperature, which no empty block of the grid lacks.
        let kelvin = if glows { channel(&|c| COLD_K + HOT_RISE_K * c.y.clamp(0.0, 1.0)) } else { None };
        let lights = if settings.lights && glows { fire_lights(grid, &cells, settings.glow, light) } else { Vec::new() };
        let medium = Medium {
            placement: Mat4::from_translation(grid.origin) * Mat4::from_scale(size),
            density: Field::Grid(smoke),
            absorption: absorption(settings),
            scattering: scattering(settings),
            anisotropy: settings.anisotropy.clamp(-0.95, 0.95),
            emission: if glows { Vec3::splat(settings.glow) } else { Vec3::ZERO },
            flame: if glows { Field::Grid(flame) } else { Field::Uniform(0.0) },
            temperature: kelvin.map(Field::Grid),
            blackbody_reference: if glows { REFERENCE_K } else { 0.0 },
            sampled: !lights.is_empty(),
            detail: settings.detail.and_then(|d| crate::volume_media::detail_medium(d, grid.origin, size)),
        };
        out.push(Gas { id: o.id, medium, lights });
    }
    out
}

#[cfg(test)]
#[path = "smoke_media_tests.rs"]
mod tests;
