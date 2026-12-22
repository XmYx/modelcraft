//! Light and camera objects, and the render setup the project keeps.
//!
//! A light or camera is a transform with a few numbers. It shines or looks along the object's
//! own **-Z** axis with +Y up, as a camera does in glTF, so a light and a camera placed the same
//! way face the same way. Every number is reachable by [`crate::attr`] (`light.intensity`,
//! `camera.focal_length`, …), so each can be keyed.
//!
//! Units follow the path tracer's: positions are metres; a point or spot light has a radiant
//! intensity (W/sr), a sun an irradiance on a surface that faces it, and an area light or a dome
//! a radiance.

use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

use crate::{ObjectId, ObjectKind, Scene};

/// Largest value an intensity may take; larger numbers are clamped.
pub const MAX_INTENSITY: f32 = 1.0e7;
/// Largest light size (metres, or degrees for a sun) accepted.
pub const MAX_SIZE: f32 = 1000.0;

/// What a light looks like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightKind {
    /// Shines equally in every direction from a point.
    #[default]
    Point,
    /// A point light inside a cone, along -Z.
    Spot,
    /// A glowing rectangle that faces -Z; shadows soften with its size.
    Area,
    /// Parallel light from far away, travelling along -Z; `size` is its apparent width in degrees.
    Sun,
    /// The whole sky: a flat colour or a panorama picture, turned by the object's rotation about
    /// the vertical axis.
    Dome,
    /// A physical daytime sky (air and haze scattering sunlight) with the sun in it, shining along
    /// -Z: turning the object moves the sun, so it can be keyed like any rotation.
    Sky,
}

impl LightKind {
    pub const ALL: [LightKind; 6] = [LightKind::Point, LightKind::Spot, LightKind::Area, LightKind::Sun, LightKind::Dome, LightKind::Sky];

    /// The name in commands and files.
    pub fn id(self) -> &'static str {
        match self {
            LightKind::Point => "point",
            LightKind::Spot => "spot",
            LightKind::Area => "area",
            LightKind::Sun => "sun",
            LightKind::Dome => "dome",
            LightKind::Sky => "sky",
        }
    }

    pub fn from_id(id: &str) -> Option<LightKind> {
        LightKind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The English name.
    pub fn title(self) -> &'static str {
        match self {
            LightKind::Point => "Point light",
            LightKind::Spot => "Spot light",
            LightKind::Area => "Area light",
            LightKind::Sun => "Sun light",
            LightKind::Dome => "Dome light",
            LightKind::Sky => "Physical sky",
        }
    }
}

/// The shape of an area light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaShape {
    /// `size` wide and `height` tall, facing along -Z.
    #[default]
    Rectangle,
    /// A round panel `size` across, facing along -Z.
    Disk,
    /// A ball `size` across, shining every way.
    Sphere,
}

impl AreaShape {
    pub const ALL: [AreaShape; 3] = [AreaShape::Rectangle, AreaShape::Disk, AreaShape::Sphere];

    pub fn id(self) -> &'static str {
        match self {
            AreaShape::Rectangle => "rectangle",
            AreaShape::Disk => "disk",
            AreaShape::Sphere => "sphere",
        }
    }
}

/// The haziest air a physical sky takes.
pub const MAX_HAZE: f32 = 50.0;
/// Most objects one light's link list holds.
pub const MAX_LINK_OBJECTS: usize = 10_000;
/// Longest light group name, in characters.
pub const MAX_GROUP_NAME: usize = 32;

/// Which objects a light reaches (light linking).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkMode {
    /// Every object.
    #[default]
    All,
    /// Only the objects of its list.
    Include,
    /// Every object but those of its list.
    Exclude,
}

impl LinkMode {
    pub const ALL: [LinkMode; 3] = [LinkMode::All, LinkMode::Include, LinkMode::Exclude];

    /// The name in commands and files.
    pub fn id(self) -> &'static str {
        match self {
            LinkMode::All => "all",
            LinkMode::Include => "include",
            LinkMode::Exclude => "exclude",
        }
    }

    pub fn from_id(id: &str) -> Option<LinkMode> {
        LinkMode::ALL.into_iter().find(|m| m.id() == id)
    }

    /// The English name.
    pub fn title(self) -> &'static str {
        match self {
            LinkMode::All => "Every object",
            LinkMode::Include => "Only the listed objects",
            LinkMode::Exclude => "All but the listed objects",
        }
    }
}

/// A light group name as files keep it: letters, digits, `_` and `-` (spaces become `_`, anything
/// else is dropped), at most [`MAX_GROUP_NAME`] characters; empty is no group.
pub fn group_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('_'),
            c if c.is_alphanumeric() || c == '_' || c == '-' => Some(c),
            _ => None,
        })
        .take(MAX_GROUP_NAME)
        .collect()
}

/// The settings of a light object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LightData {
    pub kind: LightKind,
    /// Linear colour, 0..1 per channel.
    pub color: [f32; 3],
    /// Point, spot: radiant intensity (W/sr). Sun: irradiance on a surface facing it. Area, dome:
    /// radiance.
    pub intensity: f32,
    /// Area: width in metres. Sun: apparent width in degrees. Unused by point, spot and dome.
    pub size: f32,
    /// Area: height in metres.
    pub height: f32,
    /// Spot: the full angle of the cone in degrees.
    pub spread: f32,
    /// Spot: how much of the cone's edge fades out, 0 (hard) to 1.
    pub softness: f32,
    /// Dome: an HDR or EXR panorama to light the scene with, instead of the flat colour.
    pub image: Option<String>,
    /// Area: the shape that glows (a disk or sphere is `size` across and ignores `height`).
    pub shape: AreaShape,
    /// Physical sky: how hazy the air is, 1 a clear day, up to 50 for thick mist.
    pub haze: f32,
    /// Light linking: which objects the light reaches. Glowing materials are not lights here and
    /// reach every object.
    pub link: LinkMode,
    /// The objects of the include or exclude list.
    pub link_objects: Vec<ObjectId>,
    /// Physical sky: the link applies to its sun alone; the sky's glow (and what it shows in
    /// reflections) still reaches every object. Ground lit by the sky without hard sun shadows,
    /// while a cloud above still takes the sun.
    pub link_sun_only: bool,
    /// The light group its light is counted in (a picture of its own in an EXR); empty: none.
    pub group: String,
}

impl Default for LightData {
    fn default() -> Self {
        LightData::of(LightKind::Point)
    }
}

impl LightData {
    /// A light of `kind` with useful starting values.
    pub fn of(kind: LightKind) -> LightData {
        let (intensity, size, height) = match kind {
            LightKind::Point => (100.0, 0.0, 0.0),
            LightKind::Spot => (300.0, 0.0, 0.0),
            LightKind::Area => (8.0, 1.0, 1.0),
            LightKind::Sun => (3.0, 0.5, 0.0),
            LightKind::Dome => (1.0, 0.0, 0.0),
            LightKind::Sky => (4.0, 0.0, 0.0),
        };
        LightData {
            kind,
            color: [1.0; 3],
            intensity,
            size,
            height,
            spread: 45.0,
            softness: 0.2,
            image: None,
            shape: AreaShape::Rectangle,
            haze: 1.0,
            link: LinkMode::All,
            link_objects: Vec::new(),
            link_sun_only: false,
            group: String::new(),
        }
    }

