//! Colour management for renders: the working space files hold their light in, the view that
//! turns light into the colours of a picture, and looks read from `.cube` 3D LUT files.
//!
//! The path tracer works in linear light with Rec. 709 (sRGB) primaries. A [`Colour`] takes that
//! light and
//! - converts it into the project's working space for files (`rec709`, `acescg`, or a space a
//!   colour config file defines); EXR files name the space in their chromaticities;
//! - turns it into display colours through a view: a tone curve (none, the film curve, or the
//!   ACES-style curve applied in AP1 primaries), a display (sRGB, Rec. 709 or Display P3) and
//!   any looks, applied to the display-encoded colours.
//!
//! Matrices come from the primaries and white points published in ITU-R BT.709 (Rec. 709),
//! SMPTE EG 432-1 (Display P3: DCI-P3 primaries with the D65 white) and the ACES documents
//! (AP1 primaries and the ACES white point, S-2014-004), through `craft-cms`'s matrix helpers with
//! Bradford adaptation between different whites. `.cube` files are read by `craft-cms`'s LUT
//! reader, which bounds their size. The colour config file is ModelCraft's own small TOML format
//! (docs/colour-config.md); no other program's config format is read.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_cms::Lut3d;
use craft_cms::lutfile;
use craft_cms::math::{self, Mat3};
use modelcraft_scene::stage::{RenderConfig, ViewTransform};
use rayon::prelude::*;
use serde::Deserialize;

/// Largest LUT file read, in bytes (a 129³ `.cube`, the largest `craft-cms` accepts, is about
/// 70 MB of text).
pub const MAX_LUT_FILE: u64 = 96 << 20;
/// Largest colour config file read, in bytes.
pub const MAX_CONFIG_FILE: u64 = 1 << 20;
/// Most spaces and most views one colour config file may define.
pub const MAX_CONFIG_ENTRIES: usize = 64;
/// Longest name of a space or a view, in characters.
pub const MAX_NAME: usize = 64;
/// The version of the colour config format this build reads.
pub const CONFIG_VERSION: u32 = 1;

/// ITU-R BT.709 primaries (red, green, blue), CIE xy.
pub const REC709_PRIMARIES: [[f64; 2]; 3] = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]];
/// CIE D65 white, as BT.709 gives it.
pub const D65: [f64; 2] = [0.3127, 0.3290];
/// ACES AP1 primaries (ACEScg), CIE xy.
pub const AP1_PRIMARIES: [[f64; 2]; 3] = [[0.713, 0.293], [0.165, 0.830], [0.128, 0.044]];
/// The ACES white point, CIE xy.
pub const ACES_WHITE: [f64; 2] = [0.32168, 0.33767];
/// DCI-P3 primaries, used by Display P3 with the D65 white.
pub const P3_PRIMARIES: [[f64; 2]; 3] = [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]];

/// A set of RGB primaries and a white point: a linear RGB colour space.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    /// The id or name a project chooses it by (`rec709`, `acescg`, or a config file's name).
    pub name: String,
    pub primaries: [[f64; 2]; 3],
    pub white: [f64; 2],
}

impl Space {
    /// Linear Rec. 709 / sRGB primaries with the D65 white: the light as the path tracer makes it.
    pub fn rec709() -> Space {
        Space { name: "rec709".into(), primaries: REC709_PRIMARIES, white: D65 }
    }

    /// ACEScg: the AP1 primaries with the ACES white.
    pub fn acescg() -> Space {
        Space { name: "acescg".into(), primaries: AP1_PRIMARIES, white: ACES_WHITE }
    }

    /// Display P3's primaries (linear).
    pub fn display_p3() -> Space {
        Space { name: "p3".into(), primaries: P3_PRIMARIES, white: D65 }
    }

    /// A built-in working space by id.
    pub fn builtin(id: &str) -> Option<Space> {
        match id {
            "rec709" => Some(Space::rec709()),
            "acescg" => Some(Space::acescg()),
            _ => None,
        }
    }

    fn rgb_to_xyz(&self) -> Option<Mat3> {
        let [r, g, b] = self.primaries;
        math::rgb_to_xyz_matrix(r, g, b, math::xy_to_xyz(self.white))
    }

