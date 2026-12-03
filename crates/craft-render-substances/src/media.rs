//! Substances light travels into: what they absorb and scatter per unit of length.
//!
//! - Translucent solids and liquids (skin, milk, marble, fruit): the reduced scattering and
//!   absorption coefficients measured by Jensen, Marschner, Levoy and Hanrahan, "A Practical
//!   Model for Subsurface Light Transport", SIGGRAPH 2001 (the table in its figure 5).
//! - Clear water: the extinction index of Hale and Querry, "Optical constants of water in the
//!   200-nm to 200-µm wavelength region", Appl. Opt. 12, 555 (1973).
//! - Air: Rayleigh's formula for scattering by molecules (Strutt, "On the light from the sky, its
//!   polarization and colour", 1871).
//! - Fog and haze by how far one can see: Koschmieder, "Theorie der horizontalen Sichtweite",
//!   1924.

use std::f64::consts::PI;

use craft_render_core::{Material, Medium};
use glam::Vec3;

use crate::{RGB_WAVELENGTHS, tabulated};

/// A translucent substance by its measured coefficients, per millimetre, for red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scatterer {
    pub name: &'static str,
    /// Scattering reduced by the share that goes straight on: `σs · (1 − g)`.
    pub reduced_scattering: [f32; 3],
    pub absorption: [f32; 3],
    /// Index of refraction of the substance.
    pub index: f32,
}

const fn measured(name: &'static str, reduced_scattering: [f32; 3], absorption: [f32; 3], index: f32) -> Scatterer {
    Scatterer { name, reduced_scattering, absorption, index }
}

pub const APPLE: Scatterer = measured("apple", [2.29, 2.39, 1.97], [0.0030, 0.0034, 0.046], 1.3);
pub const CHICKEN_1: Scatterer = measured("chicken 1", [0.15, 0.21, 0.38], [0.015, 0.077, 0.19], 1.3);
pub const CHICKEN_2: Scatterer = measured("chicken 2", [0.19, 0.25, 0.32], [0.018, 0.088, 0.20], 1.3);
pub const CREAM: Scatterer = measured("cream", [7.38, 5.47, 3.15], [0.0002, 0.0028, 0.0163], 1.3);
pub const KETCHUP: Scatterer = measured("ketchup", [0.18, 0.07, 0.03], [0.061, 0.97, 1.45], 1.3);
pub const MARBLE: Scatterer = measured("marble", [2.19, 2.62, 3.00], [0.0021, 0.0041, 0.0071], 1.5);
pub const POTATO: Scatterer = measured("potato", [0.68, 0.70, 0.55], [0.0024, 0.0090, 0.12], 1.3);
pub const SKIM_MILK: Scatterer = measured("skim milk", [0.70, 1.22, 1.90], [0.0014, 0.0025, 0.0142], 1.3);
pub const SKIN_1: Scatterer = measured("skin 1", [0.74, 0.88, 1.01], [0.032, 0.17, 0.48], 1.3);
pub const SKIN_2: Scatterer = measured("skin 2", [1.09, 1.59, 1.79], [0.013, 0.070, 0.145], 1.3);
pub const WHOLE_MILK: Scatterer = measured("whole milk", [2.55, 3.21, 3.77], [0.0011, 0.0024, 0.014], 1.3);

/// Every measured translucent substance in this module.
pub const ALL: &[Scatterer] = &[APPLE, CHICKEN_1, CHICKEN_2, CREAM, KETCHUP, MARBLE, POTATO, SKIM_MILK, SKIN_1, SKIN_2, WHOLE_MILK];

/// The substance called `name` (lower case, as in [`Scatterer::name`]).
pub fn by_name(name: &str) -> Option<Scatterer> {
    ALL.iter().copied().find(|s| s.name == name)
}

impl Scatterer {
    /// The share of the light met that is scattered on rather than absorbed, by channel, after
    /// reducing the scattering as above.
    pub fn reduced_albedo(&self) -> Vec3 {
        let (s, a) = (Vec3::from(self.reduced_scattering), Vec3::from(self.absorption));
        s / (s + a).max(Vec3::splat(1e-12))
    }

    /// Absorption and scattering coefficients per scene unit, for a scene whose unit is
    /// `millimetres_per_unit` millimetres long (1000 for metres) and a medium that scatters with
    /// the mean cosine `anisotropy`. The paper measured the reduced coefficient only; the true one
    /// is `σs′ / (1 − g)`.
    pub fn coefficients(&self, anisotropy: f32, millimetres_per_unit: f32) -> (Vec3, Vec3) {
        let g = if anisotropy.is_finite() { anisotropy.clamp(-0.99, 0.99) } else { 0.0 };
        let scale = if millimetres_per_unit.is_finite() { millimetres_per_unit.max(0.0) } else { 0.0 };
        (Vec3::from(self.absorption) * scale, Vec3::from(self.reduced_scattering) * (scale / (1.0 - g)))
    }

