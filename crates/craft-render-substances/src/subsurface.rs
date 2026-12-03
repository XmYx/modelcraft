//! Light that enters a translucent substance and comes out somewhere else: how far it spreads,
//! and a fast way to apply that spread to a picture.
//!
//! - The spread is the dipole diffusion profile of Jensen, Marschner, Levoy and Hanrahan, "A
//!   Practical Model for Subsurface Light Transport", SIGGRAPH 2001: for the measured
//!   coefficients of [`crate::media`] it says how much light leaves the surface at a distance
//!   `r` from where it entered.
//! - The fast way is the separable kernel of Jimenez, Zsolnai, Jarabo, Freude, Auzinger, Wu,
//!   von der Pahlen, Wimmer and Gutierrez, "Separable Subsurface Scattering", Computer Graphics
//!   Forum 34 (6), 2015. Blurring a picture with a round profile costs the square of the profile's
//!   width per pixel; that paper replaces the round profile by a single kernel applied once along
//!   the rows and once along the columns, which is what makes skin, marble and wax affordable in
//!   a live preview. The kernel built here is the one the paper obtains by integrating the
//!   profile along one axis: it gives exactly the round profile's result wherever the light
//!   varies in one direction only (the edge of a shadow, a strip of light), and an approximation
//!   elsewhere.
//!
//! Károly Zsolnai-Fehér, second author of that paper, has since explained more rendering
//! research to more people than anybody else. This module is the engine's nod to him: hold on to
//! your papers.
//!
//! The functions here are the reference: a kernel and a filter on the processor, tested against
//! the round profile. A viewport applies the same kernel in a shader, scaled by depth.

use std::f64::consts::PI;

use glam::Vec3;

use crate::media::Scatterer;

/// Most taps on one side of a kernel's centre.
pub const MAX_HALF_TAPS: usize = 256;
/// Largest picture side the reference filter accepts.
pub const MAX_FILTER_SIDE: usize = 4096;

/// One colour channel of a dipole: lengths in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dipole {
    /// Share of the light met that is scattered on, after reduction.
    albedo: f64,
    /// How fast light dies away with distance inside the substance (the effective transport coefficient).
    sigma_tr: f64,
    /// Depth of the light source that stands for the incoming beam, one mean free path down.
    z_real: f64,
    /// Height of the mirrored, negative source above the surface that makes the surface a boundary.
    z_virtual: f64,
}

impl Dipole {
    fn new(reduced_scattering: f32, absorption: f32, index: f32) -> Dipole {
        let clean = |v: f32| if v.is_finite() { f64::from(v).clamp(0.0, 1e6) } else { 0.0 };
        let (ss, sa) = (clean(reduced_scattering), clean(absorption).max(1e-9));
        let extinction = (ss + sa).max(1e-9);
        let eta = if index.is_finite() { f64::from(index).clamp(1.0, 5.0) } else { 1.3 };
        // Diffuse Fresnel reflectance of the boundary, the rational fit the paper uses.
        let fdr = (-1.440 / (eta * eta) + 0.710 / eta + 0.668 + 0.0636 * eta).clamp(0.0, 0.999);
        let a = (1.0 + fdr) / (1.0 - fdr);
        let z_real = 1.0 / extinction;
        Dipole { albedo: ss / extinction, sigma_tr: (3.0 * sa * extinction).sqrt(), z_real, z_virtual: z_real * (1.0 + 4.0 / 3.0 * a) }
    }

    /// Light leaving the surface per unit area at distance `r` from where a unit of light entered.
    fn at(&self, r: f64) -> f64 {
        let term = |z: f64| {
            let d = (r * r + z * z).sqrt();
            z * (self.sigma_tr * d + 1.0) * (-self.sigma_tr * d).exp() / (d * d * d)
        };
        self.albedo / (4.0 * PI) * (term(self.z_real) + term(self.z_virtual))
    }