    /// The matrix taking linear RGB in this space to linear RGB in `to` (the white of this space
    /// adapted to the white of `to` by Bradford), or `None` for spaces whose primaries are not
    /// independent.
    pub fn matrix_to(&self, to: &Space) -> Option<Mat3> {
        let from = self.rgb_to_xyz()?;
        let back = math::inverse(&to.rgb_to_xyz()?)?;
        let adapt = if self.white == to.white { math::IDENTITY } else { math::bradford_checked(math::xy_to_xyz(self.white), math::xy_to_xyz(to.white))? };
        let m = math::mul(&back, &math::mul(&adapt, &from));
        m.iter().flatten().all(|v| v.is_finite()).then_some(m)
    }

    /// The red, green, blue and white CIE xy, as an EXR's `chromaticities` attribute holds them.
    pub fn chromaticities(&self) -> [[f32; 2]; 4] {
        let p = |v: [f64; 2]| [v[0] as f32, v[1] as f32];
        [p(self.primaries[0]), p(self.primaries[1]), p(self.primaries[2]), p(self.white)]
    }

    /// Refuse chromaticities that cannot be a colour space: not finite, outside the unit
    /// triangle of xy, or primaries that do not span a space.
    fn check(&self) -> Result<(), String> {
        let ok = |v: &[f64; 2]| v[0].is_finite() && v[1].is_finite() && v[0] >= 0.0 && v[1] > 1e-6 && v[0] + v[1] <= 1.0 + 1e-9;
        if !self.primaries.iter().chain(std::iter::once(&self.white)).all(ok) {
            return Err(format!("space {:?}: every x and y must lie between 0 and 1 with x + y at most 1 and y above 0", self.name));
        }
        if self.matrix_to(&Space::rec709()).and_then(|_| Space::rec709().matrix_to(self)).is_none() {
            return Err(format!("space {:?}: the three primaries do not span a colour space", self.name));
        }
        Ok(())
    }
}

/// How display colours are encoded for a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// sRGB: Rec. 709 primaries, the sRGB curve.
    Srgb,
    /// A Rec. 709 video display: Rec. 709 primaries, the BT.709 transfer curve.
    Rec709,
    /// Display P3: P3 primaries with the D65 white, the sRGB curve.
    P3,
}

impl Display {
    pub fn from_id(id: &str) -> Option<Display> {
        match id {
            "srgb" => Some(Display::Srgb),
            "rec709" => Some(Display::Rec709),
            "p3" => Some(Display::P3),
            _ => None,
        }
    }
}

/// How scene light becomes display light before the display encodes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// As it is: anything above white clips.
    None,
    /// The film curve on each channel in Rec. 709 primaries.
    Film,
    /// The film curve on each channel in ACEScg (AP1) primaries, then back: very bright
    /// saturated light turns towards white as well as rolling off.
    Aces,
}

impl Tone {
    pub fn from_id(id: &str) -> Option<Tone> {
        match id {
            "none" => Some(Tone::None),
            "film" => Some(Tone::Film),
            "aces" => Some(Tone::Aces),
            _ => None,
        }
    }
}

/// A 3D LUT applied to display-encoded colours (0 to 1), read from a `.cube` file.
#[derive(Clone, Debug)]
pub struct Look {
    pub title: String,
    lut: Lut3d,
    domain_min: [f32; 3],
    domain_max: [f32; 3],
}

impl Look {
    /// Read a `.cube` file (bounded by [`MAX_LUT_FILE`] and `craft-cms`'s largest cube).
    pub fn load(path: &Path) -> Result<Look, String> {
        let bytes = read_bounded(path, MAX_LUT_FILE)?;
        let lut = lutfile::parse_as(lutfile::Format::Cube, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Look::from_lut(lut).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// A look from a parsed table.
    pub fn from_lut(l: lutfile::LutFile) -> Result<Look, String> {
        if l.data.len() != l.size.saturating_pow(3).saturating_mul(3) {
            return Err("the table does not hold size³ colours".into());
        }
        let domain_ok = (0..3).all(|k| l.domain_min[k].is_finite() && l.domain_max[k].is_finite() && l.domain_max[k] > l.domain_min[k]);
        if !domain_ok {
            return Err("the input domain is empty".into());
        }
        // Both tables hold red fastest, so the grid points come in the file's order.
        let mut k = 0usize;
        let lut = Lut3d::from_fn(l.size, |_| {
            let at = |j: usize| l.data.get(k * 3 + j).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
            let v = [at(0), at(1), at(2)];
            k += 1;
            v
        })
        .map_err(|e| e.to_string())?;
        Ok(Look { title: l.title, lut, domain_min: l.domain_min, domain_max: l.domain_max })
    }

    /// Apply the table to one display-encoded colour (inputs outside its domain saturate).
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let t = [0, 1, 2].map(|k| {
            let v = (rgb[k] - self.domain_min[k]) / (self.domain_max[k] - self.domain_min[k]);
            if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
        });
        self.lut.sample(t)
    }
}

/// Read at most `limit` bytes of a file, refusing a larger one.
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{}: the file is larger than {} MB", path.display(), limit >> 20));
    }
    Ok(bytes)
}