    /// The settings with every number put in its range; NaN and infinity become the defaults.
    pub fn sanitized(&self) -> LightData {
        let d = LightData::of(self.kind);
        let num = |v: f32, lo: f32, hi: f32, fallback: f32| if v.is_finite() { v.clamp(lo, hi) } else { fallback };
        LightData {
            kind: self.kind,
            color: self.color.map(|c| num(c, 0.0, 1.0, 1.0)),
            intensity: num(self.intensity, 0.0, MAX_INTENSITY, d.intensity),
            size: num(self.size, 0.0, MAX_SIZE, d.size),
            height: num(self.height, 0.0, MAX_SIZE, d.height),
            spread: num(self.spread, 1.0, 179.0, d.spread),
            softness: num(self.softness, 0.0, 1.0, d.softness),
            image: self.image.clone().filter(|p| p.len() <= 4096),
            shape: self.shape,
            haze: num(self.haze, 0.0, MAX_HAZE, d.haze),
            link: self.link,
            link_objects: {
                let mut seen = std::collections::HashSet::new();
                self.link_objects.iter().copied().filter(|o| seen.insert(*o)).take(MAX_LINK_OBJECTS).collect()
            },
            link_sun_only: self.link_sun_only,
            group: group_name(&self.group),
        }
    }

    /// Whether the light reaches object `id` by its link.
    pub fn reaches(&self, id: ObjectId) -> bool {
        match self.link {
            LinkMode::All => true,
            LinkMode::Include => self.link_objects.contains(&id),
            LinkMode::Exclude => !self.link_objects.contains(&id),
        }
    }

    /// `color × intensity`, the strength the renderer is given.
    pub fn power(&self) -> Vec3 {
        let s = self.sanitized();
        Vec3::from_array(s.color) * s.intensity
    }
}

/// The colour of a black body at `kelvin`, as linear sRGB scaled so its luminance is 1.
///
/// Planck's law integrated against the CIE 1931 colour matching functions, which are taken from
/// the multi-lobe analytic fit of Wyman, Sloan and Shirley ("Simple Analytic Approximations to
/// the CIE XYZ Color Matching Functions", JCGT 2013), every 5 nm from 380 to 780 nm, then the
/// XYZ to linear sRGB matrix of IEC 61966-2-1. Negative channels (very hot or cold colours are
/// outside sRGB) are clipped to zero.
pub fn blackbody_rgb(kelvin: f32) -> [f32; 3] {
    let t = if kelvin.is_finite() { f64::from(kelvin).clamp(500.0, 100_000.0) } else { f64::from(NEUTRAL_KELVIN) };
    let lobe = |x: f64, mu: f64, s1: f64, s2: f64| {
        let s = if x < mu { s1 } else { s2 };
        (-0.5 * ((x - mu) / s).powi(2)).exp()
    };
    let (mut x, mut y, mut z) = (0.0f64, 0.0f64, 0.0f64);
    for i in 0..=80 {
        let nm = 380.0 + 5.0 * f64::from(i);
        let m = nm * 1e-9;
        let planck = m.powi(-5) / ((1.438_776_877e-2 / (m * t)).exp() - 1.0);
        x += planck * (1.056 * lobe(nm, 599.8, 37.9, 31.0) + 0.362 * lobe(nm, 442.0, 16.0, 26.7) - 0.065 * lobe(nm, 501.1, 20.4, 26.2));
        y += planck * (0.821 * lobe(nm, 568.8, 46.9, 40.5) + 0.286 * lobe(nm, 530.9, 16.3, 31.1));
        z += planck * (1.217 * lobe(nm, 437.0, 11.8, 36.0) + 0.681 * lobe(nm, 459.0, 26.0, 13.8));
    }
    let rgb = [3.2406 * x - 1.5372 * y - 0.4986 * z, -0.9689 * x + 1.8758 * y + 0.0415 * z, 0.0557 * x - 0.2040 * y + 1.0570 * z].map(|c| c.max(0.0));
    let lum = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    if lum.is_finite() && lum > 0.0 { rgb.map(|c| (c / lum) as f32) } else { [1.0; 3] }
}

/// The settings of a camera object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraData {
    /// Millimetres.
    pub focal_length: f32,
    /// Width of the film (millimetres); the lens's view across it is `2·atan(width / 2f)`.
    pub sensor_width: f32,
    /// Height of the film (millimetres); sets the frame shape shown while looking through.
    pub sensor_height: f32,
    /// Nearest and farthest distance drawn in the viewport (metres).
    pub near: f32,
    pub far: f32,
    /// Distance to the plane that is sharp (metres).
    pub focus_distance: f32,
    /// The lens opening as an f-number; 0 is a pinhole with no blur.
    pub f_stop: f32,
    /// A flat (parallel) view that sees `ortho_height` metres vertically.
    pub orthographic: bool,
    pub ortho_height: f32,
    /// Straight blades of the aperture (3 to 16): out-of-focus highlights take that many sides;
    /// 0 is a round opening.
    pub blades: u32,
    /// Turn of the blade polygon, degrees.
    pub blade_rotation: f32,
    /// Radial lens distortion, -0.5 to 0.5: positive bows straight lines outwards (barrel),
    /// negative inwards (pincushion).
    pub distortion: f32,
    /// The colour temperature (kelvin) that pictures show as white: light of a lower
    /// temperature looks neutral when this is set to it. 6500 changes nothing.
    pub white_balance: f32,
}

/// The neutral white balance, kelvin.
pub const NEUTRAL_KELVIN: f32 = 6500.0;

impl Default for CameraData {
    fn default() -> Self {
        CameraData {
            focal_length: 50.0,
            sensor_width: 36.0,
            sensor_height: 24.0,
            near: 0.1,
            far: 1000.0,
            focus_distance: 5.0,
            f_stop: 0.0,
            orthographic: false,
            ortho_height: 5.0,
            blades: 0,
            blade_rotation: 0.0,
            distortion: 0.0,
            white_balance: NEUTRAL_KELVIN,
        }
    }
}

impl CameraData {
    /// The settings with every number put in its range.
    pub fn sanitized(&self) -> CameraData {
        let d = CameraData::default();
        let num = |v: f32, lo: f32, hi: f32, fallback: f32| if v.is_finite() { v.clamp(lo, hi) } else { fallback };
        let near = num(self.near, 1e-4, 1e5, d.near);
        CameraData {
            focal_length: num(self.focal_length, 4.0, 2000.0, d.focal_length),
            sensor_width: num(self.sensor_width, 1.0, 200.0, d.sensor_width),
            sensor_height: num(self.sensor_height, 1.0, 200.0, d.sensor_height),
            near,
            far: num(self.far, near * 1.001, 1e7, d.far.max(near * 2.0)),
            focus_distance: num(self.focus_distance, 1e-3, 1e6, d.focus_distance),
            f_stop: if self.f_stop.is_finite() && self.f_stop > 0.0 { self.f_stop.clamp(0.5, 64.0) } else { 0.0 },
            orthographic: self.orthographic,
            ortho_height: num(self.ortho_height, 1e-3, 1e6, d.ortho_height),
            blades: if self.blades >= 3 { self.blades.min(16) } else { 0 },
            blade_rotation: if self.blade_rotation.is_finite() { self.blade_rotation.rem_euclid(360.0) } else { 0.0 },
            distortion: num(self.distortion, -0.5, 0.5, 0.0),
            white_balance: num(self.white_balance, 1000.0, 40_000.0, NEUTRAL_KELVIN),
        }
    }

