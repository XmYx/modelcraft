//! Transparent substances by their measured index of refraction: glasses, crystals, liquids and
//! plastics. Each carries the dispersion formula its publication fitted to the measurements, so
//! the index is known at every visible wavelength, and with it how strongly the substance splits
//! white light into colours (its Abbe number).
//!
//! The engine bends all three colour channels alike for now and uses the index at the yellow
//! helium line; [`Dielectric::index_rgb`] gives the per-channel values a dispersing glass needs.

use craft_render_core::Material;

use crate::{C_LINE, D_LINE, F_LINE, RGB_WAVELENGTHS, tabulated};

/// How an index of refraction depends on the wavelength `λ` in micrometres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dispersion {
    /// Sellmeier's formula with resonance wavelengths: `n² = 1 + offset + Σ b λ² / (λ² − l²)`,
    /// each term given as `[b, l]`.
    Sellmeier { offset: f64, terms: &'static [[f64; 2]] },
    /// Sellmeier's formula with squared resonance wavelengths: `n² = 1 + Σ b λ² / (λ² − c)`,
    /// each term given as `[b, c]`.
    SellmeierSquared { terms: &'static [[f64; 2]] },
    /// `n² = a + b / (λ² − c)`.
    Pole { a: f64, b: f64, c: f64 },
    /// Cauchy's formula: `n = a + b / λ² + c / λ⁴`.
    Cauchy { a: f64, b: f64, c: f64 },
    /// Measured values: rows of wavelength and index.
    Table(&'static [[f32; 2]]),
}

/// A transparent substance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dielectric {
    pub name: &'static str,
    /// The publication the formula is from.
    pub source: &'static str,
    pub dispersion: Dispersion,
    /// The wavelengths, in micrometres, the formula was fitted over; outside them the index at the
    /// nearer end is used.
    pub range: [f32; 2],
}

pub const FUSED_SILICA: Dielectric = Dielectric {
    name: "fused silica",
    source: "Malitson, J. Opt. Soc. Am. 55, 1205 (1965)",
    dispersion: Dispersion::Sellmeier { offset: 0.0, terms: &[[0.6961663, 0.0684043], [0.4079426, 0.1162414], [0.8974794, 9.896161]] },
    range: [0.21, 6.7],
};

pub const CROWN_GLASS: Dielectric = Dielectric {
    name: "borosilicate crown glass",
    source: "SCHOTT optical glass catalogue (2017), N-BK7",
    dispersion: Dispersion::SellmeierSquared { terms: &[[1.03961212, 0.00600069867], [0.231792344, 0.0200179144], [1.01046945, 103.560653]] },
    range: [0.3, 2.5],
};

pub const FLINT_GLASS: Dielectric = Dielectric {
    name: "flint glass",
    source: "SCHOTT optical glass catalogue (2017), N-SF10",
    dispersion: Dispersion::SellmeierSquared { terms: &[[1.62153902, 0.0122241457], [0.256287842, 0.0595736775], [1.64447552, 147.468793]] },
    range: [0.38, 2.5],
};

pub const DENSE_FLINT_GLASS: Dielectric = Dielectric {
    name: "dense flint glass",
    source: "SCHOTT optical glass catalogue (2017), N-SF11",
    dispersion: Dispersion::SellmeierSquared { terms: &[[1.73759695, 0.013188707], [0.313747346, 0.0623068142], [1.89878101, 155.23629]] },
    range: [0.37, 2.5],
};

pub const WATER: Dielectric = Dielectric {
    name: "water",
    source: "Daimon and Masumura, Appl. Opt. 46, 3811 (2007), distilled water at 20 °C",
    dispersion: Dispersion::SellmeierSquared {
        terms: &[[5.684027565e-1, 5.101829712e-3], [1.726177391e-1, 1.821153936e-2], [2.086189578e-2, 2.620722293e-2], [1.130748688e-1, 1.069792721e1]],
    },
    range: [0.182, 1.129],
};

pub const ICE: Dielectric = Dielectric {
    name: "ice",
    source: "Warren and Brandt, J. Geophys. Res. 113, D14220 (2008), water ice at −7 °C",
    dispersion: Dispersion::Table(&[[0.45, 1.3157], [0.55, 1.3110], [0.65, 1.3080]]),
    range: [0.45, 0.65],
};

pub const DIAMOND: Dielectric = Dielectric {
    name: "diamond",
    source: "Peter, Z. Phys. 15, 358 (1923)",
    dispersion: Dispersion::Sellmeier { offset: 0.0, terms: &[[0.3306, 0.1750], [4.3356, 0.1060]] },
    range: [0.226, 0.760],
};

pub const SAPPHIRE: Dielectric = Dielectric {
    name: "sapphire",
    source: "Malitson and Dodge, J. Opt. Soc. Am. 62, 1405 (1972), ordinary ray",
    dispersion: Dispersion::Sellmeier { offset: 0.0, terms: &[[1.4313493, 0.0726631], [0.65054713, 0.1193242], [5.3414021, 18.028251]] },
    range: [0.20, 5.0],
};

pub const FLUORITE: Dielectric = Dielectric {
    name: "fluorite",
    source: "Malitson, Appl. Opt. 2, 1103 (1963), calcium fluoride at 24 °C",
    dispersion: Dispersion::Sellmeier { offset: 0.0, terms: &[[0.5675888, 0.050263605], [0.4710914, 0.1003909], [3.8484723, 34.649040]] },
    range: [0.23, 9.7],
};

pub const ROCK_SALT: Dielectric = Dielectric {
    name: "rock salt",
    source: "Li, J. Phys. Chem. Ref. Data 5, 329 (1976), sodium chloride",
    dispersion: Dispersion::Sellmeier {
        offset: 0.00055,
        terms: &[[0.19800, 0.050], [0.48398, 0.100], [0.38696, 0.128], [0.25998, 0.158], [0.08796, 40.50], [3.17064, 60.98], [0.30038, 120.34]],
    },
    range: [0.2, 30.0],
};

pub const RUTILE: Dielectric = Dielectric {
    name: "rutile",
    source: "DeVore, J. Opt. Soc. Am. 41, 416 (1951), titanium dioxide, ordinary ray",
    dispersion: Dispersion::Pole { a: 5.913, b: 0.2441, c: 0.0803 },
    range: [0.43, 1.53],
};

pub const CUBIC_ZIRCONIA: Dielectric = Dielectric {
    name: "cubic zirconia",
    source: "Wood and Nassau, Appl. Opt. 21, 2978 (1982), zirconia with 12 mol % yttria",
    dispersion: Dispersion::Sellmeier { offset: 0.0, terms: &[[1.347091, 0.062543], [2.117788, 0.166739], [9.452943, 24.320570]] },
    range: [0.361, 5.135],
};

pub const SILICON_CARBIDE: Dielectric = Dielectric {
    name: "silicon carbide",
    source: "Shaffer, Appl. Opt. 10, 1034 (1971), cubic silicon carbide",
    dispersion: Dispersion::Cauchy { a: 2.5538, b: 0.0342, c: 0.0 },
    range: [0.467, 0.691],
};

const PLASTICS: &str = "Sultanova, Kasarova and Nikolov, Acta Phys. Pol. A 116, 585 (2009)";

pub const ACRYLIC: Dielectric =
    Dielectric { name: "acrylic", source: PLASTICS, dispersion: Dispersion::SellmeierSquared { terms: &[[1.1819, 0.011313]] }, range: [0.4368, 1.052] };

pub const POLYCARBONATE: Dielectric =
    Dielectric { name: "polycarbonate", source: PLASTICS, dispersion: Dispersion::SellmeierSquared { terms: &[[1.4182, 0.021304]] }, range: [0.4368, 1.052] };

pub const POLYSTYRENE: Dielectric =
    Dielectric { name: "polystyrene", source: PLASTICS, dispersion: Dispersion::SellmeierSquared { terms: &[[1.4435, 0.020216]] }, range: [0.4368, 1.052] };

pub const ETHANOL: Dielectric = Dielectric {
    name: "ethanol",
    source: "Rheims, Köser and Wriedt, Meas. Sci. Technol. 8, 601 (1997), at 20 °C",
    dispersion: Dispersion::Cauchy { a: 1.35265, b: 0.00306, c: 0.00002 },
    range: [0.4765, 0.83],
};

/// Every substance in this module.
pub const ALL: &[Dielectric] = &[
    FUSED_SILICA,
    CROWN_GLASS,
    FLINT_GLASS,
    DENSE_FLINT_GLASS,
    WATER,
    ICE,
    DIAMOND,
    SAPPHIRE,
    FLUORITE,
    ROCK_SALT,
    RUTILE,
    CUBIC_ZIRCONIA,
    SILICON_CARBIDE,
    ACRYLIC,
    POLYCARBONATE,
    POLYSTYRENE,
    ETHANOL,
];

/// The substance called `name` (lower case, as in [`Dielectric::name`]).
pub fn by_name(name: &str) -> Option<Dielectric> {
    ALL.iter().copied().find(|d| d.name == name)
}

impl Dielectric {
    /// The index of refraction at `um` micrometres.
    pub fn index(&self, um: f32) -> f32 {
        let um = if um.is_finite() { um.clamp(self.range[0], self.range[1]) } else { D_LINE.clamp(self.range[0], self.range[1]) };
        let l2 = f64::from(um) * f64::from(um);
        let squared = |sum: f64| if sum > 0.0 { sum.sqrt() } else { 1.0 };
        let n = match self.dispersion {
            Dispersion::Sellmeier { offset, terms } => squared(1.0 + offset + terms.iter().map(|[b, l]| b * l2 / (l2 - l * l)).sum::<f64>()),
            Dispersion::SellmeierSquared { terms } => squared(1.0 + terms.iter().map(|[b, c]| b * l2 / (l2 - c)).sum::<f64>()),
            Dispersion::Pole { a, b, c } => squared(a + b / (l2 - c)),
            Dispersion::Cauchy { a, b, c } => a + b / l2 + c / (l2 * l2),
            Dispersion::Table(rows) => f64::from(tabulated(rows, um, 1)),
        };
        if n.is_finite() { n.clamp(1.0, 5.0) as f32 } else { 1.0 }
    }

    /// The index at the yellow helium line, the one data sheets quote.
    pub fn index_d(&self) -> f32 {
        self.index(D_LINE)
    }

    /// The index for the red, green and blue channels.
    pub fn index_rgb(&self) -> [f32; 3] {
        RGB_WAVELENGTHS.map(|um| self.index(um))
    }

    /// The Abbe number: high for a substance that splits colours little (crown glass, about 64),
    /// low for one that splits them strongly (flint glass, about 28).
    pub fn abbe(&self) -> f32 {
        let spread = self.index(F_LINE) - self.index(C_LINE);
        if spread > 0.0 { (self.index_d() - 1.0) / spread } else { f32::INFINITY }
    }

    /// A clear solid of this substance with the given surface roughness (0 is polished).
    pub fn material(&self, roughness: f32) -> Material {
        Material::glass(self.index_d(), roughness)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glass_formulas_give_the_catalogue_values() {
        // Index at the d line and Abbe number as the maker's data sheets state them.
        for (glass, nd, vd) in [(CROWN_GLASS, 1.5168, 64.17), (FLINT_GLASS, 1.72828, 28.53), (DENSE_FLINT_GLASS, 1.78472, 25.68)] {
            assert!((glass.index_d() - nd).abs() < 3e-5, "{}: {}", glass.name, glass.index_d());
            assert!((glass.abbe() - vd).abs() < 0.03, "{}: {}", glass.name, glass.abbe());
        }
    }

    #[test]
    fn every_substance_has_its_known_index() {
        // Values at the sodium or helium yellow line as handbooks list them (water against a
        // vacuum, as its publication measured it; handbooks give 1.3330 against air).
        for (substance, n, tolerance) in [
            (FUSED_SILICA, 1.4585, 2e-4),
            (WATER, 1.3334, 2e-4),
            (ICE, 1.3099, 1e-3),
            (DIAMOND, 2.4175, 1e-3),
            (SAPPHIRE, 1.7682, 5e-4),
            (FLUORITE, 1.4338, 2e-4),
            (ROCK_SALT, 1.5443, 5e-4),
            (RUTILE, 2.613, 3e-3),
            (CUBIC_ZIRCONIA, 2.158, 3e-3),
            (SILICON_CARBIDE, 2.653, 3e-3),
            (ACRYLIC, 1.4906, 1e-3),
            (POLYCARBONATE, 1.585, 1e-3),
            (POLYSTYRENE, 1.5916, 1e-3),
            (ETHANOL, 1.3616, 5e-4),
        ] {
            assert!((substance.index_d() - n).abs() < tolerance, "{}: {}", substance.name, substance.index_d());
        }
    }

    #[test]
    fn blue_bends_more_than_red_in_all_of_them() {
        for d in ALL {
            let [r, g, b] = d.index_rgb();
            assert!(b > g && g > r, "{}: {r} {g} {b}", d.name);
            assert!(d.abbe() > 5.0 && d.abbe() < 120.0, "{}: {}", d.name, d.abbe());
            assert!(d.range[0] < d.range[1]);
            // Outside the fitted range, and for values that are not numbers, the index stays sane.
            for um in [0.0, 1e-9, 1e9, f32::NAN, f32::INFINITY, -1.0] {
                let n = d.index(um);
                assert!((1.0..=5.0).contains(&n), "{}: {n} at {um}", d.name);
            }
            assert_eq!(by_name(d.name), Some(*d));
            let m = d.material(0.0);
            assert!(m.is_transmissive() && m == m.sanitized() && m.specular_ior == d.index_d());
        }
        assert_eq!(by_name("glass"), None);
        // Flint splits colours more than crown, diamond more than water; fluorite least of all.
        assert!(FLINT_GLASS.abbe() < CROWN_GLASS.abbe() && FLUORITE.abbe() > CROWN_GLASS.abbe());
        let spread = |d: &Dielectric| d.index(F_LINE) - d.index(C_LINE);
        assert!(spread(&DIAMOND) > 3.0 * spread(&WATER));
    }
}