/// A view a colour config file defines.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigView {
    pub name: String,
    pub display: Display,
    pub tone: Tone,
    /// Stops added to the picture's exposure.
    pub exposure: f32,
    /// A `.cube` look, resolved against the config file's folder (read when the view is used).
    pub look: Option<PathBuf>,
}

/// A colour config file: working spaces and views added by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColourConfig {
    pub spaces: Vec<Space>,
    pub views: Vec<ConfigView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    version: u32,
    #[serde(default)]
    space: Vec<ConfigSpaceEntry>,
    #[serde(default)]
    view: Vec<FileView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigSpaceEntry {
    name: String,
    primaries: [[f64; 2]; 3],
    white: [f64; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileView {
    name: String,
    #[serde(default)]
    display: Option<String>,
    #[serde(default)]
    tone: Option<String>,
    #[serde(default)]
    look: Option<String>,
    #[serde(default)]
    exposure: Option<f32>,
}

fn check_name(kind: &str, name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(format!("a {kind} needs a name of 1 to {MAX_NAME} characters, found {name:?}"));
    }
    Ok(n.to_string())
}

impl ColourConfig {
    /// Parse a config file's text; `folder` is where relative look paths start.
    pub fn parse(text: &str, folder: Option<&Path>) -> Result<ColourConfig, String> {
        if text.len() as u64 > MAX_CONFIG_FILE {
            return Err(format!("the colour config is larger than {} KB", MAX_CONFIG_FILE >> 10));
        }
        let file: FileConfig = toml::from_str(text).map_err(|e| e.to_string().lines().next().unwrap_or("not a colour config").to_string())?;
        if file.version != CONFIG_VERSION {
            return Err(format!("colour config version {} is not one this build reads ({CONFIG_VERSION})", file.version));
        }
        if file.space.len() > MAX_CONFIG_ENTRIES || file.view.len() > MAX_CONFIG_ENTRIES {
            return Err(format!("a colour config holds at most {MAX_CONFIG_ENTRIES} spaces and {MAX_CONFIG_ENTRIES} views"));
        }
        let mut out = ColourConfig::default();
        for s in file.space {
            let name = check_name("space", &s.name)?;
            if Space::builtin(&name).is_some() || out.spaces.iter().any(|o| o.name == name) {
                return Err(format!("space {name:?} is defined twice or is a built-in name"));
            }
            let space = Space { name, primaries: s.primaries, white: s.white };
            space.check()?;
            out.spaces.push(space);
        }
        for v in file.view {
            let name = check_name("view", &v.name)?;
            if out.views.iter().any(|o| o.name == name) {
                return Err(format!("view {name:?} is defined twice"));
            }
            let display = match v.display.as_deref() {
                None => Display::Srgb,
                Some(d) => Display::from_id(d).ok_or_else(|| format!("view {name:?}: display {d:?} is not srgb, rec709 or p3"))?,
            };
            let tone = match v.tone.as_deref() {
                None => Tone::None,
                Some(t) => Tone::from_id(t).ok_or_else(|| format!("view {name:?}: tone {t:?} is not none, film or aces"))?,
            };
            let exposure = v.exposure.unwrap_or(0.0);
            if !(exposure.is_finite() && (-16.0..=16.0).contains(&exposure)) {
                return Err(format!("view {name:?}: exposure must be a number of stops from -16 to 16"));
            }
            let look = v.look.map(|l| {
                let p = PathBuf::from(l.trim());
                match folder {
                    Some(f) if p.is_relative() => f.join(p),
                    _ => p,
                }
            });
            out.views.push(ConfigView { name, display, tone, exposure, look });
        }
        Ok(out)
    }

    /// Read a config file.
    pub fn load(path: &Path) -> Result<ColourConfig, String> {
        let bytes = read_bounded(path, MAX_CONFIG_FILE)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| format!("{}: the colour config is not UTF-8 text", path.display()))?;
        ColourConfig::parse(text, path.parent()).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The working spaces to choose from: the built-in ones, then the file's.
    pub fn space_names(&self) -> Vec<String> {
        modelcraft_scene::stage::WORKING_SPACES.iter().map(|s| s.to_string()).chain(self.spaces.iter().map(|s| s.name.clone())).collect()
    }
}

/// What files hold: the working space's chromaticities and the matrix from the traced light.
#[derive(Clone, Debug, PartialEq)]
pub struct FileSpace {
    pub name: String,
    pub chromaticities: [[f32; 2]; 4],
    /// From linear Rec. 709 to the space; `None` when it is Rec. 709 itself.
    pub from_rec709: Option<[[f32; 3]; 3]>,
}

impl Default for FileSpace {
    fn default() -> Self {
        FileSpace { name: "rec709".into(), chromaticities: Space::rec709().chromaticities(), from_rec709: None }
    }
}

impl FileSpace {
    /// The light of `image` (linear Rec. 709) in this space.
    pub fn convert(&self, image: &[[f32; 3]]) -> Vec<[f32; 3]> {
        match &self.from_rec709 {
            None => image.to_vec(),
            Some(m) => image.par_iter().map(|p| mat_apply(m, *p)).collect(),
        }
    }
}

fn to_f32(m: &Mat3) -> [[f32; 3]; 3] {
    m.map(|row| row.map(|v| v as f32))
}

fn mat_apply(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

/// The matrices the views use, computed once.
#[derive(Clone, Copy, Debug)]
struct Matrices {
    to_ap1: [[f32; 3]; 3],
    from_ap1: [[f32; 3]; 3],
    to_p3: [[f32; 3]; 3],
}

fn matrices() -> Matrices {
    let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (r, a, p) = (Space::rec709(), Space::acescg(), Space::display_p3());
    Matrices {
        to_ap1: r.matrix_to(&a).map_or(id, |m| to_f32(&m)),
        from_ap1: a.matrix_to(&r).map_or(id, |m| to_f32(&m)),
        to_p3: r.matrix_to(&p).map_or(id, |m| to_f32(&m)),
    }
}

/// The BT.709 transfer curve (ITU-R BT.709-6, item 1.2), from linear 0..1 to the signal.
pub fn bt709_encode(v: f32) -> f32 {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    if v < 0.018 { 4.5 * v } else { 1.099 * v.powf(0.45) - 0.099 }
}

/// Everything that turns a render's light into files and pictures: a working space for files,
/// a view for pictures and the looks on top.
#[derive(Clone, Debug)]
pub struct Colour {
    pub file: FileSpace,
    /// The view's name, for labels (a built-in id or the config view's name).
    pub view_name: String,
    builtin: Option<ViewTransform>,
    display: Display,
    tone: Tone,
    /// Stops the view adds to the picture's exposure.
    view_exposure: f32,
    /// The config view's look, then the project's.
    looks: Vec<Arc<Look>>,
    m: Matrices,
}

impl Default for Colour {
    fn default() -> Self {
        Colour::builtin(ViewTransform::Standard)
    }
}

impl Colour {
    /// A built-in view in the light's own space, with no look.
    pub fn builtin(view: ViewTransform) -> Colour {
        let (display, tone) = match view {
            ViewTransform::Standard => (Display::Srgb, Tone::None),
            ViewTransform::FilmCurve => (Display::Srgb, Tone::Film),
            ViewTransform::Rec709 => (Display::Rec709, Tone::None),
            ViewTransform::DisplayP3 => (Display::P3, Tone::None),
            ViewTransform::AcesStyle => (Display::Srgb, Tone::Aces),
        };
        Colour {
            file: FileSpace::default(),
            view_name: view.id().into(),
            builtin: Some(view),
            display,
            tone,
            view_exposure: 0.0,
            looks: Vec::new(),
            m: matrices(),
        }
    }

    /// The colour settings of a project: reads its colour config and look files. Fails with a
    /// message naming what could not be read or found.
    pub fn of(config: &RenderConfig) -> Result<Colour, String> {
        let c = config.sanitized();
        let file_config = if c.colour_config.is_empty() { None } else { Some(ColourConfig::load(Path::new(&c.colour_config))?) };
        let mut colour = Colour::builtin(c.view);
        if !c.config_view.is_empty() {
            let views = file_config.as_ref().map(|f| f.views.as_slice()).unwrap_or_default();
            let v = views.iter().find(|v| v.name == c.config_view).ok_or_else(|| format!("no view called {:?} in the colour config", c.config_view))?;
            colour.builtin = None;
            colour.view_name = v.name.clone();
            colour.display = v.display;
            colour.tone = v.tone;
            colour.view_exposure = v.exposure;
            if let Some(path) = &v.look {
                colour.looks.push(Arc::new(Look::load(path)?));
            }
        }
        let space = match Space::builtin(&c.working_space) {
            Some(s) => s,
            None => file_config
                .as_ref()
                .and_then(|f| f.spaces.iter().find(|s| s.name == c.working_space))
                .cloned()
                .ok_or_else(|| format!("no working space called {:?}", c.working_space))?,
        };
        colour.file = Colour::file_space(&space)?;
        if !c.look.is_empty() {
            colour.looks.push(Arc::new(Look::load(Path::new(&c.look))?));
        }
        Ok(colour)
    }

    /// What files of `space` hold.
    pub fn file_space(space: &Space) -> Result<FileSpace, String> {
        let from_rec709 = if *space == Space::rec709() {
            None
        } else {
            Some(to_f32(&Space::rec709().matrix_to(space).ok_or_else(|| format!("space {:?} cannot be reached from Rec. 709", space.name))?))
        };
        Ok(FileSpace { name: space.name.clone(), chromaticities: space.chromaticities(), from_rec709 })
    }

    /// The same colour settings with a look added on top (a look loaded already).
    pub fn with_look(mut self, look: Arc<Look>) -> Colour {
        self.looks.push(look);
        self
    }

    /// How many looks apply.
    pub fn looks(&self) -> usize {
        self.looks.len()
    }

    /// One pixel of linear Rec. 709 light, already exposed, as display-encoded colour (0 to 1).
    pub fn encode(&self, rgb: [f32; 3]) -> [f32; 3] {
        let rgb = rgb.map(|v| if v.is_nan() { 0.0 } else { v });
        let film = crate::output::film_curve;
        let lin = match self.tone {
            Tone::None => rgb,
            Tone::Film => rgb.map(film),
            Tone::Aces => mat_apply(&self.m.from_ap1, mat_apply(&self.m.to_ap1, rgb).map(film)),
        };
        let mut out = match self.display {
            Display::Srgb => lin.map(craft_render_core::render::linear_to_srgb),
            Display::Rec709 => lin.map(bt709_encode),
            Display::P3 => mat_apply(&self.m.to_p3, lin).map(craft_render_core::render::linear_to_srgb),
        };
        for look in &self.looks {
            out = look.apply(out);
        }
        out.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
    }

    /// Linear light (Rec. 709) to opaque 8-bit RGBA, brightened by `2^exposure` stops plus the
    /// view's own.
    pub fn display(&self, image: &[[f32; 3]], exposure: f32) -> Vec<u8> {
        // The standard view without looks is the film's own conversion, unchanged.
        if self.builtin == Some(ViewTransform::Standard) && self.looks.is_empty() {
            return craft_render_core::Film::image_to_srgb8(image, exposure);
        }
        let stops = if exposure.is_finite() { exposure.clamp(-32.0, 32.0) } else { 0.0 } + self.view_exposure;
        let gain = 2f32.powf(stops);
        image
            .par_iter()
            .map(|p| {
                let v = self.encode([p[0] * gain, p[1] * gain, p[2] * gain]);
                [(v[0] * 255.0 + 0.5) as u8, (v[1] * 255.0 + 0.5) as u8, (v[2] * 255.0 + 0.5) as u8, 255]
            })
            .collect::<Vec<[u8; 4]>>()
            .into_iter()
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &Mat3, b: &Mat3, tol: f64) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < tol)
    }

    #[test]
    fn the_acescg_matrices_match_the_published_values_and_invert() {
        // Rec. 709 to ACEScg with Bradford adaptation from D65 to the ACES white, as published
        // with four decimals.
        let to = Space::rec709().matrix_to(&Space::acescg()).unwrap();
        let published = [[0.6131, 0.3395, 0.0474], [0.0702, 0.9164, 0.0134], [0.0206, 0.1096, 0.8698]];
        assert!(close(&to, &published, 2e-3), "{to:?}");
        let back = Space::acescg().matrix_to(&Space::rec709()).unwrap();
        assert!(close(&math::mul(&back, &to), &math::IDENTITY, 1e-9));
        // White stays white (rows sum to one) and grey stays grey.
        for row in to {
            assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-3);
        }
        // Display P3 holds every Rec. 709 colour: no negative coefficients.
        let p3 = Space::rec709().matrix_to(&Space::display_p3()).unwrap();
        assert!(p3.iter().flatten().all(|v| *v >= -1e-12), "{p3:?}");
        assert_eq!(Space::acescg().chromaticities()[3], [0.32168, 0.33767]);
    }

    #[test]
    fn views_encode_white_and_black_and_differ_where_they_should() {
        let white = [1.0, 1.0, 1.0];
        for v in ViewTransform::ALL {
            let c = Colour::builtin(v);
            let k = c.encode([0.0; 3]);
            assert!(k.iter().all(|x| *x < 1e-6), "{v:?} keeps black black: {k:?}");
            let w = c.encode([100.0; 3]);
            assert!(w.iter().all(|x| *x > 0.95), "{v:?} takes bright light to white: {w:?}");
            assert!(c.encode([f32::NAN, f32::INFINITY, -5.0]).iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)));
        }
        assert!((Colour::builtin(ViewTransform::Rec709).encode(white)[0] - 1.0).abs() < 1e-3);
        assert!((bt709_encode(0.018) - 0.081).abs() < 1e-3 && (bt709_encode(0.01) - 0.045).abs() < 1e-6);
        // Pure Rec. 709 red sits inside P3: less red there.
        let p3 = Colour::builtin(ViewTransform::DisplayP3).encode([1.0, 0.0, 0.0]);
        assert!(p3[0] < 0.95 && p3[1] > 0.1, "{p3:?}");
        // The ACES-style view desaturates very bright saturated light more than the film curve.
        let bright_red = [40.0, 1.0, 1.0];
        let (film, aces) = (Colour::builtin(ViewTransform::FilmCurve).encode(bright_red), Colour::builtin(ViewTransform::AcesStyle).encode(bright_red));
        assert!(aces[1] > film[1] + 0.02, "film {film:?} aces {aces:?}");
        // The standard view is the film's own conversion.
        let image = vec![[0.2, 0.5, 2.0], [0.0, 0.01, 0.9]];
        assert_eq!(Colour::default().display(&image, 0.5), craft_render_core::Film::image_to_srgb8(&image, 0.5));
        assert_eq!(Colour::builtin(ViewTransform::AcesStyle).display(&image, 0.0).len(), 8);
    }

    #[test]
    fn a_cube_look_applies_after_the_view_and_hostile_files_are_refused() {
        let dir = std::env::temp_dir().join(format!("mc-colour-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A 2³ table that swaps red and blue.
        let mut text = String::from("TITLE \"swap\"\nLUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{b} {g} {r}\n"));
                }
            }
        }
        let path = dir.join("swap.cube");
        std::fs::write(&path, &text).unwrap();
        let look = Arc::new(Look::load(&path).unwrap());
        assert_eq!(look.title, "swap");
        let c = Colour::builtin(ViewTransform::Standard).with_look(look);
        let red = c.encode([1.0, 0.0, 0.0]);
        assert!(red[2] > 0.99 && red[0] < 0.01, "{red:?}");
        assert_eq!(c.display(&[[1.0, 0.0, 0.0]], 0.0), vec![0, 0, 255, 255]);
        // Broken, empty, oversized and missing files give messages, never a crash.
        for (name, body) in
            [("bad.cube", "LUT_3D_SIZE 2\n0 0 0\n"), ("huge.cube", "LUT_3D_SIZE 100000\n"), ("empty.cube", ""), ("nan.cube", "LUT_3D_SIZE 2\nnan nan nan\n")]
        {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            assert!(Look::load(&p).is_err(), "{name}");
        }
        assert!(Look::load(&dir.join("missing.cube")).is_err());
        assert!(read_bounded(&path, 4).is_err(), "a file over the limit is refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_colour_config_adds_spaces_and_views_and_a_project_uses_them() {
        let dir = std::env::temp_dir().join(format!("mc-colour-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cube = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    // Everything at half.
                    cube.push_str(&format!("{} {} {}\n", r as f32 * 0.5, g as f32 * 0.5, b as f32 * 0.5));
                }
            }
        }
        std::fs::write(dir.join("half.cube"), cube).unwrap();
        let text = r#"