    /// The gain on each colour channel that makes light of the white balance temperature
    /// neutral, relative to [`NEUTRAL_KELVIN`], with its luminance kept at 1.
    pub fn white_balance_gain(&self) -> [f32; 3] {
        let s = self.sanitized();
        let (t, n) = (blackbody_rgb(s.white_balance), blackbody_rgb(NEUTRAL_KELVIN));
        let g = [0, 1, 2].map(|k| if t[k] > 1e-6 { (n[k] / t[k]).clamp(1.0 / 64.0, 64.0) } else { 64.0 });
        let lum = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
        if lum.is_finite() && lum > 0.0 { g.map(|v| v / lum) } else { [1.0; 3] }
    }

    /// Width over height of the film.
    pub fn film_aspect(&self) -> f32 {
        let s = self.sanitized();
        s.sensor_width / s.sensor_height
    }

    /// The vertical field of view (radians) in a picture of `aspect` (width / height). The film's
    /// width is fitted across the picture, so a wider picture shows the same width and less height.
    pub fn fov_y(&self, aspect: f32) -> f32 {
        let s = self.sanitized();
        let aspect = if aspect.is_finite() && aspect > 1e-3 { aspect } else { 1.0 };
        let half_width = (s.sensor_width * 0.5 / s.focal_length).atan();
        2.0 * (half_width.tan() / aspect).atan()
    }

    /// The lens radius in metres: `f / (2·N)`, zero for a pinhole.
    pub fn aperture_radius(&self) -> f32 {
        let s = self.sanitized();
        if s.f_stop > 0.0 { s.focal_length * 1e-3 / (2.0 * s.f_stop) } else { 0.0 }
    }
}

/// An image a render can write besides the picture itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    /// The lit picture (always written).
    Beauty,
    /// The surface's base colour, unlit.
    Albedo,
    /// The shading normal in world space.
    Normal,
    /// Distance from the camera.
    Depth,
    /// How far each pixel moved since the last frame, in pixels.
    Motion,
    /// How noisy each pixel still is.
    Variance,
    /// Light the first surface sent on through its diffuse lobes (with what came of it).
    Diffuse,
    /// Light the first surface sent on through its specular lobes: reflections, refraction, coat.
    Specular,
    /// Light seen directly: lamps, glowing surfaces, the sky.
    Emission,
    /// Which object each pixel's first sample hit (its ID, 0 for nothing), for masks.
    ObjectId,
    /// One picture per light group: the light that came from the group's lights.
    LightGroups,
    /// How much of each pixel a contour line covers (written when contour lines are on).
    Contour,
}

impl Pass {
    pub const ALL: [Pass; 12] = [
        Pass::Beauty,
        Pass::Albedo,
        Pass::Normal,
        Pass::Depth,
        Pass::Motion,
        Pass::Variance,
        Pass::Diffuse,
        Pass::Specular,
        Pass::Emission,
        Pass::ObjectId,
        Pass::LightGroups,
        Pass::Contour,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Pass::Beauty => "beauty",
            Pass::Albedo => "albedo",
            Pass::Normal => "normal",
            Pass::Depth => "depth",
            Pass::Motion => "motion",
            Pass::Variance => "variance",
            Pass::Diffuse => "diffuse",
            Pass::Specular => "specular",
            Pass::Emission => "emission",
            Pass::ObjectId => "object_id",
            Pass::LightGroups => "light_groups",
            Pass::Contour => "contour",
        }
    }

    pub fn from_id(id: &str) -> Option<Pass> {
        Pass::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn title(self) -> &'static str {
        match self {
            Pass::Beauty => "Picture",
            Pass::Albedo => "Colour",
            Pass::Normal => "Normal",
            Pass::Depth => "Depth",
            Pass::Motion => "Motion",
            Pass::Variance => "Noise",
            Pass::Diffuse => "Diffuse light",
            Pass::Specular => "Specular light",
            Pass::Emission => "Emission",
            Pass::ObjectId => "Object ID",
            Pass::LightGroups => "Light groups",
            Pass::Contour => "Contour lines",
        }
    }
}

/// The file type a render is saved as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    /// 8-bit sRGB, the picture only.
    #[default]
    Png,
    /// 32-bit linear radiance, with the extra passes as layers.
    Exr,
}

impl OutputFormat {
    pub fn extension(self) -> &'static str {
        match self {
            OutputFormat::Png => "png",
            OutputFormat::Exr => "exr",
        }
    }
}

/// How linear light becomes the colours of an 8-bit picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewTransform {
    /// The sRGB curve on the light as it is: anything brighter than white clips.
    #[default]
    Standard,
    /// A film-like curve that rolls bright light off into white instead of clipping and adds
    /// contrast in the mid-tones (the ACES filmic shape).
    FilmCurve,
    /// For a Rec. 709 video display: the ITU-R BT.709 transfer curve, highlights clip.
    Rec709,
    /// For a Display P3 screen: the light in P3 primaries with the sRGB curve, highlights clip.
    DisplayP3,
    /// An ACES-style output transform for an sRGB display: the film curve applied to each
    /// channel in ACEScg (AP1) primaries, so very bright colours also lose saturation.
    AcesStyle,
}

impl ViewTransform {
    pub const ALL: [ViewTransform; 5] =
        [ViewTransform::Standard, ViewTransform::Rec709, ViewTransform::DisplayP3, ViewTransform::FilmCurve, ViewTransform::AcesStyle];

    pub fn id(self) -> &'static str {
        match self {
            ViewTransform::Standard => "standard",
            ViewTransform::FilmCurve => "film",
            ViewTransform::Rec709 => "rec709",
            ViewTransform::DisplayP3 => "p3",
            ViewTransform::AcesStyle => "aces",
        }
    }

    pub fn from_id(id: &str) -> Option<ViewTransform> {
        ViewTransform::ALL.into_iter().find(|v| v.id() == id)
    }
}

/// Where the shutter's open time sits around a frame (motion blur).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShutterOffset {
    /// Open from half the shutter before the frame to half after it.
    #[default]
    Centred,
    /// Open at the frame, closing the shutter's length after it.
    Opening,
}

impl ShutterOffset {
    pub const ALL: [ShutterOffset; 2] = [ShutterOffset::Centred, ShutterOffset::Opening];

    pub fn id(self) -> &'static str {
        match self {
            ShutterOffset::Centred => "centred",
            ShutterOffset::Opening => "opening",
        }
    }

    pub fn from_id(id: &str) -> Option<ShutterOffset> {
        ShutterOffset::ALL.into_iter().find(|o| o.id() == id)
    }
}

/// Longest shutter, in frames.
pub const MAX_SHUTTER: f32 = 1.0;
/// Most lit bands of the cel-shading style.
pub const MAX_TOON_BANDS: u32 = 16;
/// Widest contour line, in pixels.
pub const MAX_CONTOUR_WIDTH: f32 = 16.0;

