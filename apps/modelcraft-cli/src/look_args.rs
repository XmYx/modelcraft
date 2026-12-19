//! The render options for the lens, the grade and the air: `--bloom`, `--vignette`,
//! `--aberration`, `--grain`, `--grade-slope/offset/power`, `--saturation`, and `--fog`,
//! `--fog-height`, `--fog-color`, `--fog-anisotropy`, `--fog-glow`. Each option given replaces the
//! project's own value; options not given keep it.

use modelcraft_engine::scene::stage::{Atmosphere, Grade, PostConfig};

pub const USAGE: &str = "      --bloom X[,RADIUS]            lens glare: X of the light (0-0.5) spread into a soft halo whose widest
                                    part is RADIUS of the picture's diagonal (default 0.15)
      --vignette X                  darker corners: the tangent of the angle a corner is seen at (0-2)
      --aberration X                coloured fringes toward the corners, red X larger and blue X smaller (0-0.05)
      --grain X [--grain-seed N]    film grain: how much a mid-grey pixel varies (0-0.5)
      --grade-slope R,G,B --grade-offset R,G,B --grade-power R,G,B --saturation X
                                    a colour grade in linear light (ASC CDL slope, offset, power, then
                                    saturation); one number sets all three channels
      --fog DENSITY                 air filling the scene: light scattered or absorbed per metre (0-10)
      --fog-height BASE,FALLOFF     the air thins by e every FALLOFF metres above height BASE (0: uniform)
      --fog-color R,G,B             share of the light the air scatters rather than absorbs (its colour)
      --fog-anisotropy G            -0.95 (back) to 0.95 (forward) scattering; 0.7 glows around lights
      --fog-glow R,G,B              light the air gives off itself, per metre";

fn value<'a>(a: &'a [String], name: &str) -> Option<&'a str> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).map(String::as_str)
}

fn numbers(a: &[String], name: &str) -> Result<Option<Vec<f32>>, String> {
    let Some(v) = value(a, name) else { return Ok(None) };
    let parts: Result<Vec<f32>, _> = v.split(',').map(|p| p.trim().parse::<f32>()).collect();
    match parts {
        Ok(p) if !p.is_empty() && p.iter().all(|x| x.is_finite()) => Ok(Some(p)),
        _ => Err(format!("{name}: expected numbers separated by commas, found {v:?}")),
    }
}

fn one(a: &[String], name: &str, lo: f32, hi: f32) -> Result<Option<f32>, String> {
    match numbers(a, name)?.as_deref() {
        None => Ok(None),
        Some([x]) if (lo..=hi).contains(x) => Ok(Some(*x)),
        Some(_) => Err(format!("{name}: expected one number from {lo} to {hi}")),
    }
}

fn rgb(a: &[String], name: &str) -> Result<Option<[f32; 3]>, String> {
    match numbers(a, name)?.as_deref() {
        None => Ok(None),
        Some([g]) => Ok(Some([*g; 3])),
        Some([r, g, b]) => Ok(Some([*r, *g, *b])),
        Some(_) => Err(format!("{name}: expected one number or R,G,B")),
    }
}

/// The lens and grade options given on the command line; `None` keeps the project's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostArgs {
    pub bloom: Option<f32>,
    pub bloom_radius: Option<f32>,
    pub vignette: Option<f32>,
    pub aberration: Option<f32>,
    pub grain: Option<f32>,
    pub grain_seed: Option<u32>,
    pub slope: Option<[f32; 3]>,
    pub offset: Option<[f32; 3]>,
    pub power: Option<[f32; 3]>,
    pub saturation: Option<f32>,
}

impl PostArgs {
    pub fn parse(a: &[String]) -> Result<PostArgs, String> {
        let (bloom, bloom_radius) = match numbers(a, "--bloom")?.as_deref() {
            None => (None, None),
            Some([x]) if (0.0..=0.5).contains(x) => (Some(*x), None),
            Some([x, r]) if (0.0..=0.5).contains(x) && (0.005..=1.0).contains(r) => (Some(*x), Some(*r)),
            Some(_) => return Err("--bloom: expected X (0-0.5) or X,RADIUS (radius 0.005-1)".into()),
        };
        let grain_seed = match value(a, "--grain-seed") {
            None => None,
            Some(v) => Some(v.parse::<u32>().map_err(|_| format!("--grain-seed: {v:?} is not a whole number"))?),
        };
        Ok(PostArgs {
            bloom,
            bloom_radius,
            vignette: one(a, "--vignette", 0.0, 2.0)?,
            aberration: one(a, "--aberration", 0.0, 0.05)?,
            grain: one(a, "--grain", 0.0, 0.5)?,
            grain_seed,
            slope: rgb(a, "--grade-slope")?,
            offset: rgb(a, "--grade-offset")?,
            power: rgb(a, "--grade-power")?,
            saturation: one(a, "--saturation", 0.0, 4.0)?,
        })
    }

    /// `base` with these options applied.
    pub fn over(&self, base: PostConfig) -> PostConfig {
        PostConfig {
            bloom: self.bloom.unwrap_or(base.bloom),
            bloom_radius: self.bloom_radius.unwrap_or(base.bloom_radius),
            vignette: self.vignette.unwrap_or(base.vignette),
            aberration: self.aberration.unwrap_or(base.aberration),
            grain: self.grain.unwrap_or(base.grain),
            grain_seed: self.grain_seed.unwrap_or(base.grain_seed),
            grade: Grade {
                slope: self.slope.unwrap_or(base.grade.slope),
                offset: self.offset.unwrap_or(base.grade.offset),
                power: self.power.unwrap_or(base.grade.power),
                saturation: self.saturation.unwrap_or(base.grade.saturation),
            },
        }
        .sanitized()
    }

