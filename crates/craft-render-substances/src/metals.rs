//! Metals by their measured complex index of refraction.
//!
//! Each table lists wavelength in micrometres, n and k, as published:
//!
//! - gold, silver, copper: Johnson and Christy, "Optical constants of the noble metals",
//!   Phys. Rev. B 6, 4370 (1972);
//! - iron, chromium, nickel, titanium, cobalt: Johnson and Christy, "Optical constants of
//!   transition metals: Ti, V, Cr, Mn, Fe, Co, Ni, and Pd", Phys. Rev. B 9, 5056 (1974);
//! - aluminium: Rakić, "Algorithm for the determination of intrinsic optical constants of metal
//!   films: application to aluminum", Appl. Opt. 34, 4755 (1995);
//! - platinum, tungsten: Rakić, Djurišić, Elazar and Majewski, "Optical properties of metallic
//!   films for vertical-cavity optoelectronic devices", Appl. Opt. 37, 5271 (1998), the
//!   Lorentz–Drude model fitted there.
//!
//! The engine describes a metal by two colours: what it reflects face on, and a tint for what it
//! reflects at about 82° from the normal (Kutz, Hašan and Edmondson, "Novel aspects of the Adobe
//! Standard Material", 2021, as adopted by the OpenPBR Surface specification). Both come from the
//! Fresnel equations for the measured index.

use craft_render_core::Material;
use glam::Vec3;

use crate::{RGB_WAVELENGTHS, conductor_reflectance, tabulated};

/// Cosine of the angle at which the engine places a metal's edge colour.
const EDGE_COS: f32 = 1.0 / 7.0;

/// A metal: its name and its table of wavelength (µm), n and k.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metal {
    pub name: &'static str,
    /// The publication the table is from.
    pub source: &'static str,
    pub table: &'static [[f32; 3]],
}

const NOBLE: &str = "Johnson and Christy, Phys. Rev. B 6, 4370 (1972)";
const TRANSITION: &str = "Johnson and Christy, Phys. Rev. B 9, 5056 (1974)";
const FILMS: &str = "Rakić, Djurišić, Elazar and Majewski, Appl. Opt. 37, 5271 (1998), Lorentz–Drude model";

pub const GOLD: Metal = Metal {
    name: "gold",
    source: NOBLE,
    table: &[
        [0.4133, 1.46, 1.958],
        [0.4305, 1.45, 1.948],
        [0.4509, 1.38, 1.914],
        [0.4714, 1.31, 1.849],
        [0.4959, 1.04, 1.833],
        [0.5209, 0.62, 2.081],
        [0.5486, 0.43, 2.455],
        [0.5821, 0.29, 2.863],
        [0.6168, 0.21, 3.272],
        [0.6595, 0.14, 3.697],
    ],
};

pub const SILVER: Metal = Metal {
    name: "silver",
    source: NOBLE,
    table: &[
        [0.4133, 0.05, 2.275],
        [0.4305, 0.04, 2.462],
        [0.4509, 0.04, 2.657],
        [0.4714, 0.05, 2.869],
        [0.4959, 0.05, 3.093],
        [0.5209, 0.05, 3.324],
        [0.5486, 0.06, 3.586],
        [0.5821, 0.05, 3.858],
        [0.6168, 0.06, 4.152],
        [0.6595, 0.05, 4.483],
    ],
};

pub const COPPER: Metal = Metal {
    name: "copper",
    source: NOBLE,
    table: &[
        [0.4133, 1.28, 2.207],
        [0.4305, 1.25, 2.305],
        [0.4509, 1.24, 2.397],
        [0.4714, 1.25, 2.483],
        [0.4959, 1.22, 2.564],
        [0.5209, 1.18, 2.608],
        [0.5486, 1.02, 2.577],
        [0.5821, 0.70, 2.704],
        [0.6168, 0.30, 3.205],
        [0.6595, 0.22, 3.747],
    ],
};

pub const ALUMINIUM: Metal = Metal {
    name: "aluminium",
    source: "Rakić, Appl. Opt. 34, 4755 (1995)",
    table: &[
        [0.44280, 0.60790, 5.3676],
        [0.47687, 0.72780, 5.7781],
        [0.51660, 0.87340, 6.2418],
        [0.56357, 1.0728, 6.7839],
        [0.61993, 1.3660, 7.4052],
        [0.65225, 1.5724, 7.7354],
        [0.68881, 1.8301, 8.0601],
    ],
};

pub const IRON: Metal = Metal {
    name: "iron",
    source: TRANSITION,
    table: &[
        [0.413, 2.35, 2.65],
        [0.431, 2.48, 2.71],
        [0.451, 2.59, 2.77],
        [0.471, 2.67, 2.82],
        [0.496, 2.74, 2.88],
        [0.521, 2.86, 2.91],
        [0.549, 2.95, 2.93],
        [0.582, 2.94, 2.99],
        [0.617, 2.88, 3.05],
        [0.659, 2.92, 3.10],
    ],
};