fn clamp_or(x: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if x.is_finite() { x.clamp(lo, hi) } else { fallback }
}

/// The cel-shading style of final renders: surfaces in a few flat tones of their base colour
/// instead of light transport.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToonConfig {
    pub enabled: bool,
    /// Lit tones between the shadow tone and full light (1 to [`MAX_TOON_BANDS`]).
    pub bands: u32,
    /// Blend between two tones, as a share of a band (0: hard steps, 1: smooth).
    pub softness: f32,
    /// Brightness of the shadow tone (0 to 1 of full light).
    pub shadow: f32,
    /// Brightness of a rim where the surface turns away from the camera (0: none, up to 4).
    pub rim: f32,
}

impl Default for ToonConfig {
    /// Off, with two lit tones over a shadow tone of 0.35, like the viewport's Toon look.
    fn default() -> Self {
        ToonConfig { enabled: false, bands: 2, softness: 0.05, shadow: 0.35, rim: 0.0 }
    }
}

impl ToonConfig {
    pub fn sanitized(&self) -> ToonConfig {
        let d = ToonConfig::default();
        ToonConfig {
            enabled: self.enabled,
            bands: self.bands.clamp(1, MAX_TOON_BANDS),
            softness: clamp_or(self.softness, 0.0, 1.0, d.softness),
            shadow: clamp_or(self.shadow, 0.0, 1.0, d.shadow),
            rim: clamp_or(self.rim, 0.0, 4.0, d.rim),
        }
    }
}

/// The grade of final renders: the slope, offset and power of the ASC Color Decision List per
/// channel, then saturation around the Rec. 709 luminance, applied in linear light before the
/// view transform.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grade {
    /// Multiplies each channel (0 to 16).
    pub slope: [f32; 3],
    /// Added to each channel after the slope (-1 to 1).
    pub offset: [f32; 3],
    /// The power each channel is raised to (0.1 to 10).
    pub power: [f32; 3],
    /// 0 is grey, 1 unchanged, up to 4.
    pub saturation: f32,
}

impl Default for Grade {
    /// No change.
    fn default() -> Self {
        Grade { slope: [1.0; 3], offset: [0.0; 3], power: [1.0; 3], saturation: 1.0 }
    }
}

impl Grade {
    pub fn sanitized(&self) -> Grade {
        Grade {
            slope: self.slope.map(|v| clamp_or(v, 0.0, 16.0, 1.0)),
            offset: self.offset.map(|v| clamp_or(v, -1.0, 1.0, 0.0)),
            power: self.power.map(|v| clamp_or(v, 0.1, 10.0, 1.0)),
            saturation: clamp_or(self.saturation, 0.0, 4.0, 1.0),
        }
    }

    pub fn is_identity(&self) -> bool {
        *self == Grade::default()
    }
}

/// What the lens and film add to final renders after the light is traced (all off by default):
/// glare, vignetting, lateral chromatic aberration, grain, and the grade.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostConfig {
    /// Share of the light the lens scatters into a soft halo (0 to 0.5).
    pub bloom: f32,
    /// Width of the widest part of the halo, as a share of the picture's diagonal (0.005 to 1).
    pub bloom_radius: f32,
    /// Fall-off toward the corners: the tangent of the angle a corner is seen at (0 to 2).
    pub vignette: f32,
    /// Red imaged larger and blue smaller by this share at the corners (0 to 0.05).
    pub aberration: f32,
    /// Film grain: how much a mid-grey pixel varies (0 to 0.5).
    pub grain: f32,
    /// The grain's pattern.
    pub grain_seed: u32,
    pub grade: Grade,
}

impl Default for PostConfig {
    fn default() -> Self {
        PostConfig { bloom: 0.0, bloom_radius: 0.15, vignette: 0.0, aberration: 0.0, grain: 0.0, grain_seed: 0, grade: Grade::default() }
    }
}

impl PostConfig {
    pub fn sanitized(&self) -> PostConfig {
        let d = PostConfig::default();
        PostConfig {
            bloom: clamp_or(self.bloom, 0.0, 0.5, 0.0),
            bloom_radius: clamp_or(self.bloom_radius, 0.005, 1.0, d.bloom_radius),
            vignette: clamp_or(self.vignette, 0.0, 2.0, 0.0),
            aberration: clamp_or(self.aberration, 0.0, 0.05, 0.0),
            grain: clamp_or(self.grain, 0.0, 0.5, 0.0),
            grain_seed: self.grain_seed,
            grade: self.grade.sanitized(),
        }
    }

    /// Whether it leaves a picture as it is.
    pub fn is_identity(&self) -> bool {
        let s = self.sanitized();
        s.bloom == 0.0 && s.vignette == 0.0 && s.aberration == 0.0 && s.grain == 0.0 && s.grade.is_identity()
    }
}

/// Air that fills the whole scene: haze, smoke or mist that thins with height, for depth fog and
/// aerial perspective without a volume object. Its density falls by a factor of e for every
/// `falloff` metres above `base` (0: the same everywhere) and stays at its `base` value below.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Atmosphere {
    /// Light scattered or absorbed per metre at `base` (0: no air; at most 10).
    pub density: f32,
    /// Height (metres) where the density is `density`.
    pub base: f32,
    /// Metres over which the density falls by e (0: uniform; up to 10 000).
    pub falloff: f32,
    /// Share of the light met that is scattered rather than absorbed, per channel (its colour).
    pub color: [f32; 3],
    /// Forward (toward 1) or backward (toward -1) scattering: 0.6 to 0.9 makes the glow around
    /// lights seen through haze.
    pub anisotropy: f32,
    /// Light the air gives off itself, per metre at `base` (e.g. a fire's glow lighting smoke).
    pub emission: [f32; 3],
}

impl Default for Atmosphere {
    fn default() -> Self {
        Atmosphere { density: 0.0, base: 0.0, falloff: 0.0, color: [1.0; 3], anisotropy: 0.0, emission: [0.0; 3] }
    }
}

/// Densest air an atmosphere may have.
pub const MAX_ATMOSPHERE_DENSITY: f32 = 10.0;

impl Atmosphere {
    pub fn sanitized(&self) -> Atmosphere {
        Atmosphere {
            density: clamp_or(self.density, 0.0, MAX_ATMOSPHERE_DENSITY, 0.0),
            base: clamp_or(self.base, -1.0e5, 1.0e5, 0.0),
            falloff: clamp_or(self.falloff, 0.0, 1.0e4, 0.0),
            color: self.color.map(|c| clamp_or(c, 0.0, 1.0, 1.0)),
            anisotropy: clamp_or(self.anisotropy, -0.95, 0.95, 0.0),
            emission: self.emission.map(|c| clamp_or(c, 0.0, 1.0e3, 0.0)),
        }
    }

    pub fn is_on(&self) -> bool {
        self.sanitized().density > 0.0
    }
}