version = 1

[[space]]
name = "Rec. 2020 linear"
primaries = [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]]
white = [0.3127, 0.3290]

[[view]]
name = "Dim film"
display = "srgb"
tone = "film"
exposure = -1.0
look = "half.cube"
"#;
        std::fs::write(dir.join("colour.toml"), text).unwrap();
        let config = ColourConfig::load(&dir.join("colour.toml")).unwrap();
        assert_eq!(config.space_names(), ["rec709", "acescg", "Rec. 2020 linear"]);
        assert_eq!(config.views[0].look.as_deref(), Some(dir.join("half.cube").as_path()), "looks are found next to the config");
        let project = RenderConfig {
            colour_config: dir.join("colour.toml").display().to_string(),
            config_view: "Dim film".into(),
            working_space: "Rec. 2020 linear".into(),
            ..Default::default()
        };
        let c = Colour::of(&project).unwrap();
        assert_eq!((c.view_name.as_str(), c.looks(), c.file.name.as_str()), ("Dim film", 1, "Rec. 2020 linear"));
        assert!(c.file.from_rec709.is_some() && (c.file.chromaticities[0][0] - 0.708).abs() < 1e-6);
        assert!(c.encode([100.0; 3]).iter().all(|v| (v - 0.5).abs() < 0.01), "the look halves white");
        // Converting into the space keeps white white.
        let w = c.file.convert(&[[1.0, 1.0, 1.0]])[0];
        assert!(w.iter().all(|v| (v - 1.0).abs() < 1e-3), "{w:?}");
        // ACEScg needs no config.
        let aces = Colour::of(&RenderConfig { working_space: "acescg".into(), ..Default::default() }).unwrap();
        assert_eq!(aces.file.chromaticities[1], [0.165, 0.83]);
        // Names that are not there, and broken configs, are reported.
        assert!(Colour::of(&RenderConfig { working_space: "XYZ".into(), ..Default::default() }).is_err());
        assert!(Colour::of(&RenderConfig { config_view: "Dim film".into(), ..Default::default() }).is_err());
        assert!(Colour::of(&RenderConfig { look: dir.join("missing.cube").display().to_string(), ..Default::default() }).is_err());
        for bad in [
            "version = 2",
            "version = 1\n[[space]]\nname = \"flat\"\nprimaries = [[0.3, 0.3], [0.3, 0.3], [0.3, 0.3]]\nwhite = [0.3127, 0.329]",
            "version = 1\n[[space]]\nname = \"rec709\"\nprimaries = [[0.64, 0.33], [0.3, 0.6], [0.15, 0.06]]\nwhite = [0.3127, 0.329]",
            "version = 1\n[[space]]\nname = \"nan\"\nprimaries = [[nan, 0.33], [0.3, 0.6], [0.15, 0.06]]\nwhite = [0.3127, 0.329]",
            "version = 1\n[[view]]\nname = \"x\"\ndisplay = \"cinema\"",
            "version = 1\n[[view]]\nname = \"x\"\nexposure = 99.0",
            "version = 1\n[[view]]\nname = \"\"",
            "version = 1\n[[view]]\nname = \"a\"\n[[view]]\nname = \"a\"",
            "version = 1\nshaders = true",
            "not toml at all [[[",
        ] {
            assert!(ColourConfig::parse(bad, None).is_err(), "{bad}");
        }
        let many = (0..=MAX_CONFIG_ENTRIES).map(|i| format!("[[view]]\nname = \"v{i}\"\n")).collect::<String>();
        assert!(ColourConfig::parse(&format!("version = 1\n{many}"), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
