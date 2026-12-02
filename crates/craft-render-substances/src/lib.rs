//! Real substances for the Craft render engine, by their measured optical constants.
//!
//! A renderer's material is a set of numbers; this crate holds the numbers that laboratories
//! measured for actual matter, and turns them into the engine's materials and media:
//!
//! - [`metals`]: the complex index of refraction (n and k by wavelength) of eleven metals, and
//!   from it the colour a metal has face on and towards grazing angles;
//! - [`dielectrics`]: the dispersion formulas of glasses, crystals, liquids and plastics, which
//!   give the index of refraction at any visible wavelength (so also how strongly a substance
//!   splits colours);
//! - [`media`]: absorption and scattering coefficients of translucent substances (skin, milk,
//!   marble and others), of clear water and of air;
//! - [`subsurface`]: how far light spreads under the surface of those substances, and the
//!   separable kernel that applies the spread to a picture in two passes.
//!
//! Every table names the publication it comes from. The values were read from the publications
//! or from the refractiveindex.info database (M. N. Polyanskiy, public domain, CC0-1.0), which
//! reproduces them; nothing here is fitted by eye.
//!
//! The engine works in three colour channels. A quantity that depends on wavelength is read at
//! the three wavelengths of [`RGB_WAVELENGTHS`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod dielectrics;
pub mod media;
pub mod metals;
pub mod subsurface;

/// Wavelengths, in micrometres, that stand for the red, green and blue channels: close to the
/// dominant wavelengths of the Rec. 709 / sRGB primaries.
pub const RGB_WAVELENGTHS: [f32; 3] = [0.630, 0.532, 0.465];

/// The Fraunhofer lines by which glass makers state an index and its dispersion, in micrometres:
/// helium d (yellow), hydrogen F (blue) and hydrogen C (red).
pub const D_LINE: f32 = 0.587_56;
pub const F_LINE: f32 = 0.486_13;
pub const C_LINE: f32 = 0.656_27;

/// The share of unpolarized light a smooth conductor reflects, for light arriving at an angle
/// whose cosine to the normal is `cos`, from the conductor's complex index `n + ik` in air (the
/// Fresnel equations; Born and Wolf, "Principles of Optics", section on metal optics).
pub fn conductor_reflectance(cos: f32, n: f32, k: f32) -> f32 {
    if !(n.is_finite() && k.is_finite() && cos.is_finite()) {
        return 1.0;
    }
    let (n, k) = (f64::from(n.max(0.0)), f64::from(k.max(0.0)));
    let c = f64::from(cos.clamp(0.0, 1.0));
    let (c2, s2) = (c * c, 1.0 - c * c);
    let t0 = n * n - k * k - s2;
    let a2b2 = (t0 * t0 + 4.0 * n * n * k * k).sqrt();
    let t1 = a2b2 + c2;
    let a = (0.5 * (a2b2 + t0)).max(0.0).sqrt();
    let t2 = 2.0 * a * c;
    if t1 + t2 <= 0.0 {
        return 1.0;
    }
    let rs = (t1 - t2) / (t1 + t2);
    let t3 = c2 * a2b2 + s2 * s2;
    let t4 = t2 * s2;
    let rp = if t3 + t4 > 0.0 { rs * (t3 - t4) / (t3 + t4) } else { rs };
    (0.5 * (rs + rp)).clamp(0.0, 1.0) as f32
}

/// The share of light a smooth dielectric of index `n` reflects face on.
pub fn dielectric_reflectance(n: f32) -> f32 {
    if !n.is_finite() || n <= 0.0 {
        return 0.0;
    }
    ((n - 1.0) / (n + 1.0)).powi(2)
}

/// A value read from `table` (rows of wavelength in micrometres and a value, in rising
/// wavelength) at `um`, between rows by straight lines; outside the table, its first or last row.
pub(crate) fn tabulated<const N: usize>(table: &[[f32; N]], um: f32, column: usize) -> f32 {
    let value = |row: &[f32; N]| row.get(column).copied().unwrap_or(0.0);
    let wavelength = |row: &[f32; N]| row.first().copied().unwrap_or(0.0);
    let (Some(first), Some(last)) = (table.first(), table.last()) else { return 0.0 };
    if um.is_nan() || um <= wavelength(first) {
        return value(first);
    }
    if um >= wavelength(last) {
        return value(last);
    }
    for pair in table.windows(2) {
        if let [a, b] = pair
            && um <= wavelength(b)
        {
            let span = wavelength(b) - wavelength(a);
            let t = if span > 0.0 { (um - wavelength(a)) / span } else { 0.0 };
            return value(a) + (value(b) - value(a)) * t;
        }
    }
    value(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresnel_matches_its_closed_forms() {
        // Face on: ((n − 1)² + k²) / ((n + 1)² + k²).
        for (n, k) in [(0.2f32, 3.4f32), (1.5, 0.0), (2.9, 3.1), (0.05, 4.4), (1.0, 0.0)] {
            let exact = ((n - 1.0).powi(2) + k * k) / ((n + 1.0).powi(2) + k * k);
            assert!((conductor_reflectance(1.0, n, k) - exact).abs() < 1e-5, "{n} {k}");
            // Everything reflects at grazing incidence; reflectance stays a share.
            assert!((conductor_reflectance(0.0, n, k) - 1.0).abs() < 1e-5);
            for i in 0..=20 {
                let r = conductor_reflectance(i as f32 / 20.0, n, k);
                assert!((0.0..=1.0).contains(&r));
            }
        }
        // Without absorption it is the dielectric's reflectance, and glass has its 4 %.
        assert!((conductor_reflectance(1.0, 1.5, 0.0) - dielectric_reflectance(1.5)).abs() < 1e-6);
        assert!((dielectric_reflectance(1.5) - 0.04).abs() < 1e-6);
        // At Brewster's angle the parallel part vanishes and half of the perpendicular part is left.
        let brewster = (1.0f32 / (1.0 + 1.5f32 * 1.5)).sqrt();
        let rs = ((1.5f32 * 1.5 - 1.0) / (1.5 * 1.5 + 1.0)).powi(2);
        assert!((conductor_reflectance(brewster, 1.5, 0.0) - 0.5 * rs).abs() < 1e-5);
        for bad in [f32::NAN, f32::INFINITY] {
            assert_eq!(conductor_reflectance(0.5, bad, 1.0), 1.0);
            assert_eq!(dielectric_reflectance(bad), 0.0);
        }
        assert_eq!(dielectric_reflectance(-1.0), 0.0);
    }

    #[test]
    fn tables_are_read_between_their_rows_and_held_outside() {
        let t = [[0.4f32, 1.0, 10.0], [0.5, 2.0, 20.0], [0.7, 4.0, 0.0]];
        assert!((tabulated(&t, 0.45, 1) - 1.5).abs() < 1e-5);
        assert!((tabulated(&t, 0.6, 2) - 10.0).abs() < 1e-4);
        assert_eq!(tabulated(&t, 0.1, 1), 1.0);
        assert_eq!(tabulated(&t, 9.0, 1), 4.0);
        assert_eq!(tabulated(&t, f32::NAN, 1), 1.0);
        assert_eq!(tabulated(&t, 0.5, 7), 0.0);
        assert_eq!(tabulated::<3>(&[], 0.5, 1), 0.0);
    }
}