    /// All the light that comes back out: the profile summed over the whole surface (closed form).
    fn total(&self) -> f64 {
        0.5 * self.albedo * ((-self.sigma_tr * self.z_real).exp() + (-self.sigma_tr * self.z_virtual).exp())
    }

    /// The profile summed along a line at distance `x` from the entry point.
    fn along_line(&self, x: f64) -> f64 {
        // The integrand has a peak as wide as the source's depth and a tail that dies at the
        // rate of the transport coefficient: steps grow from the one scale to the other.
        let reach = 40.0 / self.sigma_tr.max(1e-9) + 8.0 * self.z_virtual;
        const STEPS: usize = 2048;
        let mut sum = 0.0;
        let mut previous = (0.0, self.at(x.abs()));
        for i in 1..=STEPS {
            let t = i as f64 / STEPS as f64;
            let y = reach * t * t * t;
            let value = self.at((x * x + y * y).sqrt());
            sum += 0.5 * (value + previous.1) * (y - previous.0);
            previous = (y, value);
        }
        2.0 * sum
    }
}

/// The diffusion profile of a substance, for red, green and blue. Distances are in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    channels: [Dipole; 3],
}

impl Profile {
    pub fn new(substance: &Scatterer) -> Profile {
        let channel = |k: usize| Dipole::new(substance.reduced_scattering[k], substance.absorption[k], substance.index);
        Profile { channels: [channel(0), channel(1), channel(2)] }
    }

    /// Light leaving the surface, per square millimetre, `r` millimetres from where a unit of
    /// light entered.
    pub fn at(&self, r: f32) -> Vec3 {
        let r = if r.is_finite() { f64::from(r.abs()) } else { return Vec3::ZERO };
        Vec3::from(self.channels.map(|c| c.at(r) as f32))
    }

    /// The share of the light entering the substance that comes back out by diffusion: the colour
    /// of the substance in even light, apart from the reflection at its surface.
    pub fn reflectance(&self) -> Vec3 {
        Vec3::from(self.channels.map(|c| c.total() as f32))
    }

    /// The distance, in millimetres, within which the given share of the returning light comes
    /// out, for the channel that spreads furthest: how wide a kernel has to be.
    pub fn reach(&self, share: f32) -> f32 {
        let share = if share.is_finite() { f64::from(share).clamp(0.0, 0.999) } else { 0.99 };
        let mut widest = 0.0f64;
        for c in &self.channels {
            let total = c.total();
            if total <= 0.0 {
                continue;
            }
            // Sum outwards in rings until the share is reached.
            let step = 0.05 * c.z_real.min(1.0 / c.sigma_tr.max(1e-9));
            let (mut r, mut acc) = (0.0f64, 0.0f64);
            for _ in 0..200_000 {
                acc += c.at(r + 0.5 * step) * 2.0 * PI * (r + 0.5 * step) * step;
                r += step;
                if acc >= share * total {
                    break;
                }
            }
            widest = widest.max(r);
        }
        widest as f32
    }
}

/// A kernel that spreads light as a profile does when applied along the rows of a picture and
/// then along its columns.
#[derive(Clone, Debug, PartialEq)]
pub struct SeparableKernel {
    /// Distance between neighbouring taps, in millimetres.
    pub spacing: f32,
    /// Weights by colour channel from the centre outwards (the kernel is symmetric; the centre
    /// counts once and every other tap on both sides). Each channel adds up to one.
    pub weights: Vec<[f32; 3]>,
}