/// Contour lines drawn over final renders where depth or surface direction jumps between pixels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContourConfig {
    pub enabled: bool,
    /// Line width in pixels (0.5 to [`MAX_CONTOUR_WIDTH`]).
    pub width: f32,
    /// Line colour, linear RGB (0 to 1 each).
    pub color: [f32; 3],
    /// Relative depth difference that starts a line (0.001 to 10).
    pub depth: f32,
    /// Angle between surface directions that starts a crease line, in degrees (1 to 180; 180
    /// draws no creases).
    pub angle: f32,
}

impl Default for ContourConfig {
    fn default() -> Self {
        ContourConfig { enabled: false, width: 1.5, color: [0.0; 3], depth: 0.1, angle: 40.0 }
    }
}

impl ContourConfig {
    pub fn sanitized(&self) -> ContourConfig {
        let d = ContourConfig::default();
        ContourConfig {
            enabled: self.enabled,
            width: clamp_or(self.width, 0.5, MAX_CONTOUR_WIDTH, d.width),
            color: self.color.map(|c| clamp_or(c, 0.0, 1.0, 0.0)),
            depth: clamp_or(self.depth, 1e-3, 10.0, d.depth),
            angle: clamp_or(self.angle, 1.0, 180.0, d.angle),
        }
    }
}

/// The order in which a bucket render fills the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BucketOrder {
    /// Outward from the centre, ring by ring.
    #[default]
    Spiral,
    /// Row by row from the top left.
    Rows,
}

impl BucketOrder {
    pub const ALL: [BucketOrder; 2] = [BucketOrder::Spiral, BucketOrder::Rows];

    pub fn id(self) -> &'static str {
        match self {
            BucketOrder::Spiral => "spiral",
            BucketOrder::Rows => "rows",
        }
    }

    pub fn from_id(id: &str) -> Option<BucketOrder> {
        BucketOrder::ALL.into_iter().find(|o| o.id() == id)
    }
}

/// The working colour spaces built in: the light's own (linear Rec. 709 / sRGB primaries) and
/// ACEScg. A colour config file may add more by name.
pub const WORKING_SPACES: [&str; 2] = ["rec709", "acescg"];
/// Longest file path or name a project keeps for its colour settings.
pub const MAX_COLOUR_TEXT: usize = 4096;

/// Largest picture side a project may ask for.
pub const MAX_SIDE: u32 = 8192;
/// Smallest and largest noise threshold of adaptive sampling (a relative error).
pub const MIN_NOISE_THRESHOLD: f32 = 1e-4;
pub const MAX_NOISE_THRESHOLD: f32 = 1.0;
/// Smallest and largest bucket side, in pixels.
pub const MIN_BUCKET: u32 = 16;
pub const MAX_BUCKET: u32 = 4096;
/// The longest time limit, in seconds (a week).
pub const MAX_TIME_LIMIT: f32 = 604_800.0;
/// Most frames one render queue holds.
pub const MAX_FRAMES: u32 = 100_000;

/// What a render of the project uses, saved with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenderConfig {
    /// The camera object renders look through; `None` renders the active viewport's view.
    pub camera: Option<ObjectId>,
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    /// How many times light may bounce.
    pub bounces: u32,
    /// How many of those bounces may be diffuse, glossy and transmitted (each 0 to 64; 0 keeps
    /// only direct light of that kind).
    pub lobe_bounces: [u32; 3],
    /// Upper bound on the brightness one indirect sample adds (0: none); removes rare bright
    /// specks at the cost of a little energy.
    pub clamp: f32,
    /// The frames a queue renders: first, last (both included) and the step between them.
    pub frame_start: i32,
    pub frame_end: i32,
    pub frame_step: u32,
    pub format: OutputFormat,
    /// What an EXR holds besides the picture.
    pub passes: Vec<Pass>,
    /// Write an EXR's colour layers as 16-bit (half) floats, half the size; depth stays 32-bit.
    pub exr_half: bool,
    /// Write an EXR with one part per layer (picture, albedo, normal, depth, motion, variance)
    /// instead of one part holding every layer by its channel names.
    pub exr_parts: bool,
    /// The part of the picture to keep, as fractions of its size: left, top, right, bottom.
    pub region: Option<[f32; 4]>,
    /// Filter the noise out of finished pictures.
    pub denoise: bool,
    /// Brightness of 8-bit pictures, in stops.
    pub exposure: f32,
    /// How 8-bit pictures turn light into colours (EXR files keep the light as it is).
    pub view: ViewTransform,
    /// The colour space files hold their light in: `rec709` (the light as traced), `acescg`, or
    /// a space the colour config file names. EXR files say which in their chromaticities.
    pub working_space: String,
    /// A colour config file (TOML, see docs/colour-config.md) adding spaces and views; empty for
    /// none.
    pub colour_config: String,
    /// A view the colour config file names, used instead of `view`; empty for none.
    pub config_view: String,
    /// A `.cube` 3D LUT applied as a look to 8-bit pictures, after the view; empty for none.
    pub look: String,
    /// Where a queue writes; frame numbers go before the extension (or in place of `#` signs).
    pub output: String,
    /// Adaptive sampling: after `min_samples`, a pixel whose estimated relative error is below
    /// `noise_threshold` takes no more samples; `samples` stays the most any pixel takes.
    pub adaptive: bool,
    pub noise_threshold: f32,
    pub min_samples: u32,
    /// Seconds after which a render stops at the end of its current pass (0: no limit).
    pub time_limit: f32,
    /// Render the picture in square buckets of `bucket_size` pixels, one after another.
    pub buckets: bool,
    pub bucket_size: u32,
    pub bucket_order: BucketOrder,
    /// The cel-shading style instead of physically based light.
    pub toon: ToonConfig,
    /// Contour lines over the finished picture.
    pub contours: ContourConfig,
    /// Motion blur: how long the shutter stays open, as a fraction of a frame (0: off, the
    /// default; at most [`MAX_SHUTTER`]). Moving and deforming objects and a moving camera blur.
    pub shutter: f32,
    /// When the shutter is open around the frame.
    pub shutter_offset: ShutterOffset,
    /// Glare, vignetting, aberration, grain and the grade of a saved picture.
    pub post: PostConfig,
    /// Air filling the scene (depth fog, haze).
    pub atmosphere: Atmosphere,
}

impl RenderConfig {
    /// The frames (fractional) at which the shutter opens and closes around `frame`, or `None`
    /// when motion blur is off.
    pub fn shutter_interval(&self, frame: f64) -> Option<(f64, f64)> {
        let s = self.sanitized().shutter;
        if s <= 0.0 || !frame.is_finite() {
            return None;
        }
        let s = f64::from(s);
        Some(match self.shutter_offset {
            ShutterOffset::Centred => (frame - s * 0.5, frame + s * 0.5),
            ShutterOffset::Opening => (frame, frame + s),
        })
    }
}

impl Default for RenderConfig {
    fn default() -> Self {
        RenderConfig {
            camera: None,
            width: 960,
            height: 540,
            samples: 256,
            bounces: 12,
            lobe_bounces: [64; 3],
            clamp: 0.0,
            frame_start: 0,
            frame_end: 0,
            frame_step: 1,
            format: OutputFormat::Png,
            passes: Vec::new(),
            exr_half: false,
            exr_parts: false,
            region: None,
            denoise: false,
            exposure: 0.0,
            view: ViewTransform::Standard,
            working_space: "rec709".into(),
            colour_config: String::new(),
            config_view: String::new(),
            look: String::new(),
            output: String::new(),
            adaptive: false,
            noise_threshold: 0.01,
            min_samples: 16,
            time_limit: 0.0,
            buckets: false,
            bucket_size: 64,
            bucket_order: BucketOrder::Spiral,
            shutter: 0.0,
            shutter_offset: ShutterOffset::Centred,
            toon: ToonConfig::default(),
            contours: ContourConfig::default(),
            post: PostConfig::default(),
            atmosphere: Atmosphere::default(),
        }
    }
}