    /// The substance as the material of a closed mesh whose light scatters inside it (a
    /// subsurface walk, [`craft_render_core::subsurface`]), for a scene whose unit is
    /// `millimetres_per_unit` millimetres long: the colour and mean free path per channel that give
    /// exactly the measured coefficients, the measured index of refraction, and a base colour
    /// (what a quick preview shows) of the light the paper measured coming back.
    pub fn subsurface_material(&self, millimetres_per_unit: f32) -> Material {
        let scale = if millimetres_per_unit.is_finite() && millimetres_per_unit > 0.0 { millimetres_per_unit } else { 1.0 };
        let (s, a) = (Vec3::from(self.reduced_scattering), Vec3::from(self.absorption));
        // Mean free path of the reduced medium, in scene units.
        let path = Vec3::ONE / ((s + a) * scale).max(Vec3::splat(1e-9));
        let radius = path.max_element();
        let albedo = self.reduced_albedo();
        let color = Vec3::from(albedo.to_array().map(craft_render_core::subsurface::color_from_albedo));
        Material {
            base_color: crate::subsurface::Profile::new(self).reflectance(),
            specular_ior: self.index,
            specular_roughness: 0.3,
            subsurface_weight: 1.0,
            subsurface_color: color,
            subsurface_radius: radius,
            subsurface_radius_scale: path / radius,
            subsurface_anisotropy: 0.0,
            ..Material::default()
        }
    }

    /// A box of the substance from `min` to `max`.
    pub fn medium(&self, min: Vec3, max: Vec3, anisotropy: f32, millimetres_per_unit: f32) -> Medium {
        let (absorption, scattering) = self.coefficients(anisotropy, millimetres_per_unit);
        Medium { absorption, scattering, anisotropy, ..Medium::in_box(min, max) }
    }
}

/// The extinction index `k` of liquid water at 25 °C: rows of wavelength in micrometres and `k`.
pub const WATER_EXTINCTION_INDEX: &[[f32; 2]] = &[[0.450, 1.02e-9], [0.500, 1.00e-9], [0.550, 1.96e-9], [0.600, 1.09e-8], [0.650, 1.64e-8], [0.700, 3.35e-8]];

/// What clear water absorbs per metre at `um` micrometres: `4π k / λ`.
pub fn water_absorption_at(um: f32) -> f32 {
    let um = if um.is_finite() { um.clamp(0.45, 0.70) } else { 0.55 };
    (4.0 * PI * f64::from(tabulated(WATER_EXTINCTION_INDEX, um, 1)) / (f64::from(um) * 1e-6)) as f32
}

/// What clear water absorbs per metre, for red, green and blue: red is gone within a few metres,
/// which is why deep water is blue.
pub fn water_absorption() -> Vec3 {
    Vec3::from(RGB_WAVELENGTHS.map(water_absorption_at))
}

/// Clear water as the material of a closed mesh (a glass of water, a pool, a sea): the measured
/// index of refraction, and inside it the measured absorption, so shallow water is clear and deep
/// water turns blue-green and then dark. The scene's unit is `metres_per_unit` metres long.
pub fn water_material(metres_per_unit: f32) -> Material {
    let scale = if metres_per_unit.is_finite() && metres_per_unit > 0.0 { metres_per_unit } else { 1.0 };
    let per_unit = water_absorption() * scale;
    // The engine states absorption as the colour light has after a given depth: here the depth
    // at which the most absorbed channel (red) is down to 1/e.
    let depth = 1.0 / per_unit.max_element().max(1e-12);
    let color = Vec3::from((per_unit * depth).to_array().map(|a| (-a).exp()));
    Material { transmission_color: color, transmission_depth: depth, ..crate::dielectrics::WATER.material(0.0) }
}

/// Refractivity `n − 1` of dry air at 15 °C and one atmosphere, in visible light.
const AIR_REFRACTIVITY: f64 = 2.78e-4;
/// Molecules per cubic metre of air at 15 °C and one atmosphere (pressure over `k·T`).
const AIR_MOLECULES: f64 = 101_325.0 / (1.380_649e-23 * 288.15);

/// What clean air at sea level scatters per metre at `um` micrometres, by Rayleigh's formula
/// `8π³ (n² − 1)² / (3 N λ⁴)`. The correction for the molecules not being spheres, about 5 %, is
/// left out. Air scatters evenly forwards and backwards: use an anisotropy of zero.
pub fn air_scattering_at(um: f32) -> f32 {
    if !um.is_finite() || um <= 0.0 {
        return 0.0;
    }
    let l = f64::from(um.max(0.2)) * 1e-6;
    let n = 1.0 + AIR_REFRACTIVITY;
    (8.0 * PI.powi(3) * (n * n - 1.0).powi(2) / (3.0 * AIR_MOLECULES * l.powi(4))) as f32
}

/// What clean air at sea level scatters per metre, for red, green and blue.
pub fn air_scattering() -> Vec3 {
    Vec3::from(RGB_WAVELENGTHS.map(air_scattering_at))
}