    /// Options that give exactly `c`.
    pub fn exactly(c: PostConfig) -> PostArgs {
        PostArgs {
            bloom: Some(c.bloom),
            bloom_radius: Some(c.bloom_radius),
            vignette: Some(c.vignette),
            aberration: Some(c.aberration),
            grain: Some(c.grain),
            grain_seed: Some(c.grain_seed),
            slope: Some(c.grade.slope),
            offset: Some(c.grade.offset),
            power: Some(c.grade.power),
            saturation: Some(c.grade.saturation),
        }
    }
}

/// The air options given on the command line; `None` keeps the project's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AtmosphereArgs {
    pub density: Option<f32>,
    pub base: Option<f32>,
    pub falloff: Option<f32>,
    pub color: Option<[f32; 3]>,
    pub anisotropy: Option<f32>,
    pub emission: Option<[f32; 3]>,
}

impl AtmosphereArgs {
    pub fn parse(a: &[String]) -> Result<AtmosphereArgs, String> {
        let (base, falloff) = match numbers(a, "--fog-height")?.as_deref() {
            None => (None, None),
            Some([b, f]) if *f >= 0.0 => (Some(*b), Some(*f)),
            Some(_) => return Err("--fog-height: expected BASE,FALLOFF (metres, falloff 0 or more)".into()),
        };
        Ok(AtmosphereArgs {
            density: one(a, "--fog", 0.0, modelcraft_engine::scene::stage::MAX_ATMOSPHERE_DENSITY)?,
            base,
            falloff,
            color: rgb(a, "--fog-color")?,
            anisotropy: one(a, "--fog-anisotropy", -0.95, 0.95)?,
            emission: rgb(a, "--fog-glow")?,
        })
    }

    /// `base` with these options applied.
    pub fn over(&self, base: Atmosphere) -> Atmosphere {
        Atmosphere {
            density: self.density.unwrap_or(base.density),
            base: self.base.unwrap_or(base.base),
            falloff: self.falloff.unwrap_or(base.falloff),
            color: self.color.unwrap_or(base.color),
            anisotropy: self.anisotropy.unwrap_or(base.anisotropy),
            emission: self.emission.unwrap_or(base.emission),
        }
        .sanitized()
    }

    /// Options that give exactly `c`.
    pub fn exactly(c: Atmosphere) -> AtmosphereArgs {
        AtmosphereArgs {
            density: Some(c.density),
            base: Some(c.base),
            falloff: Some(c.falloff),
            color: Some(c.color),
            anisotropy: Some(c.anisotropy),
            emission: Some(c.emission),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lens_and_grade_options_replace_only_what_they_name() {
        let p = PostArgs::parse(&args(&["--bloom", "0.1,0.3", "--grade-slope", "1.1,1,0.9", "--saturation", "0.6"])).unwrap();
        let base = PostConfig { vignette: 0.4, ..PostConfig::default() };
        let c = p.over(base);
        assert_eq!((c.bloom, c.bloom_radius, c.vignette), (0.1, 0.3, 0.4));
        assert_eq!(c.grade.slope, [1.1, 1.0, 0.9]);
        assert_eq!(c.grade.saturation, 0.6);
        assert_eq!(PostArgs::parse(&args(&["--grade-power", "2"])).unwrap().power, Some([2.0; 3]));
        assert_eq!(PostArgs::default().over(base), base.sanitized());
        assert_eq!(PostArgs::exactly(c).over(PostConfig::default()), c);
    }

    #[test]
    fn bad_lens_options_are_refused() {
        for bad in [
            &["--bloom", "0.9"][..],
            &["--bloom", "0.1,0"],
            &["--vignette", "x"],
            &["--grain", "NaN"],
            &["--grade-slope", "1,2"],
            &["--aberration", "1"],
            &["--grain-seed", "-3"],
        ] {
            assert!(PostArgs::parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn air_options_replace_only_what_they_name() {
        let a = AtmosphereArgs::parse(&args(&["--fog", "0.02", "--fog-height", "0,30", "--fog-color", "0.7,0.8,0.6", "--fog-anisotropy", "0.7"])).unwrap();
        let c = a.over(Atmosphere { emission: [0.1, 0.0, 0.0], ..Atmosphere::default() });
        assert_eq!((c.density, c.base, c.falloff, c.anisotropy), (0.02, 0.0, 30.0, 0.7));
        assert_eq!(c.color, [0.7, 0.8, 0.6]);
        assert_eq!(c.emission, [0.1, 0.0, 0.0]);
        assert_eq!(AtmosphereArgs::exactly(c).over(Atmosphere::default()), c);
        for bad in
            [&["--fog", "-1"][..], &["--fog", "11"], &["--fog-height", "3"], &["--fog-height", "0,-2"], &["--fog-anisotropy", "1"], &["--fog-color", "a"]]
        {
            assert!(AtmosphereArgs::parse(&args(bad)).is_err(), "{bad:?}");
        }
    }
}
