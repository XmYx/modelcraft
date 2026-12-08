//! The colour of a glowing body from its temperature.
//!
//! A flame's light is mostly soot glowing as a black body. Its spectrum is Planck's law; the
//! colour an eye sees is that spectrum weighted by the CIE 1931 colour matching functions, here
//! in the closed form of Wyman, Sloan and Shirley, "Simple Analytic Approximations to the CIE
//! XYZ Color Matching Functions" (2013), then turned into linear Rec. 709 (sRGB) primaries.

use glam::Vec3;

/// The second radiation constant `h c / k`, in nanometre kelvin.
const C2_NM_K: f64 = 1.438_776_877e7;

/// Planck's law up to a constant factor: the spectral radiance of a black body at `kelvin` at
/// the wavelength `nm`.
pub fn planck(nm: f64, kelvin: f64) -> f64 {
    if nm <= 0.0 || kelvin <= 0.0 {
        return 0.0;
    }
    let x = C2_NM_K / (nm * kelvin);
    // exp overflows far below any visible glow; there the radiance is zero for our purposes.
    if x > 700.0 { 0.0 } else { 1.0e15 / (nm.powi(5) * (x.exp() - 1.0)) }
}

/// One lobe of the fit: a Gaussian with one width below its centre and another above.
fn lobe(nm: f64, centre: f64, below: f64, above: f64) -> f64 {
    let t = (nm - centre) * if nm < centre { below } else { above };
    (-0.5 * t * t).exp()
}

/// The CIE 1931 colour matching functions at a wavelength (the multi-lobe fit).
pub fn colour_matching(nm: f64) -> [f64; 3] {
    let x = 1.056 * lobe(nm, 599.8, 0.0264, 0.0323) + 0.362 * lobe(nm, 442.0, 0.0624, 0.0374) - 0.065 * lobe(nm, 501.1, 0.0490, 0.0382);
    let y = 0.821 * lobe(nm, 568.8, 0.0213, 0.0247) + 0.286 * lobe(nm, 530.9, 0.0613, 0.0322);
    let z = 1.217 * lobe(nm, 437.0, 0.0845, 0.0278) + 0.681 * lobe(nm, 459.0, 0.0385, 0.0725);
    [x, y, z]
}

/// The CIE XYZ colour of a black body at `kelvin` (up to the constant of [`planck`]), by summing
/// the visible spectrum in steps of 5 nm.
pub fn blackbody_xyz(kelvin: f64) -> [f64; 3] {
    let mut sum = [0.0f64; 3];
    for step in 0..=80 {
        let nm = 380.0 + 5.0 * f64::from(step);
        let radiance = planck(nm, kelvin);
        let cmf = colour_matching(nm);
        for (s, c) in sum.iter_mut().zip(cmf) {
            *s += radiance * c * 5.0;
        }
    }
    sum
}

/// CIE XYZ to linear Rec. 709 primaries with a D65 white (IEC 61966-2-1).
pub fn xyz_to_rgb(xyz: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = xyz;
    [
        3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
        -0.969_266_0 * x + 1.876_010_8 * y + 0.041_556_0 * z,
        0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
    ]
}

/// The linear RGB radiance of a black body at `kelvin`, up to a constant; colours a display
/// cannot show (the deep red of a cool flame) are brought to its edge.
pub fn blackbody_rgb(kelvin: f64) -> [f64; 3] {
    xyz_to_rgb(blackbody_xyz(kelvin)).map(|c| c.max(0.0))
}

/// Coolest and hottest temperatures of the table, and its step.
const TABLE_FROM: f32 = 400.0;
const TABLE_TO: f32 = 4000.0;
const TABLE_STEP: f32 = 25.0;

/// The glow of a flame: black-body colour by temperature, scaled so that a body at the
/// reference temperature has a luminance of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    reference: f32,
    table: Vec<Vec3>,
}

impl Glow {
    /// A glow whose brightness is one at `reference` kelvin (clamped to 800..=4000).
    pub fn new(reference: f32) -> Glow {
        let reference = if reference.is_finite() { reference.clamp(800.0, TABLE_TO) } else { 2000.0 };
        let luminance = blackbody_xyz(f64::from(reference))[1].max(1e-300);
        let entries = ((TABLE_TO - TABLE_FROM) / TABLE_STEP) as usize + 1;
        let table = (0..entries)
            .map(|n| {
                let kelvin = f64::from(TABLE_FROM + TABLE_STEP * n as f32);
                let rgb = blackbody_rgb(kelvin).map(|c| (c / luminance) as f32);
                Vec3::from_array(rgb)
            })
            .collect();
        Glow { reference, table }
    }

    pub fn reference(&self) -> f32 {
        self.reference
    }

    /// The linear RGB radiance at `kelvin`, relative to the reference temperature. Below the
    /// table (400 K) nothing glows visibly; above it (4000 K) the hottest entry is used.
    pub fn colour(&self, kelvin: f32) -> Vec3 {
        if !kelvin.is_finite() || kelvin <= TABLE_FROM {
            return Vec3::ZERO;
        }
        let at = ((kelvin - TABLE_FROM) / TABLE_STEP).min((self.table.len().max(1) - 1) as f32);
        let low = at.floor() as usize;
        let (Some(a), Some(b)) = (self.table.get(low), self.table.get((low + 1).min(self.table.len().saturating_sub(1)))) else { return Vec3::ZERO };
        a.lerp(*b, at - low as f32)
    }

    /// The light a cell gives off: its flame amount times the glow at its temperature.
    pub fn radiance(&self, kelvin: f32, flame: f32) -> Vec3 {
        if flame.is_finite() && flame > 0.0 { self.colour(kelvin) * flame.min(1.0) } else { Vec3::ZERO }
    }
}