impl SeparableKernel {
    /// The kernel of `profile` for taps `spacing` millimetres apart, `half_taps` of them on
    /// either side of the centre (at most [`MAX_HALF_TAPS`]).
    pub fn new(profile: &Profile, spacing: f32, half_taps: usize) -> SeparableKernel {
        let spacing = if spacing.is_finite() && spacing > 0.0 { spacing } else { 1.0 };
        let half = half_taps.min(MAX_HALF_TAPS);
        let mut weights = vec![[0.0f32; 3]; half + 1];
        for (k, channel) in profile.channels.iter().enumerate() {
            // The weight of a tap is the line-summed profile over the tap's own width.
            const PARTS: usize = 8;
            let step = f64::from(spacing);
            let mut column = vec![0.0f64; half + 1];
            for (i, w) in column.iter_mut().enumerate() {
                for part in 0..PARTS {
                    let x = (i as f64 - 0.5 + (part as f64 + 0.5) / PARTS as f64) * step;
                    *w += channel.along_line(x) * step / PARTS as f64;
                }
            }
            // What falls outside the kernel is given back in proportion, so no light is lost.
            let total = column.first().copied().unwrap_or(0.0) + 2.0 * column.iter().skip(1).sum::<f64>();
            for (w, value) in weights.iter_mut().zip(&column) {
                w[k] = if total > 0.0 && total.is_finite() { (value / total) as f32 } else { 0.0 };
            }
            if !(total > 0.0 && total.is_finite())
                && let Some(centre) = weights.first_mut()
            {
                centre[k] = 1.0;
            }
        }
        SeparableKernel { spacing, weights }
    }

    fn pass(&self, image: &[[f32; 3]], width: usize, height: usize, along_rows: bool) -> Vec<[f32; 3]> {
        let mut out = vec![[0.0f32; 3]; image.len()];
        for y in 0..height {
            for x in 0..width {
                let mut acc = [0.0f32; 3];
                for (i, w) in self.weights.iter().enumerate() {
                    for side in [-1i64, 1] {
                        if i == 0 && side == 1 {
                            continue;
                        }
                        // At the picture's edge the outermost pixel continues.
                        let (sx, sy) = if along_rows {
                            ((x as i64 + side * i as i64).clamp(0, width as i64 - 1) as usize, y)
                        } else {
                            (x, (y as i64 + side * i as i64).clamp(0, height as i64 - 1) as usize)
                        };
                        let p = image.get(sy * width + sx).copied().unwrap_or([0.0; 3]);
                        for k in 0..3 {
                            acc[k] += w[k] * if p[k].is_finite() { p[k] } else { 0.0 };
                        }
                    }
                }
                if let Some(o) = out.get_mut(y * width + x) {
                    *o = acc;
                }
            }
        }
        out
    }