// A measured extinction coefficient of chromium happens to read 3.14; it is not π.
#[allow(clippy::approx_constant)]
pub const CHROMIUM: Metal = Metal {
    name: "chromium",
    source: TRANSITION,
    table: &[
        [0.413, 2.08, 2.93],
        [0.431, 2.19, 3.04],
        [0.451, 2.33, 3.14],
        [0.471, 2.51, 3.24],
        [0.496, 2.75, 3.30],
        [0.521, 2.94, 3.33],
        [0.549, 3.18, 3.33],
        [0.582, 3.22, 3.30],
        [0.617, 3.17, 3.30],
        [0.659, 3.09, 3.34],
    ],
};

pub const NICKEL: Metal = Metal {
    name: "nickel",
    source: TRANSITION,
    table: &[
        [0.413, 1.70, 2.69],
        [0.431, 1.71, 2.82],
        [0.451, 1.73, 2.95],
        [0.471, 1.78, 3.09],
        [0.496, 1.82, 3.25],
        [0.521, 1.85, 3.42],
        [0.549, 1.92, 3.61],
        [0.582, 1.96, 3.80],
        [0.617, 1.99, 4.02],
        [0.659, 1.99, 4.26],
    ],
};

pub const TITANIUM: Metal = Metal {
    name: "titanium",
    source: TRANSITION,
    table: &[
        [0.413, 2.14, 2.98],
        [0.431, 2.21, 3.01],
        [0.451, 2.27, 3.04],
        [0.471, 2.32, 3.10],
        [0.496, 2.36, 3.19],
        [0.521, 2.44, 3.30],
        [0.549, 2.54, 3.43],
        [0.582, 2.60, 3.58],
        [0.617, 2.67, 3.72],
        [0.659, 2.76, 3.84],
    ],
};

pub const COBALT: Metal = Metal {
    name: "cobalt",
    source: TRANSITION,
    table: &[
        [0.413, 1.61, 3.05],
        [0.431, 1.67, 3.17],
        [0.451, 1.74, 3.28],
        [0.471, 1.81, 3.41],
        [0.496, 1.88, 3.55],
        [0.521, 1.97, 3.68],
        [0.549, 2.05, 3.82],
        [0.582, 2.13, 3.96],
        [0.617, 2.19, 4.11],
        [0.659, 2.25, 4.27],
    ],
};

pub const PLATINUM: Metal = Metal {
    name: "platinum",
    source: FILMS,
    table: &[
        [0.44967, 1.8503, 3.1379],
        [0.46947, 1.8976, 3.2492],
        [0.49982, 1.9690, 3.4201],
        [0.53006, 2.0413, 3.5909],
        [0.54908, 2.0885, 3.6984],
        [0.58002, 2.1690, 3.8725],
        [0.60082, 2.2261, 3.9881],
        [0.62973, 2.3092, 4.1457],
        [0.64977, 2.3692, 4.2524],
        [0.68103, 2.4661, 4.4139],
        [0.69996, 2.5263, 4.5083],
    ],
};

pub const TUNGSTEN: Metal = Metal {
    name: "tungsten",
    source: FILMS,
    table: &[
        [0.44967, 3.3696, 2.5256],
        [0.46947, 3.3758, 2.5511],
        [0.49982, 3.3887, 2.6158],
        [0.53006, 3.4205, 2.6998],
        [0.54908, 3.4541, 2.7542],
        [0.58002, 3.5291, 2.8302],
        [0.60082, 3.5880, 2.8652],
        [0.62973, 3.6687, 2.8870],
        [0.64977, 3.7161, 2.8845],
        [0.68103, 3.7646, 2.8594],
        [0.69996, 3.7755, 2.8371],
    ],
};

/// Every metal in this module.
pub const ALL: &[Metal] = &[GOLD, SILVER, COPPER, ALUMINIUM, IRON, CHROMIUM, NICKEL, TITANIUM, COBALT, PLATINUM, TUNGSTEN];

/// The metal called `name` (lower case, as in [`Metal::name`]).
pub fn by_name(name: &str) -> Option<Metal> {
    ALL.iter().copied().find(|m| m.name == name)
}

impl Metal {
    /// The index `(n, k)` at `um` micrometres.
    pub fn index(&self, um: f32) -> (f32, f32) {
        (tabulated(self.table, um, 1), tabulated(self.table, um, 2))
    }

    /// What a smooth surface of the metal reflects, by colour channel, for light arriving at an
    /// angle whose cosine to the normal is `cos`.
    pub fn reflectance(&self, cos: f32) -> Vec3 {
        Vec3::from(RGB_WAVELENGTHS.map(|um| {
            let (n, k) = self.index(um);
            conductor_reflectance(cos, n, k)
        }))
    }

    /// The colour of the metal seen face on.
    pub fn base_color(&self) -> Vec3 {
        self.reflectance(1.0)
    }