impl RenderConfig {
    pub fn is_default(&self) -> bool {
        *self == RenderConfig::default()
    }

    /// The settings with every number put in its range.
    pub fn sanitized(&self) -> RenderConfig {
        let d = RenderConfig::default();
        let mut passes: Vec<Pass> = Vec::new();
        for p in &self.passes {
            if *p != Pass::Beauty && !passes.contains(p) {
                passes.push(*p);
            }
        }
        let region = self.region.and_then(|r| {
            let r = r.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
            (r[2] > r[0] && r[3] > r[1]).then_some(r)
        });
        let (a, b) = (self.frame_start.clamp(-1_000_000, 1_000_000), self.frame_end.clamp(-1_000_000, 1_000_000));
        RenderConfig {
            camera: self.camera,
            width: self.width.clamp(16, MAX_SIDE),
            height: self.height.clamp(16, MAX_SIDE),
            samples: self.samples.clamp(1, 1 << 20),
            bounces: self.bounces.clamp(1, 64),
            lobe_bounces: self.lobe_bounces.map(|n| n.min(64)),
            clamp: if self.clamp.is_finite() { self.clamp.clamp(0.0, 1.0e6) } else { 0.0 },
            frame_start: a,
            frame_end: b.max(a),
            frame_step: self.frame_step.clamp(1, 10_000),
            format: self.format,
            passes,
            exr_half: self.exr_half,
            exr_parts: self.exr_parts,
            region,
            denoise: self.denoise,
            exposure: if self.exposure.is_finite() { self.exposure.clamp(-16.0, 16.0) } else { d.exposure },
            view: self.view,
            working_space: {
                let w: String = self.working_space.trim().chars().take(MAX_COLOUR_TEXT).collect();
                if w.is_empty() { d.working_space } else { w }
            },
            colour_config: self.colour_config.trim().chars().take(MAX_COLOUR_TEXT).collect(),
            config_view: self.config_view.trim().chars().take(MAX_COLOUR_TEXT).collect(),
            look: self.look.trim().chars().take(MAX_COLOUR_TEXT).collect(),
            output: self.output.chars().take(4096).collect(),
            adaptive: self.adaptive,
            noise_threshold: if self.noise_threshold.is_finite() {
                self.noise_threshold.clamp(MIN_NOISE_THRESHOLD, MAX_NOISE_THRESHOLD)
            } else {
                d.noise_threshold
            },
            min_samples: self.min_samples.clamp(2, 1 << 20),
            time_limit: if self.time_limit.is_finite() { self.time_limit.clamp(0.0, MAX_TIME_LIMIT) } else { 0.0 },
            buckets: self.buckets,
            bucket_size: self.bucket_size.clamp(MIN_BUCKET, MAX_BUCKET),
            bucket_order: self.bucket_order,
            // Very short shutters are no blur at all.
            shutter: if self.shutter.is_finite() && self.shutter >= 1e-4 { self.shutter.min(MAX_SHUTTER) } else { 0.0 },
            shutter_offset: self.shutter_offset,
            toon: self.toon.sanitized(),
            contours: self.contours.sanitized(),
            post: self.post.sanitized(),
            atmosphere: self.atmosphere.sanitized(),
        }
    }

    /// The frames a queue renders, in order, at most [`MAX_FRAMES`].
    pub fn frames(&self) -> Vec<i32> {
        let c = self.sanitized();
        (c.frame_start..=c.frame_end).step_by(c.frame_step as usize).take(MAX_FRAMES as usize).collect()
    }

    /// The size of the picture after the region is cut out.
    pub fn output_size(&self) -> [u32; 2] {
        let c = self.sanitized();
        match c.region {
            Some([l, t, r, b]) => [(((r - l) * c.width as f32).round() as u32).max(1), (((b - t) * c.height as f32).round() as u32).max(1)],
            None => [c.width, c.height],
        }
    }
}

/// A camera's place in the world: where it is, which way it looks and which way is up. Scale and
/// shear are ignored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub eye: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
}

impl Placement {
    /// Read the placement off a world matrix; a degenerate matrix looks down -Z from its origin.
    pub fn of(world: Mat4) -> Placement {
        let eye = world.transform_point3(Vec3::ZERO);
        let forward = world.transform_vector3(Vec3::NEG_Z).try_normalize().unwrap_or(Vec3::NEG_Z);
        let up = world.transform_vector3(Vec3::Y).try_normalize().unwrap_or(Vec3::Y);
        let up = (up - forward * up.dot(forward)).try_normalize().unwrap_or_else(|| forward.any_orthonormal_vector());
        Placement { eye: if eye.is_finite() { eye } else { Vec3::ZERO }, forward, up }
    }
}