    /// Spread the light in `image` (rows from the top, pixels [`SeparableKernel::spacing`] apart)
    /// as the substance does: one pass along the rows, one along the columns. `None` when the
    /// size does not match the image or is larger than [`MAX_FILTER_SIDE`].
    pub fn filter(&self, image: &[[f32; 3]], width: usize, height: usize) -> Option<Vec<[f32; 3]>> {
        if width == 0 || height == 0 || width > MAX_FILTER_SIDE || height > MAX_FILTER_SIDE || width.checked_mul(height) != Some(image.len()) {
            return None;
        }
        Some(self.pass(&self.pass(image, width, height, true), width, height, false))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{ALL, MARBLE, SKIN_1, WHOLE_MILK};

    #[test]
    fn the_profiles_return_the_light_the_paper_measured() {
        // The "diffuse reflectance" column of the paper's table, which its coefficients were
        // fitted to reproduce.
        let measured: [(&str, [f32; 3]); 11] = [
            ("apple", [0.85, 0.84, 0.53]),
            ("chicken 1", [0.31, 0.15, 0.10]),
            ("chicken 2", [0.32, 0.16, 0.10]),
            ("cream", [0.98, 0.90, 0.73]),
            ("ketchup", [0.16, 0.01, 0.00]),
            ("marble", [0.83, 0.79, 0.75]),
            ("potato", [0.77, 0.62, 0.21]),
            ("skim milk", [0.81, 0.81, 0.69]),
            ("skin 1", [0.44, 0.22, 0.13]),
            ("skin 2", [0.63, 0.44, 0.34]),
            ("whole milk", [0.91, 0.88, 0.76]),
        ];
        for (name, want) in measured {
            let substance = crate::media::by_name(name).unwrap();
            let got = Profile::new(&substance).reflectance();
            let albedo = substance.reduced_albedo();
            for k in 0..3 {
                // Diffusion describes bright, strongly scattering channels well; for dark ones the
                // paper itself calls its parameters less accurate.
                let tolerance = if albedo[k] > 0.95 { 0.012 } else { 0.04 };
                assert!((got[k] - want[k]).abs() < tolerance, "{name}: {got}, the paper has {want:?}");
            }
        }
        assert_eq!(measured.len(), ALL.len());
    }

    #[test]
    fn the_profile_adds_up_to_its_closed_form_in_rings_and_in_lines() {
        for substance in [SKIN_1, MARBLE, WHOLE_MILK] {
            let profile = Profile::new(&substance);
            for (k, c) in profile.channels.iter().enumerate() {
                // Rings around the entry point.
                let step = 0.02 * c.z_real;
                let mut rings = 0.0;
                for i in 0..400_000 {
                    let r = (i as f64 + 0.5) * step;
                    rings += c.at(r) * 2.0 * PI * r * step;
                }
                assert!((rings / c.total() - 1.0).abs() < 0.01, "{} channel {k}: {rings} against {}", substance.name, c.total());
                // Lines beside it: the same light, cut the other way.
                let reach = 30.0 / c.sigma_tr;
                let n = 3000;
                let mut lines = 0.0;
                for i in 0..n {
                    let x = (i as f64 + 0.5) / n as f64 * reach;
                    lines += 2.0 * c.along_line(x) * reach / n as f64;
                }
                assert!((lines / c.total() - 1.0).abs() < 0.02, "{} channel {k}: {lines} against {}", substance.name, c.total());
            }
            // Further from the entry point there is less light, and red travels furthest in skin.
            assert!(profile.at(0.1).x > profile.at(1.0).x && profile.at(1.0).x > profile.at(5.0).x);
        }
        let skin = Profile::new(&SKIN_1);
        assert!(skin.at(3.0).x > 4.0 * skin.at(3.0).z, "{}", skin.at(3.0));
        assert_eq!(skin.at(f32::NAN), Vec3::ZERO);
        assert_eq!(skin.at(-2.0), skin.at(2.0));
        let (near, far) = (skin.reach(0.5), skin.reach(0.95));
        assert!(near > 0.2 && far > 2.0 * near && far < 60.0, "{near} {far}");
        assert!(skin.reach(f32::NAN).is_finite());
    }

    #[test]
    fn kernels_keep_the_light_and_spread_red_furthest_in_skin() {
        let kernel = SeparableKernel::new(&Profile::new(&SKIN_1), 0.25, 48);
        assert_eq!(kernel.weights.len(), 49);
        for k in 0..3 {
            let total = kernel.weights[0][k] + 2.0 * kernel.weights[1..].iter().map(|w| w[k]).sum::<f32>();
            assert!((total - 1.0).abs() < 1e-4, "channel {k}: {total}");
            assert!(kernel.weights.windows(2).all(|w| w[0][k] >= w[1][k] && w[1][k] >= 0.0));
        }
        // Blue stays near the centre; red reaches the far taps.
        assert!(kernel.weights[0][2] > kernel.weights[0][0] && kernel.weights[30][0] > 5.0 * kernel.weights[30][2]);
        // An even picture stays as it is, whatever the kernel.
        let flat = vec![[0.5f32, 0.25, 1.0]; 12 * 9];
        let out = kernel.filter(&flat, 12, 9).unwrap();
        assert!(out.iter().all(|p| (p[0] - 0.5).abs() < 1e-4 && (p[1] - 0.25).abs() < 1e-4 && (p[2] - 1.0).abs() < 1e-4));
        // Sizes that do not fit, and settings that are not numbers.
        assert!(kernel.filter(&flat, 11, 9).is_none() && kernel.filter(&flat, 0, 9).is_none() && kernel.filter(&[], 0, 0).is_none());
        assert!(kernel.filter(&flat, usize::MAX, 2).is_none());
        let odd = SeparableKernel::new(&Profile::new(&SKIN_1), f32::NAN, 100_000);
        assert_eq!((odd.spacing, odd.weights.len()), (1.0, MAX_HALF_TAPS + 1));
        let dark = Scatterer { reduced_scattering: [f32::NAN, 0.0, -1.0], absorption: [f32::INFINITY, 0.0, f32::NAN], index: f32::NAN, ..SKIN_1 };
        let nothing = SeparableKernel::new(&Profile::new(&dark), 1.0, 4);
        assert!(nothing.weights.iter().flatten().all(|w| w.is_finite()));
        assert!(nothing.filter(&[[f32::NAN, 1.0, 1.0]; 4], 2, 2).unwrap().iter().flatten().all(|v| v.is_finite()));
    }

    /// The share of light entering a deep slab of `substance` face on that comes back out of its
    /// top, by random walks through the path tracer's subsurface medium.
    fn walked_reflectance(substance: &Scatterer, walks: u32) -> Vec3 {
        use craft_render_core::SceneBuilder;
        use craft_render_core::sampler::Sampler;
        use craft_render_core::shapes::cuboid;
        use craft_render_core::subsurface::walk;
        use glam::Vec3A;
        // In millimetres; the slab is hundreds of mean free paths wide and deep.
        let material = substance.subsurface_material(1.0);
        let reach = 400.0 * material.subsurface_radius;
        let mut b = SceneBuilder::new();
        let m = b.add_material(material).unwrap();
        b.add_mesh(&cuboid(Vec3::new(-reach, -reach, -reach), Vec3::new(reach, 0.0, reach)), glam::Mat4::IDENTITY, m).unwrap();
        let scene = b.build();
        let inside = scene.materials[0].subsurface().unwrap();
        // The material reproduces the measured coefficients.
        for k in 0..3 {
            let (s, a) = (substance.reduced_scattering[k], substance.absorption[k]);
            assert!((inside.extinction[k] / (s + a) - 1.0).abs() < 1e-3, "{}: {inside:?}", substance.name);
            assert!((inside.scattering[k] / s - 1.0).abs() < 2e-3, "{}: {inside:?}", substance.name);
        }
        let mut sum = Vec3A::ZERO;
        for i in 0..walks {
            let mut beta = Vec3A::ONE;
            let mut sampler = Sampler::new(0x51ab, i);
            if let Some(exit) = walk(&scene, Vec3A::ZERO, Vec3A::Y, -Vec3A::Y, &inside, substance.index, &mut sampler, &mut beta)
                && exit.ng.y > 0.5
            {
                sum += beta;
            }
        }
        Vec3::from(sum / walks as f32)
    }

    #[test]
    fn random_walks_in_a_slab_return_the_light_the_dipole_predicts() {
        // The dipole is the diffusion approximation; the walk is the transport itself. They agree
        // closely where scattering dominates and drift apart as absorption grows (the paper notes
        // the same for its dark channels).
        for substance in crate::media::ALL {
            let walked = walked_reflectance(substance, 20_000);
            let dipole = Profile::new(substance).reflectance();
            let albedo = substance.reduced_albedo();
            eprintln!("{}: walked {walked}, dipole {dipole}, reduced albedo {albedo}", substance.name);
            for k in 0..3 {
                if albedo[k] <= 0.9993 {
                    // Measured on 2026-12-03: at most 0.023 apart (marble red, 0.808 and 0.830).
                    assert!((walked[k] - dipole[k]).abs() < 0.03, "{} channel {k}: walked {walked}, dipole {dipole}", substance.name);
                } else {
                    // Nearly lossless channels (cream red and green, whole milk red) walk so long that the
                    // step bound absorbs some of the light: up to 8 % less than the dipole.
                    assert!(walked[k] < dipole[k] + 0.01 && walked[k] > 0.9 * dipole[k], "{} channel {k}: walked {walked}, dipole {dipole}", substance.name);
                }
            }
        }
    }

    /// The picture blurred with the round profile itself: every pixel gathers from every pixel.
    fn round_blur(profile: &Profile, image: &[[f32; 3]], width: usize, height: usize, spacing: f64, reach: i64) -> Vec<[f32; 3]> {
        let mut out = vec![[0.0f32; 3]; image.len()];
        for (k, c) in profile.channels.iter().enumerate() {
            // The profile over one pixel's area, by sub-sampling, for every offset.
            let side = (2 * reach + 1) as usize;
            let mut table = vec![0.0f64; side * side];
            const PARTS: usize = 4;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let mut w = 0.0;
                    for py in 0..PARTS {
                        for px in 0..PARTS {
                            let x = (dx as f64 - 0.5 + (px as f64 + 0.5) / PARTS as f64) * spacing;
                            let y = (dy as f64 - 0.5 + (py as f64 + 0.5) / PARTS as f64) * spacing;
                            w += c.at((x * x + y * y).sqrt());
                        }
                    }
                    table[((dy + reach) as usize) * side + (dx + reach) as usize] = w;
                }
            }
            let total: f64 = table.iter().sum();
            for y in 0..height as i64 {
                for x in 0..width as i64 {
                    let mut acc = 0.0;
                    for dy in -reach..=reach {
                        for dx in -reach..=reach {
                            let (sx, sy) = ((x + dx).clamp(0, width as i64 - 1) as usize, (y + dy).clamp(0, height as i64 - 1) as usize);
                            acc += table[((dy + reach) as usize) * side + (dx + reach) as usize] / total * f64::from(image[sy * width + sx][k]);
                        }
                    }
                    out[y as usize * width + x as usize][k] = acc as f32;
                }
            }
        }
        out
    }

    #[test]
    fn two_passes_match_the_round_profile_where_light_varies_one_way() {
        let profile = Profile::new(&SKIN_1);
        let (width, height, spacing, reach) = (48usize, 40usize, 0.5f32, 20usize);
        let kernel = SeparableKernel::new(&profile, spacing, reach);
        let worst = |image: &[[f32; 3]]| {
            let fast = kernel.filter(image, width, height).unwrap();
            let exact = round_blur(&profile, image, width, height, f64::from(spacing), reach as i64);
            fast.iter().zip(&exact).flat_map(|(a, b)| (0..3).map(move |k| (a[k] - b[k]).abs())).fold(0.0f32, f32::max)
        };
        // The edge of a shadow, a strip of light, and a shadow edge crossed by a strip: light that
        // is a sum of something along the rows and something along the columns.
        let edge: Vec<[f32; 3]> = (0..width * height).map(|i| if i % width < width / 2 { [1.0; 3] } else { [0.0; 3] }).collect();
        let strip: Vec<[f32; 3]> = (0..width * height).map(|i| if (18..22).contains(&(i / width)) { [1.0; 3] } else { [0.0; 3] }).collect();
        let both: Vec<[f32; 3]> = edge.iter().zip(&strip).map(|(a, b)| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]).collect();
        for (label, image) in [("edge", &edge), ("strip", &strip), ("edge and strip", &both)] {
            let error = worst(image);
            assert!(error < 0.012, "{label}: worst difference {error}");
        }
        // The shadow's edge is softened, and more in red than in blue: skin's red glow.
        let fast = kernel.filter(&edge, width, height).unwrap();
        let lit_side = fast[20 * width + width / 2 + 3];
        assert!(lit_side[0] > 0.02 && lit_side[0] > 3.0 * lit_side[2], "{lit_side:?}");
        // A single point of light is where the approximation shows: the right amount of light
        // comes out, in a pattern that is not quite round.
        let mut point = vec![[0.0f32; 3]; width * height];
        point[20 * width + 24] = [100.0; 3];
        let fast = kernel.filter(&point, width, height).unwrap();
        let exact = round_blur(&profile, &point, width, height, f64::from(spacing), reach as i64);
        let sum = |img: &[[f32; 3]]| img.iter().map(|p| f64::from(p[0])).sum::<f64>();
        assert!((sum(&fast) / sum(&exact) - 1.0).abs() < 0.01);
        assert!(worst(&point) > 0.05);
    }
}
