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

use std::sync::Arc;

use craft_render_core::medium::{Field, Grid, Medium};
use glam::{Mat4, Vec3};
use modelcraft_scene::{ObjectId, ObjectKind, Scene, SimKind};
use modelcraft_sim::smoke::SmokeSettings;

/// Kelvin of a cell with no heat, and the rise at full heat (shared with the solvers, which
/// write their heat on this scale).
pub use modelcraft_sim::smoke::{COLD_K, HOT_RISE_K};
/// The temperature whose glow has the brightness the simulation's glow states: the hottest, so a
/// flame is never brighter than its glow and cooler flame is dimmer and redder (visible black-body
/// brightness falls far faster than temperature).
pub const REFERENCE_K: f32 = COLD_K + HOT_RISE_K;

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
            detail: settings.detail.and_then(|d| crate::volume_media::detail_medium(d, grid.origin, size)),
        };
        out.push((o.id, medium));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_smoke_keeps_its_old_look_and_coloured_smoke_swallows_the_rest() {
        let white = SmokeSettings { render_density: 20.0, ..SmokeSettings::default() };
        assert_eq!(scattering(&white), Vec3::splat(20.0));
        assert!((absorption(&white) - Vec3::splat(3.0)).abs().max_element() < 1e-5, "{:?}", absorption(&white));
        // Sooty, brownish smoke: less scattered, more absorbed, the same extinction per channel.
        let soot = SmokeSettings { render_density: 20.0, smoke_color: [0.3, 0.25, 0.2], ..SmokeSettings::default() };
        let (s, a) = (scattering(&soot), absorption(&soot));
        assert!(s.x < 20.0 * 0.31 && s.z < s.x, "{s:?}");
        assert!(a.cmpgt(absorption(&white)).all(), "{a:?}");
        assert!(((s + a) - Vec3::splat(23.0)).abs().max_element() < 1e-4);
        // Smoke that absorbs nothing beyond its colour, as thick cloud seen in daylight.
        let cloud = SmokeSettings { render_density: 10.0, smoke_color: [0.9, 0.8, 0.5], smoke_absorption: 0.0, ..SmokeSettings::default() };
        assert!((absorption(&cloud) - Vec3::new(1.0, 2.0, 5.0)).length() < 1e-4, "{:?}", absorption(&cloud));
        // Out-of-range colours are kept to what light can do.
        let wild = SmokeSettings { smoke_color: [f32::NAN, 7.0, -1.0], ..SmokeSettings::default() };
        assert_eq!(scattering(&wild) / wild.render_density, Vec3::new(1.0, 1.0, 0.0));
        assert!(absorption(&wild).cmpge(Vec3::ZERO).all());
    }
}