impl Scene {
    /// The visible light objects in tree order.
    pub fn lights(&self) -> Vec<ObjectId> {
        self.tree_order()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| self.renders(*id) && matches!(self.get(*id).map(|o| &o.kind), Some(ObjectKind::Light { .. })))
            .collect()
    }

    /// Every camera object in tree order.
    pub fn cameras(&self) -> Vec<ObjectId> {
        self.tree_order().into_iter().map(|(id, _)| id).filter(|id| matches!(self.get(*id).map(|o| &o.kind), Some(ObjectKind::Camera { .. }))).collect()
    }

    /// The settings of camera `id`, if it is a camera.
    pub fn camera_data(&self, id: ObjectId) -> Option<&CameraData> {
        match self.get(id).map(|o| &o.kind) {
            Some(ObjectKind::Camera { camera }) => Some(camera),
            _ => None,
        }
    }

    /// The camera renders look through: the chosen one if it still is a camera, else none.
    pub fn render_camera(&self) -> Option<ObjectId> {
        // The shot list decides first ([`crate::shots`]).
        if let Some((_, s)) = self.shot_at(self.anim.frame) {
            return Some(s.camera);
        }
        self.render.camera.filter(|id| self.camera_data(*id).is_some())
    }

    /// Where camera `id` is and what it settings it has, at the current frame.
    pub fn camera_view(&self, id: ObjectId) -> Option<(Placement, CameraData)> {
        let data = self.camera_data(id)?.sanitized();
        Some((Placement::of(self.world_matrix(id)), data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shutter_is_off_by_default_clamped_and_saved() {
        let d = RenderConfig::default();
        assert_eq!((d.shutter, d.shutter_interval(10.0)), (0.0, None));
        let c = RenderConfig { shutter: 0.5, ..Default::default() };
        assert_eq!(c.shutter_interval(10.0), Some((9.75, 10.25)));
        let o = RenderConfig { shutter: 0.5, shutter_offset: ShutterOffset::Opening, ..Default::default() };
        assert_eq!(o.shutter_interval(10.0), Some((10.0, 10.5)));
        for bad in [f32::NAN, -1.0, f32::NEG_INFINITY, 1e-6] {
            assert_eq!(RenderConfig { shutter: bad, ..Default::default() }.sanitized().shutter, 0.0, "{bad}");
        }
        assert_eq!(RenderConfig { shutter: 7.0, ..Default::default() }.sanitized().shutter, MAX_SHUTTER);
        let json = serde_json::to_string(&o).unwrap();
        assert!(json.contains(r#""shutter":0.5"#) && json.contains(r#""shutter_offset":"opening""#), "{json}");
        let back: RenderConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, o);
        let old: RenderConfig = serde_json::from_str("{}").unwrap();
        assert_eq!((old.shutter, old.shutter_offset), (0.0, ShutterOffset::Centred));
    }

    #[test]
    fn hostile_values_are_clamped() {
        let l = LightData {
            kind: LightKind::Spot,
            color: [f32::NAN, 5.0, -1.0],
            intensity: f32::INFINITY,
            size: -3.0,
            height: 1e30,
            spread: 0.0,
            softness: 9.0,
            image: None,
            shape: AreaShape::Disk,
            haze: f32::NAN,
            link: LinkMode::Include,
            link_objects: vec![ObjectId(3), ObjectId(3), ObjectId(9)],
            link_sun_only: true,
            group: "  key light.R/../é ".into(),
        };
        let s = l.sanitized();
        assert_eq!(s.link_objects, vec![ObjectId(3), ObjectId(9)], "a link list holds each object once");
        assert_eq!(s.group, "key_lightRé", "a group name is safe in a layer name");
        assert!(s.reaches(ObjectId(9)) && !s.reaches(ObjectId(4)));
        assert_eq!(group_name(&"x".repeat(100)).len(), MAX_GROUP_NAME);
        assert_eq!(s.color, [1.0, 1.0, 0.0]);
        assert_eq!(s.haze, 1.0, "a haze that is not a number becomes a clear day");
        assert_eq!((s.intensity, s.size, s.height, s.spread, s.softness), (300.0, 0.0, MAX_SIZE, 1.0, 1.0));
        let c = CameraData {
            focal_length: f32::NAN,
            sensor_width: -1.0,
            near: 0.0,
            far: -5.0,
            focus_distance: 0.0,
            f_stop: f32::NAN,
            ortho_height: 0.0,
            ..Default::default()
        }
        .sanitized();
        assert_eq!((c.focal_length, c.sensor_width, c.f_stop), (50.0, 1.0, 0.0));
        assert!(c.near > 0.0 && c.far > c.near && c.focus_distance > 0.0 && c.ortho_height > 0.0);
        assert!(CameraData { focal_length: 1e9, ..Default::default() }.fov_y(1.0).is_finite());
    }

    #[test]
    fn the_lens_sets_the_field_of_view_and_the_blur() {
        let c = CameraData::default();
        // 36 mm across at 50 mm: 2·atan(0.36) = 39.6° wide; in a 3:2 picture 2·atan(0.24) tall.
        assert!((c.fov_y(1.5) - 2.0 * (0.24f32).atan()).abs() < 1e-6);
        assert!((c.film_aspect() - 1.5).abs() < 1e-6);
        let longer = CameraData { focal_length: 100.0, ..c.clone() };
        assert!(longer.fov_y(1.5) < c.fov_y(1.5));
        assert_eq!(c.aperture_radius(), 0.0);
        let open = CameraData { f_stop: 2.0, ..c };
        assert!((open.aperture_radius() - 0.0125).abs() < 1e-7, "{}", open.aperture_radius());
    }

    #[test]
    fn black_bodies_go_from_red_to_blue_and_white_balance_neutralizes_them() {
        let warm = blackbody_rgb(2700.0);
        let cool = blackbody_rgb(12_000.0);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "a candle-warm light is red-orange: {warm:?}");
        assert!(cool[2] > cool[0], "a hot one is blue: {cool:?}");
        // The neutral setting changes nothing.
        let n = CameraData::default().white_balance_gain();
        assert!(n.iter().all(|g| (g - 1.0).abs() < 1e-5), "{n:?}");
        // Balanced for 3000 K, light of 3000 K comes out the colour of the neutral white.
        let g = CameraData { white_balance: 3000.0, ..Default::default() }.white_balance_gain();
        let (t, w) = (blackbody_rgb(3000.0), blackbody_rgb(NEUTRAL_KELVIN));
        let seen = [t[0] * g[0], t[1] * g[1], t[2] * g[2]];
        for k in 0..3 {
            assert!((seen[k] / seen[1] - w[k] / w[1]).abs() < 1e-3, "{seen:?} vs {w:?}");
        }
        assert!(g[2] > g[0], "a warm balance adds blue: {g:?}");
        // Hostile settings are held in range.
        let h = CameraData { blades: 2, blade_rotation: f32::NAN, distortion: 9.0, white_balance: f32::INFINITY, ..Default::default() }.sanitized();
        assert_eq!((h.blades, h.blade_rotation, h.distortion, h.white_balance), (0, 0.0, 0.5, NEUTRAL_KELVIN));
        assert_eq!(CameraData { blades: 99, blade_rotation: -30.0, ..Default::default() }.sanitized().blades, 16);
        assert!(blackbody_rgb(f32::NAN).iter().chain(blackbody_rgb(1e9).iter()).all(|c| c.is_finite()));
        // A camera saved before these settings reads with neutral ones.
        let old: CameraData = serde_json::from_str(r#"{"focal_length":35}"#).unwrap();
        assert_eq!((old.blades, old.distortion, old.white_balance), (0, 0.0, NEUTRAL_KELVIN));
    }

    #[test]
    fn light_links_and_groups_save_and_old_lights_light_everything_in_no_group() {
        let l = LightData { link: LinkMode::Exclude, link_objects: vec![ObjectId(7)], group: "rim".into(), ..LightData::of(LightKind::Spot) };
        let back: LightData = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert!(!back.reaches(ObjectId(7)) && back.reaches(ObjectId(8)));
        let old: LightData = serde_json::from_str(r#"{"kind":"point","intensity":5}"#).unwrap();
        assert_eq!((old.link, old.link_objects.len(), old.group.as_str()), (LinkMode::All, 0, ""));
        assert!(old.reaches(ObjectId(1)));
        assert_eq!(LinkMode::ALL.map(LinkMode::id), ["all", "include", "exclude"]);
        assert_eq!(LinkMode::from_id("exclude"), Some(LinkMode::Exclude));
        assert_eq!(Pass::from_id("light_groups"), Some(Pass::LightGroups));
    }

    #[test]
    fn area_light_shapes_save_and_old_lights_are_rectangles() {
        let json = serde_json::to_string(&LightData { shape: AreaShape::Sphere, ..LightData::of(LightKind::Area) }).unwrap();
        assert_eq!(serde_json::from_str::<LightData>(&json).unwrap().shape, AreaShape::Sphere);
        assert_eq!(serde_json::from_str::<LightData>(r#"{"kind":"area"}"#).unwrap().shape, AreaShape::Rectangle);
        assert_eq!(LightData { shape: AreaShape::Disk, ..LightData::of(LightKind::Area) }.sanitized().shape, AreaShape::Disk);
        assert_eq!(AreaShape::ALL.map(AreaShape::id), ["rectangle", "disk", "sphere"]);
    }

    #[test]
    fn render_settings_are_clamped_and_list_their_frames() {
        let c = RenderConfig {
            width: 5,
            height: 99_999,
            samples: 0,
            bounces: 1000,
            frame_start: 5,
            frame_end: 2,
            frame_step: 0,
            exposure: f32::NAN,
            lobe_bounces: [3, 900, 0],
            clamp: f32::NAN,
            region: Some([0.5, 0.5, 0.4, 0.9]),
            ..Default::default()
        }
        .sanitized();
        assert_eq!((c.width, c.height, c.samples, c.bounces, c.frame_step, c.exposure), (16, MAX_SIDE, 1, 64, 1, 0.0));
        assert_eq!((c.lobe_bounces, c.clamp), ([3, 64, 0], 0.0));
        let old: RenderConfig = serde_json::from_str(r#"{"width":640}"#).unwrap();
        assert_eq!(old.view, ViewTransform::Standard, "projects from before view transforms stay standard");
        assert_eq!(ViewTransform::from_id("film"), Some(ViewTransform::FilmCurve));
        assert_eq!(ViewTransform::from_id("log"), None);
        // Colour settings: projects from before them work in the light's own space, and the
        // texts a project keeps are trimmed and bounded.
        assert_eq!((old.working_space.as_str(), old.look.as_str(), old.colour_config.as_str()), ("rec709", "", ""));
        assert!(ViewTransform::ALL.iter().all(|v| ViewTransform::from_id(v.id()) == Some(*v)));
        let long = RenderConfig { working_space: "  ".into(), look: "x".repeat(10_000), config_view: " Warm ".into(), ..Default::default() }.sanitized();
        assert_eq!((long.working_space.as_str(), long.look.len(), long.config_view.as_str()), ("rec709", MAX_COLOUR_TEXT, "Warm"));
        let json = serde_json::to_string(&RenderConfig { working_space: "acescg".into(), view: ViewTransform::AcesStyle, ..Default::default() }).unwrap();
        let back: RenderConfig = serde_json::from_str(&json).unwrap();
        assert_eq!((back.working_space.as_str(), back.view), ("acescg", ViewTransform::AcesStyle));
        assert_eq!((c.frame_start, c.frame_end, c.region), (5, 5, None), "an empty range is one frame and an upside-down region is none");
        let q = RenderConfig { frame_start: 1, frame_end: 10, frame_step: 3, ..Default::default() };
        assert_eq!(q.frames(), vec![1, 4, 7, 10]);
        let huge = RenderConfig { frame_start: -1_000_000, frame_end: 1_000_000, ..Default::default() };
        assert_eq!(huge.frames().len(), MAX_FRAMES as usize, "a queue is bounded");
        let r = RenderConfig { width: 200, height: 100, region: Some([0.25, 0.0, 0.75, 0.5]), ..Default::default() };
        assert_eq!(r.output_size(), [100, 50]);
        let p = RenderConfig { passes: vec![Pass::Beauty, Pass::Depth, Pass::Depth, Pass::Normal], ..Default::default() }.sanitized();
        assert_eq!(p.passes, vec![Pass::Depth, Pass::Normal]);
        assert!(RenderConfig::default().is_default() && !q.is_default());
        // Sampling settings: hostile numbers are held in range, and old projects read as before.
        let s = RenderConfig { noise_threshold: f32::NAN, min_samples: 0, time_limit: f32::INFINITY, bucket_size: 1, ..Default::default() }.sanitized();
        assert_eq!((s.noise_threshold, s.min_samples, s.time_limit, s.bucket_size), (0.01, 2, 0.0, MIN_BUCKET));
        let s = RenderConfig { noise_threshold: 50.0, time_limit: 1e12, bucket_size: u32::MAX, ..Default::default() }.sanitized();
        assert_eq!((s.noise_threshold, s.time_limit, s.bucket_size), (MAX_NOISE_THRESHOLD, MAX_TIME_LIMIT, MAX_BUCKET));
        assert_eq!(RenderConfig { time_limit: -5.0, ..Default::default() }.sanitized().time_limit, 0.0);
        assert!(!old.adaptive && !old.buckets && old.time_limit == 0.0 && old.bucket_order == BucketOrder::Spiral);
        let json =
            serde_json::to_string(&RenderConfig { adaptive: true, buckets: true, bucket_order: BucketOrder::Rows, time_limit: 30.0, ..Default::default() })
                .unwrap();
        assert!(json.contains(r#""bucket_order":"rows""#) && json.contains(r#""time_limit":30.0"#), "{json}");
        let back: RenderConfig = serde_json::from_str(&json).unwrap();
        assert!(back.adaptive && back.buckets && back.bucket_order == BucketOrder::Rows);
        assert_eq!(BucketOrder::from_id("rows"), Some(BucketOrder::Rows));
    }

    #[test]
    fn toon_and_contour_settings_load_old_projects_and_are_clamped() {
        let old: RenderConfig = serde_json::from_str(r#"{"width":640,"samples":8}"#).unwrap();
        assert_eq!((old.toon, old.contours), (ToonConfig::default(), ContourConfig::default()), "projects from before the styles render as before");
        assert!(!old.toon.enabled && !old.contours.enabled);
        let partial: RenderConfig = serde_json::from_str(r#"{"toon":{"enabled":true},"contours":{"width":3.0}}"#).unwrap();
        assert!(partial.toon.enabled && partial.toon.bands == 2 && partial.contours.width == 3.0 && !partial.contours.enabled);
        let c = RenderConfig {
            toon: ToonConfig { enabled: true, bands: 0, softness: f32::NAN, shadow: 7.0, rim: -1.0 },
            contours: ContourConfig { enabled: true, width: 1e9, color: [f32::NAN, 2.0, -1.0], depth: 0.0, angle: f32::INFINITY },
            ..Default::default()
        }
        .sanitized();
        assert_eq!(c.toon, ToonConfig { enabled: true, bands: 1, softness: 0.05, shadow: 1.0, rim: 0.0 });
        assert_eq!(c.contours, ContourConfig { enabled: true, width: MAX_CONTOUR_WIDTH, color: [0.0, 1.0, 0.0], depth: 1e-3, angle: 40.0 });
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<RenderConfig>(&json).unwrap(), c);
        assert_eq!(Pass::from_id("contour"), Some(Pass::Contour));
    }

    #[test]
    fn a_placement_reads_the_world_matrix() {
        let m = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)) * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2) * Mat4::from_scale(Vec3::splat(4.0));
        let p = Placement::of(m);
        assert!((p.eye - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5);
        // Turned a quarter about Y, -Z becomes -X.
        assert!((p.forward - Vec3::NEG_X).length() < 1e-5, "{:?}", p.forward);
        assert!((p.up - Vec3::Y).length() < 1e-5 && p.up.dot(p.forward).abs() < 1e-5);
        let bad = Placement::of(Mat4::ZERO);
        assert_eq!((bad.forward, bad.eye), (Vec3::NEG_Z, Vec3::ZERO));
    }
}
