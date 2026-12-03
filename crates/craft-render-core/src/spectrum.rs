//! Light by wavelength, as far as an RGB renderer needs it: the colour and brightness of a
//! glowing hot body, and the colours of single wavelengths.
//!
//! Sources: Planck's law of black-body radiation (Planck 1901); the CIE 1931 2° standard
//! observer in the analytic form of Wyman, Sloan and Shirley, "Simple Analytic Approximations to
//! the CIE XYZ Color Matching Functions" (JCGT 2013, the multi-lobe fit); the XYZ to linear
//! sRGB / Rec. 709 matrix of IEC 61966-2-1.

use std::sync::OnceLock;

use glam::Vec3A;

use crate::math::Rgb;

/// Coolest and hottest temperatures the table covers, in kelvin. Below the lower bound a body
/// gives no light a camera would record; above the upper one the colour no longer changes much.
pub const MIN_KELVIN: f32 = 400.0;
pub const MAX_KELVIN: f32 = 40_000.0;

const H: f64 = 6.626_070_15e-34;
const C: f64 = 299_792_458.0;
const K_B: f64 = 1.380_649e-23;

/// Spectral radiance of a black body at `kelvin`, for the wavelength `nm` in nanometres
/// (W · sr⁻¹ · m⁻² · m⁻¹).
pub fn planck(nm: f64, kelvin: f64) -> f64 {
    if !(nm > 0.0 && kelvin > 0.0) {
        return 0.0;
    }
    let l = nm * 1e-9;
    let x = H * C / (l * K_B * kelvin);
    // Past this the exponential overflows and the radiance is zero to every digit kept.
    if x > 700.0 {
        return 0.0;
    }
    2.0 * H * C * C / (l.powi(5) * x.exp_m1())
}

/// One lobe of the fit: a Gaussian with a different width on each side of its peak.
fn lobe(nm: f64, peak: f64, below: f64, above: f64) -> f64 {
    let t = (nm - peak) / if nm < peak { below } else { above };
    (-0.5 * t * t).exp()
}

/// The CIE 1931 colour matching functions at `nm` nanometres.
pub fn cie_xyz(nm: f64) -> [f64; 3] {
    [
        1.056 * lobe(nm, 599.8, 37.9, 31.0) + 0.362 * lobe(nm, 442.0, 16.0, 26.7) - 0.065 * lobe(nm, 501.1, 20.4, 26.2),
        0.821 * lobe(nm, 568.8, 46.9, 40.5) + 0.286 * lobe(nm, 530.9, 16.3, 31.1),
        1.217 * lobe(nm, 437.0, 11.8, 36.0) + 0.681 * lobe(nm, 459.0, 26.0, 13.8),
    ]
}

/// CIE XYZ to linear Rec. 709 / sRGB primaries (D65 white).
pub fn xyz_to_rgb(xyz: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = xyz;
    [
        3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
        -0.969_266_0 * x + 1.876_010_8 * y + 0.041_556_0 * z,
        0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
    ]
}

/// The CIE XYZ of a black body at `kelvin`: Planck's law weighted by the observer, summed over
/// the visible range in 5 nm steps. `Y` is its luminance up to the constant 683 lm/W.
pub fn blackbody_xyz(kelvin: f64) -> [f64; 3] {
    let mut acc = [0.0f64; 3];
    for step in 0..=94u32 {
        let nm = 360.0 + 5.0 * f64::from(step);
        let b = planck(nm, kelvin);
        let m = cie_xyz(nm);
        for k in 0..3 {
            acc[k] += b * m[k] * 5e-9;
        }
    }
    acc
}

/// One table entry: the colour at unit luminance and the natural logarithm of the luminance.
#[derive(Clone, Copy)]
struct Entry {
    color: [f32; 3],
    ln_luminance: f32,
}

/// Table entries per factor of two in temperature.
pub const STEPS_PER_OCTAVE: f32 = 32.0;

fn table() -> &'static [Entry] {
    static TABLE: OnceLock<Vec<Entry>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let n = ((MAX_KELVIN / MIN_KELVIN).log2() * STEPS_PER_OCTAVE).ceil() as usize + 1;
        (0..n)
            .map(|i| {
                let kelvin = f64::from(MIN_KELVIN) * 2f64.powf(i as f64 / f64::from(STEPS_PER_OCTAVE));
                let xyz = blackbody_xyz(kelvin);
                // Colours outside the sRGB gamut (deep reds of cool bodies) are brought to its edge.
                let rgb = xyz_to_rgb(xyz).map(|c| c.max(0.0));
                let lum = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
                if lum > 0.0 && lum.is_finite() {
                    Entry { color: rgb.map(|c| (c / lum) as f32), ln_luminance: xyz[1].max(f64::MIN_POSITIVE).ln() as f32 }
                } else {
                    Entry { color: [0.0; 3], ln_luminance: f32::NEG_INFINITY }
                }
            })
            .collect()
    })
}

/// The table behind [`blackbody_color`] and [`blackbody_relative`], for a copy on another device:
/// one row per step of temperature from [`MIN_KELVIN`] ([`STEPS_PER_OCTAVE`] per factor of two),
/// holding the colour at unit luminance and the natural logarithm of the luminance (`-inf` for a
/// body that gives no light).
pub fn blackbody_table() -> Vec<[f32; 4]> {
    table().iter().map(|e| [e.color[0], e.color[1], e.color[2], e.ln_luminance]).collect()
}