/// The extinction coefficient of fog or haze, per metre, in which one can see `visibility`
/// metres: the distance at which a black object's contrast against the sky falls to 2 %.
pub fn fog_extinction(visibility: f32) -> f32 {
    if visibility.is_finite() && visibility > 0.0 { (50.0f32).ln() / visibility } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_measured_table_is_as_published() {
        // Rows checked against the paper: marble, whole milk and ketchup.
        assert_eq!((MARBLE.reduced_scattering, MARBLE.absorption, MARBLE.index), ([2.19, 2.62, 3.00], [0.0021, 0.0041, 0.0071], 1.5));
        assert_eq!((WHOLE_MILK.reduced_scattering, WHOLE_MILK.absorption), ([2.55, 3.21, 3.77], [0.0011, 0.0024, 0.014]));
        assert_eq!((KETCHUP.reduced_scattering, KETCHUP.absorption), ([0.18, 0.07, 0.03], [0.061, 0.97, 1.45]));
        assert_eq!(ALL.len(), 11);
        for s in ALL {
            assert_eq!(by_name(s.name), Some(*s));
            let albedo = s.reduced_albedo();
            assert!(albedo.min_element() > 0.0 && albedo.max_element() < 1.0, "{}: {albedo}", s.name);
        }
        assert_eq!(by_name("cheese"), None);
        // Milk and marble scatter nearly all they meet; ketchup lets only red through; skin is redder inside.
        assert!(WHOLE_MILK.reduced_albedo().min_element() > 0.99 && MARBLE.reduced_albedo().min_element() > 0.99);
        let ketchup = KETCHUP.reduced_albedo();
        assert!(ketchup.x > 0.7 && ketchup.z < 0.05, "{ketchup}");
        let skin = SKIN_1.reduced_albedo();
        assert!(skin.x > skin.y && skin.y > skin.z);
    }

    #[test]
    fn coefficients_follow_the_scene_unit_and_the_anisotropy() {
        let (a, s) = SKIN_1.coefficients(0.0, 1.0);
        assert_eq!((a, s), (Vec3::from(SKIN_1.absorption), Vec3::from(SKIN_1.reduced_scattering)));
        // In metres everything is a thousand times denser; forward scattering needs more of it.
        let (a, s) = SKIN_1.coefficients(0.85, 1000.0);
        assert!((a.x - 32.0).abs() < 1e-3 && (s.x - 740.0 / 0.15).abs() < 0.5, "{a} {s}");
        for (g, unit) in [(f32::NAN, f32::NAN), (5.0, -1.0), (-5.0, f32::INFINITY)] {
            let (a, s) = SKIN_1.coefficients(g, unit);
            assert!(a.is_finite() && s.is_finite() && a.min_element() >= 0.0 && s.min_element() >= 0.0);
        }
        let m = WHOLE_MILK.medium(Vec3::ZERO, Vec3::ONE, 0.8, 1000.0);
        assert!((m.scattering.z - 3770.0 / 0.2).abs() < 1.0 && m.anisotropy == 0.8 && (m.absorption.x - 1.1).abs() < 1e-4);
    }

    #[test]
    fn water_air_and_fog_behave_as_they_do_outdoors() {
        // Water: 4π·1.96e-9 / 0.55 µm at green; red is absorbed about ten times more than blue.
        assert!((water_absorption_at(0.55) - 0.04478).abs() < 2e-4, "{}", water_absorption_at(0.55));
        let w = water_absorption();
        assert!(w.x > 5.0 * w.z && w.x > 0.1 && w.x < 0.5, "{w}");
        assert!(water_absorption_at(f32::NAN).is_finite() && water_absorption_at(0.0) > 0.0);
        // As a material: what the engine absorbs inside the mesh is what was measured, in any unit.
        for unit in [1.0f32, 0.01, 100.0] {
            let m = water_material(unit);
            let got = Vec3::from(m.absorption());
            assert!(((got - w * unit) / (w * unit)).abs().max_element() < 1e-3, "{unit}: {got} against {}", w * unit);
            assert!(m.is_transmissive() && m == m.sanitized() && (m.specular_ior - 1.3334).abs() < 3e-4);
        }
        assert!(water_material(f32::NAN).transmission_depth.is_finite());
        // Air: about 1.1e-5 per metre in green light, and λ⁻⁴ makes the sky blue.
        let green = air_scattering_at(0.55);
        assert!(green > 0.9e-5 && green < 1.3e-5, "{green}");
        let a = air_scattering();
        assert!((a.z / a.x - (0.630f32 / 0.465).powi(4)).abs() < 1e-3);
        assert_eq!(air_scattering_at(f32::NAN), 0.0);
        assert!(air_scattering_at(1e-12).is_finite());
        // Fog: at the visibility distance 2 % of the contrast is left.
        let k = fog_extinction(200.0);
        assert!(((-k * 200.0).exp() - 0.02).abs() < 1e-6);
        assert_eq!((fog_extinction(0.0), fog_extinction(f32::NAN), fog_extinction(-3.0)), (0.0, 0.0, 0.0));
    }
}