    /// The tint the engine applies near grazing angles: what the metal really reflects at the
    /// edge angle, over what Schlick's approximation from the face-on colour predicts there.
    pub fn edge_tint(&self) -> Vec3 {
        let f0 = self.base_color();
        let schlick = f0 + (Vec3::ONE - f0) * (1.0 - EDGE_COS).powi(5);
        (self.reflectance(EDGE_COS) / schlick.max(Vec3::splat(1e-6))).clamp(Vec3::ZERO, Vec3::ONE)
    }

    /// A surface of this metal with the given roughness (0 is a mirror).
    pub fn material(&self, roughness: f32) -> Material {
        Material { base_color: self.base_color(), specular_color: self.edge_tint(), base_metalness: 1.0, specular_roughness: roughness, ..Material::default() }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use craft_render_core::{RenderSettings, mean_rgb, render_image, scenes};

    use super::*;

    #[test]
    fn tables_are_ordered_and_cover_the_three_channels() {
        for m in ALL {
            assert!(m.table.windows(2).all(|w| w[0][0] < w[1][0]), "{}", m.name);
            assert!(m.table.iter().all(|r| r.iter().all(|v| v.is_finite() && *v > 0.0)), "{}", m.name);
            let (first, last) = (m.table[0][0], m.table[m.table.len() - 1][0]);
            assert!(first <= RGB_WAVELENGTHS[2] && last >= RGB_WAVELENGTHS[0], "{}: {first}..{last}", m.name);
            assert_eq!(by_name(m.name), Some(*m));
        }
        assert_eq!(by_name("unobtainium"), None);
        // Between two published rows the index is on the line between them.
        let (n, k) = GOLD.index(0.5 * (0.5209 + 0.5486));
        assert!((n - 0.525).abs() < 1e-4 && (k - 2.268).abs() < 1e-4);
    }

    #[test]
    fn metals_have_the_colours_they_are_known_by() {
        let c = |m: &Metal| m.base_color();
        // Gold and copper reflect red far better than blue; gold keeps more green than copper.
        let (gold, copper) = (c(&GOLD), c(&COPPER));
        assert!(gold.x > 0.9 && gold.x > gold.y + 0.15 && gold.y > gold.z + 0.2, "{gold}");
        assert!(copper.x > 0.9 && copper.x > copper.y + 0.25, "{copper}");
        assert!(gold.y > copper.y);
        // Silver and aluminium are bright and nearly without colour; silver is the brighter.
        let (silver, aluminium) = (c(&SILVER), c(&ALUMINIUM));
        assert!(silver.min_element() > 0.95 && silver.max_element() - silver.min_element() < 0.03, "{silver}");
        assert!(aluminium.min_element() > 0.88 && aluminium.max_element() - aluminium.min_element() < 0.03, "{aluminium}");
        assert!(silver.min_element() > aluminium.max_element());
        // The transition metals are greys between half and three quarters.
        for m in [IRON, CHROMIUM, NICKEL, TITANIUM, COBALT, PLATINUM, TUNGSTEN] {
            let v = c(&m);
            assert!(v.min_element() > 0.45 && v.max_element() < 0.75 && v.max_element() - v.min_element() < 0.12, "{}: {v}", m.name);
        }
    }

    #[test]
    fn every_metal_reflects_more_towards_grazing_and_makes_a_valid_material() {
        for m in ALL {
            let (face, edge, graze) = (m.reflectance(1.0), m.reflectance(EDGE_COS), m.reflectance(0.0));
            assert!((graze - Vec3::ONE).abs().max_element() < 1e-4, "{}", m.name);
            assert!(face.min_element() > 0.0 && face.max_element() < 1.0 && edge.max_element() <= 1.0);
            let tint = m.edge_tint();
            assert!(tint.min_element() > 0.5 && tint.max_element() <= 1.0, "{}: {tint}", m.name);
            let material = m.material(0.2);
            assert_eq!(material, material.sanitized());
            assert_eq!((material.base_metalness, material.specular_roughness), (1.0, 0.2));
        }
    }

    #[test]
    fn a_gold_ball_in_white_light_is_gold() {
        // In even white light a smooth metal shows its own reflectance, a little above the
        // face-on colour because of the brighter rim.
        let scene = scenes::furnace(GOLD.material(0.15)).unwrap();
        let film = render_image(Arc::new(scene), RenderSettings { width: 32, height: 32, ..RenderSettings::default() }, 64).unwrap();
        let img = film.mean();
        let centre = mean_rgb(&(12..20).flat_map(|y| (12..20).map(move |x| (x, y))).map(|(x, y): (usize, usize)| img[y * 32 + x]).collect::<Vec<_>>());
        let want = GOLD.base_color();
        for k in 0..3 {
            assert!((centre[k] - f64::from(want[k])).abs() < 0.05, "{centre:?}, face-on colour {want}");
        }
        assert!(centre[0] > centre[1] && centre[1] > centre[2]);
    }
}
