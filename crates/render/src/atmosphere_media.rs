//! The scene's air ([`Atmosphere`]) as one participating medium for the path tracer: haze, smoke
//! or mist that fills a box around everything the picture can see, so distant things fade into
//! the air's colour (aerial perspective) and lights glow through it.
//!
//! The density is `density` at the height `base` and below, and falls by a factor of e for every
//! `falloff` metres above it (the exponential height fog of a still, layered atmosphere); with no
//! falloff it is the same everywhere. A height profile only varies along Y, so the grid is one
//! voxel across and [`HEIGHT_CELLS`] tall, read between its cell centres. The air's colour is its
//! single-scattering albedo, its anisotropy the Henyey-Greenstein mean cosine, and its emission
//! follows the density.

use std::sync::Arc;

use craft_render_core::medium::{Field, Grid, Medium};
use glam::{Mat4, Vec3};
use modelcraft_scene::stage::Atmosphere;

/// Voxels of the height profile, bottom to top of the box.
pub const HEIGHT_CELLS: u32 = 256;
/// How far beyond what the scene holds the air reaches, as a share of the scene's largest size.
pub const MARGIN: f32 = 0.5;
/// Longest side the air's box may have, metres (rays beyond it see clear sky).
pub const MAX_EXTENT: f32 = 1.0e5;

/// The relative density at height `y`: 1 at `base` and below, falling by e every `falloff` above.
pub fn relative_density(atm: &Atmosphere, y: f32) -> f32 {
    if atm.falloff <= 0.0 || y <= atm.base { 1.0 } else { (-(y - atm.base) / atm.falloff).exp() }
}

/// The box from `lo` to `hi` grown by [`MARGIN`] of its largest side each way (and to at least a
/// metre), clamped to [`MAX_EXTENT`] around its centre. `None` when it is not finite.
pub fn air_box(lo: Vec3, hi: Vec3) -> Option<(Vec3, Vec3)> {
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    let grow = ((hi - lo).max_element() * MARGIN).max(1.0);
    let centre = (lo + hi) * 0.5;
    let half = ((hi - lo) * 0.5 + Vec3::splat(grow)).min(Vec3::splat(MAX_EXTENT * 0.5));
    Some((centre - half, centre + half))
}

/// The medium of `atm` filling the box from `lo` to `hi`, or `None` when the air is off or the
/// box is not usable.
pub fn atmosphere_medium(atm: &Atmosphere, lo: Vec3, hi: Vec3) -> Option<Medium> {
    let atm = atm.sanitized();
    if atm.density <= 0.0 {
        return None;
    }
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    let size = hi - lo;
    if !size.is_finite() || size.min_element() <= 0.0 {
        return None;
    }
    let density = if atm.falloff > 0.0 {
        let cell = size.y / HEIGHT_CELLS as f32;
        let grid = Grid::from_fn([1, HEIGHT_CELLS, 1], |_, j, _| relative_density(&atm, lo.y + (j as f32 + 0.5) * cell)).ok()?;
        Field::Grid(Arc::new(grid))
    } else {
        Field::Uniform(1.0)
    };
    let color = Vec3::from_array(atm.color);
    let emission = Vec3::from_array(atm.emission);
    let glows = emission.max_element() > 0.0;
    Some(Medium {
        placement: Mat4::from_translation(lo) * Mat4::from_scale(size),
        density: density.clone(),
        absorption: (Vec3::ONE - color) * atm.density,
        scattering: color * atm.density,
        anisotropy: atm.anisotropy,
        emission: if glows { emission } else { Vec3::ZERO },
        flame: if glows { density } else { Field::Uniform(0.0) },
        temperature: None,
        blackbody_reference: 0.0,
        sampled: false,
        detail: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_render_core::medium::Volume;

    fn air(density: f32, falloff: f32) -> Atmosphere {
        Atmosphere { density, base: 2.0, falloff, color: [0.8, 0.9, 1.0], anisotropy: 0.7, ..Atmosphere::default() }
    }

    #[test]
    fn no_air_is_no_medium() {
        assert!(atmosphere_medium(&Atmosphere::default(), Vec3::ZERO, Vec3::ONE).is_none());
        assert!(atmosphere_medium(&air(0.1, 0.0), Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0)).is_none(), "a flat box holds no air");
        assert!(atmosphere_medium(&air(f32::NAN, 0.0), Vec3::ZERO, Vec3::ONE).is_none());
    }

    #[test]
    fn the_air_thins_with_height_by_its_falloff() {
        let a = air(0.05, 10.0);
        assert_eq!(relative_density(&a, -5.0), 1.0);
        assert_eq!(relative_density(&a, 2.0), 1.0);
        assert!((relative_density(&a, 12.0) - (-1.0f32).exp()).abs() < 1e-6);
        assert_eq!(relative_density(&air(0.05, 0.0), 1000.0), 1.0, "no falloff is uniform");
        let m = atmosphere_medium(&a, Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 40.0, 10.0)).unwrap();
        // Read the field half way up the box (20 m: 18 above the base).
        let at = |y: f32| m.density.at(glam::Vec3A::new(0.5, y / 40.0, 0.5));
        assert!((at(20.0) - (-1.8f32).exp()).abs() < 0.01, "{}", at(20.0));
        assert!((at(1.0) - 1.0).abs() < 1e-3);
        assert!(at(39.0) < at(20.0) && at(20.0) < at(5.0));
        // Albedo and anisotropy carry over; the colour splits density into scattering and absorption.
        assert!((m.scattering - Vec3::new(0.04, 0.045, 0.05)).abs().max_element() < 1e-6);
        assert!((m.absorption - Vec3::new(0.01, 0.005, 0.0)).abs().max_element() < 1e-6);
        assert_eq!(m.anisotropy, 0.7);
        assert!(Volume::new(&m).is_ok());
    }

    #[test]
    fn glowing_air_glows_where_it_is_dense() {
        let a = Atmosphere { emission: [0.2, 0.1, 0.0], ..air(0.05, 5.0) };
        let m = atmosphere_medium(&a, Vec3::ZERO, Vec3::splat(20.0)).unwrap();
        assert_eq!(m.emission, Vec3::new(0.2, 0.1, 0.0));
        assert!(m.flame.at(glam::Vec3A::new(0.5, 0.0, 0.5)) > m.flame.at(glam::Vec3A::new(0.5, 0.9, 0.5)));
        assert!(Volume::new(&m).is_ok());
    }

    #[test]
    fn the_box_grows_around_the_scene_and_stays_bounded() {
        let (lo, hi) = air_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 2.0, 4.0)).unwrap();
        assert_eq!(lo, Vec3::new(-5.0, -5.0, -5.0));
        assert_eq!(hi, Vec3::new(15.0, 7.0, 9.0));
        let (lo, hi) = air_box(Vec3::splat(-1e9), Vec3::splat(1e9)).unwrap();
        assert!((hi - lo).max_element() <= MAX_EXTENT);
        assert!(air_box(Vec3::splat(f32::NAN), Vec3::ONE).is_none());
        let (lo, hi) = air_box(Vec3::ZERO, Vec3::ZERO).unwrap();
        assert_eq!(hi - lo, Vec3::splat(2.0), "a point grows to at least a metre each way");
    }
}
