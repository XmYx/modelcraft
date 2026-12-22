//! Smoke and fire simulations as participating media for the path tracer.
//!
//! A baked smoke simulation keeps, for each frame, one `(smoke, heat, flame)` value per cell of a
//! world-space grid (see `modelcraft_sim::smoke`). At the scene's frame each visible one becomes a
//! [`Medium`] filling the grid's box: the smoke amount is the density (scattering grey light, with
//! a little absorption, scaled by the simulation's render density), the flame amount is where it
//! glows (scaled by its glow), and the heat is its temperature, from a dull red at no heat to a
//! bright yellow-white at full heat, the glow coloured as a black body and at its brightest at full
//! heat. Both grids store cells x
//! fastest, so the cache's order is the medium's.

use std::sync::Arc;

use craft_render_core::medium::{Field, Grid, Medium};
use glam::{Mat4, Vec3};
use modelcraft_scene::{ObjectId, ObjectKind, Scene, SimKind};

/// Kelvin of a cell with no heat, and the rise at full heat (shared with the solvers, which
/// write their heat on this scale).
pub use modelcraft_sim::smoke::{COLD_K, HOT_RISE_K};
/// The temperature whose glow has the brightness the simulation's glow states: the hottest, so a
/// flame is never brighter than its glow and cooler flame is dimmer and redder (visible black-body
/// brightness falls far faster than temperature).
pub const REFERENCE_K: f32 = COLD_K + HOT_RISE_K;

/// The media of the visible smoke and fire simulations at the scene's frame, each with its object.
/// Simulations without a bake are left out.
pub fn smoke_media(scene: &Scene) -> Vec<(ObjectId, Medium)> {
    let mut out = Vec::new();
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
        let dims = grid.size.map(|n| n as u32);
        let channel = |pick: &dyn Fn(Vec3) -> f32| -> Option<Arc<Grid>> {
            let values: Vec<f32> = cells.iter().map(|c| pick(*c)).map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 }).collect();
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
        let density = settings.render_density;
        let (absorption, scattering) = match settings.color.map(Vec3::from_array) {
            Some(c) => ((Vec3::ONE - c) * density, c * density),
            None => (Vec3::splat(density * 0.15), Vec3::splat(density)),
        };
        let medium = Medium {
            placement: Mat4::from_translation(grid.origin) * Mat4::from_scale(size),
            density: Field::Grid(smoke),
            absorption,
            scattering,
            anisotropy: settings.anisotropy.unwrap_or(0.2),
            emission: if glows { Vec3::splat(settings.glow) } else { Vec3::ZERO },
            flame: if glows { Field::Grid(flame) } else { Field::Uniform(0.0) },
            temperature: kelvin.map(Field::Grid),
            blackbody_reference: if glows { REFERENCE_K } else { 0.0 },
            detail: settings.detail.and_then(|d| crate::volume_media::detail_medium(d, grid.origin, size)),
        };
        out.push((o.id, medium));
    }
    out
}