fn lookup(kelvin: f32) -> Option<(Rgb, f32)> {
    if kelvin.is_nan() || kelvin < MIN_KELVIN {
        return None;
    }
    let t = table();
    let x = (kelvin.min(MAX_KELVIN) / MIN_KELVIN).log2() * STEPS_PER_OCTAVE;
    let i = (x.floor() as usize).min(t.len().saturating_sub(2));
    let f = (x - i as f32).clamp(0.0, 1.0);
    let (a, b) = (t.get(i)?, t.get(i + 1)?);
    let color = Vec3A::from_array(a.color).lerp(Vec3A::from_array(b.color), f);
    Some((color, a.ln_luminance + (b.ln_luminance - a.ln_luminance) * f))
}

/// The colour of a black body at `kelvin`, in linear RGB with a luminance of one. Black below
/// [`MIN_KELVIN`] and for values that are not numbers.
pub fn blackbody_color(kelvin: f32) -> Rgb {
    lookup(kelvin).map_or(Vec3A::ZERO, |(c, _)| c)
}

/// The light of a black body at `kelvin` relative to one at `reference` kelvin: the colour of the
/// first, as many times brighter or darker as Planck's law makes it (a body at the reference
/// temperature has a luminance of one). Brightness rises very steeply with temperature, as it
/// does in a real flame.
pub fn blackbody_relative(kelvin: f32, reference: f32) -> Rgb {
    let (Some((color, ln_y)), Some((_, ln_ref))) = (lookup(kelvin), lookup(reference)) else { return Vec3A::ZERO };
    let scale = (ln_y - ln_ref).exp();
    if scale.is_finite() { color * scale } else { Vec3A::ZERO }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::luminance;

    fn chromaticity(kelvin: f64) -> (f64, f64) {
        let [x, y, z] = blackbody_xyz(kelvin);
        (x / (x + y + z), y / (x + y + z))
    }

    #[test]
    fn the_observer_fit_weighs_the_three_curves_alike() {
        // The colour matching functions are normalised to equal areas (an equal-energy spectrum is white).
        let mut area = [0.0f64; 3];
        for nm in 360..=830u32 {
            let m = cie_xyz(f64::from(nm));
            for k in 0..3 {
                area[k] += m[k];
            }
        }
        for k in 0..3 {
            assert!((area[k] / area[1] - 1.0).abs() < 0.01, "{area:?}");
        }
        assert!((area[1] - 106.86).abs() < 0.5, "{area:?}");
    }

    #[test]
    fn black_bodies_lie_on_the_planckian_locus() {
        // Published chromaticities of the locus: CIE illuminant A (2856 K), 6500 K and 10 000 K.
        for (kelvin, x, y) in [(2856.0, 0.4476, 0.4074), (6500.0, 0.3135, 0.3237), (10_000.0, 0.2807, 0.2884)] {
            let (cx, cy) = chromaticity(kelvin);
            assert!((cx - x).abs() < 0.004 && (cy - y).abs() < 0.004, "{kelvin} K: ({cx:.4}, {cy:.4}), expected ({x}, {y})");
        }
    }

    #[test]
    fn hotter_is_brighter_and_bluer() {
        let mut last = 0.0f32;
        let mut last_ratio = f32::INFINITY;
        for kelvin in [800.0f32, 1000.0, 1500.0, 2000.0, 3000.0, 5000.0, 8000.0, 15_000.0] {
            let c = blackbody_color(kelvin);
            assert!((luminance(c) - 1.0).abs() < 1e-3, "{kelvin}: {c}");
            assert!(c.min_element() >= 0.0);
            let ratio = c.x / c.z.max(1e-6);
            assert!(ratio < last_ratio, "{kelvin} K is not bluer than the temperature before it");
            last_ratio = ratio;
            let l = luminance(blackbody_relative(kelvin, 1500.0));
            assert!(l > last, "{kelvin} K is not brighter than the temperature before it");
            last = l;
        }
        assert!((luminance(blackbody_relative(1500.0, 1500.0)) - 1.0).abs() < 1e-3);
        // Total power grows as T⁴ (Stefan–Boltzmann); visible light grows faster while the peak
        // is still in the infrared.
        assert!(luminance(blackbody_relative(2000.0, 1000.0)) > 16.0);
    }

    #[test]
    fn bad_temperatures_are_dark() {
        for kelvin in [f32::NAN, -5.0, 0.0, 100.0, f32::NEG_INFINITY] {
            assert_eq!(blackbody_color(kelvin), Vec3A::ZERO);
            assert_eq!(blackbody_relative(kelvin, 1500.0), Vec3A::ZERO);
        }
        assert_eq!(blackbody_relative(1500.0, f32::NAN), Vec3A::ZERO);
        assert!(blackbody_color(f32::INFINITY).is_finite());
        assert_eq!(planck(0.0, 3000.0), 0.0);
        assert_eq!(planck(500.0, 0.0), 0.0);
        assert_eq!(planck(500.0, 1e-3), 0.0);
    }
}
