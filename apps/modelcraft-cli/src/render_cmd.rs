//! `modelcraft-cli render`: a path-traced image of a project, model file or built-in scene.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::look_args::{AtmosphereArgs, PostArgs};
use modelcraft_engine::Document;
use modelcraft_engine::scene::stage::{BucketOrder, ContourConfig, MAX_SHUTTER, OutputFormat, Pass, RenderConfig, ToonConfig, ViewTransform};
use modelcraft_render::batch;
use modelcraft_render::displace::DisplacementReport;
use modelcraft_render::drive::{Plan, drive};
use modelcraft_render::pathtrace::AdaptiveSampling;
use modelcraft_render::pathtrace::integrator::IntegratorSettings;
use modelcraft_render::pathtrace::{DenoiseMode, RestirMode, RestirSettings};
use modelcraft_render::pathtrace::{Film, RenderSettings, Scene, scenes};
use modelcraft_render::pathtrace_gpu::{GpuContext, GpuOptions};
use modelcraft_render::trace::{ExportOptions, Lighting, export_builder_report, load_panorama, scene_bounds};
use modelcraft_render::{Camera, Projection};

pub const USAGE: &str = "  render <file|builtin:NAME> -o <out.png> [options]
                                    path-trace an image. Built-in scenes: cornell, materials,
                                    interior, night-street, studio, showcase, water, furnace, campfire
                                    (fire and smoke), mist (a room of fog), fur (a ball of hair),
                                    subsurface (translucent spheres). A .exr
                                    output also holds the feature images (albedo, normal, depth, motion,
                                    variance, object_id), alpha, the light passes (diffuse, specular,
                                    emission) and one layer per light group (light_<group>; see
                                    set_light_group)
      --width N --height N          image size (default 960×540)
      --samples N                   samples per pixel (default 64)
      --depth N                     bounces (default 12)
      --diffuse-bounces N --glossy-bounces N --transmission-bounces N
                                    most bounces of each kind within the total (default: no own limit;
                                    0 keeps only the direct light of that kind)
      --clamp X                     upper bound on one indirect sample's brightness (default 0: none)
      --device auto|cpu|gpu         auto uses a hardware GPU when there is one
      --yaw DEG --pitch DEG --fov DEG   camera around the framed scene; --ortho for no perspective
      --exposure EV                 brightness in stops (default 0)
      --view VIEW                   how a PNG turns light into colours: standard (the sRGB curve), rec709
                                    (the BT.709 curve), p3 (Display P3), film (a curve that rolls
                                    highlights off instead of clipping), aces (that curve in ACEScg
                                    primaries, ACES-style), or a view of --colour-config (default standard)
      --working-space NAME          the space an EXR holds its light in: rec709 (the light as traced,
                                    default), acescg, or a space of --colour-config; the file's
                                    chromaticities name it
      --look FILE.cube              a 3D LUT applied to the PNG's display colours, after the view
      --colour-config FILE.toml     ModelCraft's colour config (docs/colour-config.md): more spaces and views
      --region X0,Y0,X1,Y1          render only this part of the picture (fractions 0..1 from the top
                                    left); a PNG is cut to it, an EXR keeps it in place in the whole picture
      --guiding --splitting         learn where light comes from and sample that way; end or
                                    multiply paths by their expected contribution (CPU only)
      --restir MODE                 resampled direct light at the first surface (ReSTIR DI):
                                    unbiased (same expected image, for finals) or viewport
                                    (adds temporal reuse, faster to clean, slightly biased)
      --restir-candidates N         light samples per pixel and pass (default 8)
      --restir-neighbors N          neighbouring pixels merged per pass (default 4)
      --denoise [MODE]              remove the noise from the picture: nfor (the default; regression on
                                    the two half renderings, for finals) or svgf (the interactive
                                    filter). A .exr then holds the filtered image as R, G, B and the
                                    original as noisy.R/G/B
      --hardware-rays               trace through the GPU's ray-query hardware (needs a build with the
                                    hw-ray-query feature and a device that has it; otherwise software)
      --bvh binary|wide             traversal structure: the binary tree (default) or its compressed 8-wide
                                    form (faster on the CPU, not on the GPU; see docs/performance.md)
      --sky R,G,B                   uniform sky light instead of the studio light; --no-ground
      --sun ELEVATION[,AZIMUTH]     daylight: a physical sky with the sun at these angles (degrees)
      --env FILE.hdr [--env-rotation DEG]  light the scene with an HDR or EXR panorama
      --variant N                   render scene variant N (see `variant` in `modelcraft-cli commands`); the
                                    file is not changed
      --camera NAME|ID              look through this camera object (by default the project's render
                                    camera, else a view that frames the scene); --no-camera to ignore it
      --frames FIRST-LAST[:STEP]    render a range of frames of the project to numbered files
                                    (out_0001.png, or the # signs of the name: out_####.png)
      --toon [BANDS]                cel shading: each surface in flat tones of its base colour, BANDS lit
                                    tones (1-16, default 2) over a shadow tone; --no-toon turns a project's off
      --toon-softness X --toon-shadow X --toon-rim X
                                    blend between tones (0-1, default 0.05), shadow tone (0-1, default
                                    0.35), rim brightness where surfaces turn away (0-4, default 0)
      --contours [WIDTH]            contour lines over the picture, WIDTH pixels wide (0.5-16, default 1.5),
                                    where depth or surface direction jumps; --no-contours turns a project's off
      --contour-color R,G,B --contour-depth X --contour-angle DEG
                                    line colour (0-1 each, default black), relative depth step (default 0.1)
                                    and crease angle (default 40; 180: outlines only) that start a line.
                                    A project's saved styles apply unless these options change them
      --passes LIST                 EXR layers to keep: albedo,normal,depth,motion,variance,
                                    diffuse,specular,emission,object_id,light_groups,contour
                                    or none (default all; contour only with --contours)
      --half                        EXR colour layers as 16-bit floats (half the size; depth stays 32-bit)
      --multipart                   EXR with one part per layer (rgba, albedo, normal, depth, motion, variance, diffuse,
                                    specular, emission, object_id)
      --adaptive                    adaptive sampling: after --min-samples (default 16), a pixel whose
                                    estimated relative error is below --noise-threshold (default 0.01)
                                    takes no more samples; --samples is then the most a pixel takes
      --noise-threshold X           the relative error at which a pixel stops (0.0001 to 1; implies --adaptive)
      --min-samples N               samples every pixel takes before it may stop (default 16)
      --time-limit SECONDS          stop at the end of the pass running when this much time has passed
                                    (each frame with --frames); the report says whether it was reached
      --motion-blur SHUTTER         motion blur: the shutter as a fraction of a frame (0 off, up to 1)
      --buckets SIZE                render the picture in square buckets of SIZE pixels (16 to 4096), one
                                    after another; the same picture as without them
      --bucket-order spiral|rows    the buckets outward from the centre (default) or row by row
      --seed N";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Auto,
    Cpu,
    Gpu,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderArgs {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    pub depth: u32,
    /// Most diffuse, glossy and transmitted bounces.
    pub lobe_bounces: [u32; 3],
    /// Upper bound on one indirect sample (0: none).
    pub clamp: f32,
    pub seed: u32,
    pub device: Device,
    pub exposure: f32,
    /// How a PNG turns light into colours.
    pub view: ViewTransform,
    /// A view of the colour config, used instead of `view`.
    pub config_view: Option<String>,
    /// The space an EXR holds its light in (`rec709`, `acescg` or a config space).
    pub working_space: String,
    /// A `.cube` look and a colour config file.
    pub look: Option<String>,
    pub colour_config: Option<String>,
    /// Render only this part of the picture: left, top, right, bottom as fractions.
    pub region: Option<[f32; 4]>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
    pub fov: Option<f32>,
    pub ortho: bool,
    pub sky: Option<[f32; 3]>,
    /// Sun elevation and azimuth in degrees.
    pub sun: Option<[f32; 2]>,
    pub env: Option<String>,
    pub env_rotation: f32,
    pub ground: bool,
    /// Path guiding and adaptive roulette/splitting (CPU only).
    pub guiding: bool,
    pub splitting: bool,
    pub restir: RestirSettings,
    pub denoise: DenoiseMode,
    pub wide_bvh: bool,
    pub hardware_rays: bool,
    /// Render this scene variant (the file is not changed).
    pub variant: Option<u32>,
    /// A camera object, by name or id; `None` takes the project's own choice.
    pub camera: Option<String>,
    /// Render from the framing view even when the project has a render camera.
    pub no_camera: bool,
    /// A range of frames to render to numbered files: first, last, step.
    pub frames: Option<(i32, i32, u32)>,
    /// The EXR layers besides the picture; `None` keeps all of them.
    pub passes: Option<Vec<Pass>>,
    /// Write EXR colour layers as 16-bit floats.
    pub half: bool,
    /// Write an EXR with one part per layer.
    pub multi_part: bool,
    /// Adaptive sampling, its noise threshold (a relative error) and the samples before it may stop a pixel.
    pub adaptive: bool,
    pub noise_threshold: f32,
    pub min_samples: u32,
    /// Seconds after which the render stops at the end of its pass.
    pub time_limit: Option<f64>,
    /// Bucket side in pixels, when the picture renders bucket by bucket.
    pub buckets: Option<u32>,
    pub bucket_order: BucketOrder,
    /// Motion blur: the shutter as a fraction of a frame (`None` keeps the project's).
    pub motion_blur: Option<f32>,
    /// Changes to the cel-shading style (a project's saved style is the starting point).
    pub toon: ToonArgs,
    /// Changes to the contour lines.
    pub contours: ContourArgs,
    /// Lens effects and the grade (`--bloom`, `--grade-slope`, …).
    pub post: PostArgs,
    /// Air filling the scene (`--fog`, …).
    pub atmosphere: AtmosphereArgs,
}

/// The cel-shading options given on the command line; `None` keeps what the project says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToonArgs {
    pub on: Option<bool>,
    pub bands: Option<u32>,
    pub softness: Option<f32>,
    pub shadow: Option<f32>,
    pub rim: Option<f32>,
}

impl ToonArgs {
    /// `base` with these options applied.
    pub fn over(&self, base: ToonConfig) -> ToonConfig {
        ToonConfig {
            enabled: self.on.unwrap_or(base.enabled),
            bands: self.bands.unwrap_or(base.bands),
            softness: self.softness.unwrap_or(base.softness),
            shadow: self.shadow.unwrap_or(base.shadow),
            rim: self.rim.unwrap_or(base.rim),
        }
        .sanitized()
    }

    /// Options that give exactly `c`.
    pub fn exactly(c: ToonConfig) -> ToonArgs {
        ToonArgs { on: Some(c.enabled), bands: Some(c.bands), softness: Some(c.softness), shadow: Some(c.shadow), rim: Some(c.rim) }
    }
}

/// The contour options given on the command line; `None` keeps what the project says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContourArgs {
    pub on: Option<bool>,
    pub width: Option<f32>,
    pub color: Option<[f32; 3]>,
    pub depth: Option<f32>,
    pub angle: Option<f32>,
}

impl ContourArgs {
    /// `base` with these options applied.
    pub fn over(&self, base: ContourConfig) -> ContourConfig {
        ContourConfig {
            enabled: self.on.unwrap_or(base.enabled),
            width: self.width.unwrap_or(base.width),
            color: self.color.unwrap_or(base.color),
            depth: self.depth.unwrap_or(base.depth),
            angle: self.angle.unwrap_or(base.angle),
        }
        .sanitized()
    }

    /// Options that give exactly `c`.
    pub fn exactly(c: ContourConfig) -> ContourArgs {
        ContourArgs { on: Some(c.enabled), width: Some(c.width), color: Some(c.color), depth: Some(c.depth), angle: Some(c.angle) }
    }
}

impl RenderArgs {
    /// These arguments with a project's saved styles under the command line's own.
    pub fn with_project_styles(&self, project: &RenderConfig) -> RenderArgs {
        RenderArgs {
            toon: ToonArgs::exactly(self.toon.over(project.toon)),
            contours: ContourArgs::exactly(self.contours.over(project.contours)),
            post: PostArgs::exactly(self.post.over(project.post)),
            atmosphere: AtmosphereArgs::exactly(self.atmosphere.over(project.atmosphere)),
            ..self.clone()
        }
    }
}

impl Default for RenderArgs {
    fn default() -> Self {
        RenderArgs {
            width: 960,
            height: 540,
            samples: 64,
            depth: 12,
            lobe_bounces: [IntegratorSettings::default().max_bounces_by_lobe[0]; 3],
            clamp: 0.0,
            seed: 0,
            device: Device::Auto,
            exposure: 0.0,
            view: ViewTransform::Standard,
            config_view: None,
            working_space: "rec709".into(),
            look: None,
            colour_config: None,
            region: None,
            yaw: None,
            pitch: None,
            fov: None,
            ortho: false,
            sky: None,
            sun: None,
            env: None,
            env_rotation: 0.0,
            ground: true,
            guiding: false,
            splitting: false,
            restir: RestirSettings::default(),
            denoise: DenoiseMode::Off,
            wide_bvh: false,
            variant: None,
            hardware_rays: false,
            camera: None,
            no_camera: false,
            frames: None,
            passes: None,
            half: false,
            multi_part: false,
            adaptive: false,
            noise_threshold: 0.01,
            min_samples: 16,
            time_limit: None,
            buckets: None,
            bucket_order: BucketOrder::Spiral,
            motion_blur: None,
            toon: ToonArgs::default(),
            contours: ContourArgs::default(),
            post: PostArgs::default(),
            atmosphere: AtmosphereArgs::default(),
        }
    }
}

fn value<'a>(a: &'a [String], name: &str) -> Option<&'a str> {
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1)).map(String::as_str)
}

fn number<T: std::str::FromStr>(a: &[String], name: &str) -> Result<Option<T>, String> {
    value(a, name).map(|v| v.parse::<T>().map_err(|_| format!("{name}: {v:?} is not a number"))).transpose()
}

pub fn parse(a: &[String]) -> Result<RenderArgs, String> {
    let d = RenderArgs::default();
    let sky = match value(a, "--sky") {
        None => None,
        Some(v) => {
            let parts: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            match parts.as_slice() {
                [g] => Some([*g; 3]),
                [r, g, b] => Some([*r, *g, *b]),
                _ => return Err(format!("--sky: expected one number or R,G,B, found {v:?}")),
            }
        }
    };
    let sun = match value(a, "--sun") {
        None => None,
        Some(v) => {
            let parts: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            match parts.as_slice() {
                [e] => Some([*e, 0.0]),
                [e, az] => Some([*e, *az]),
                _ => return Err(format!("--sun: expected ELEVATION or ELEVATION,AZIMUTH in degrees, found {v:?}")),
            }
        }
    };
    Ok(RenderArgs {
        sun,
        env: value(a, "--env").map(str::to_string),
        env_rotation: number(a, "--env-rotation")?.unwrap_or(0.0),
        width: number(a, "--width")?.unwrap_or(d.width),
        height: number(a, "--height")?.unwrap_or(d.height),
        samples: number::<u32>(a, "--samples")?.unwrap_or(d.samples).max(1),
        depth: number(a, "--depth")?.unwrap_or(d.depth),
        lobe_bounces: [
            number(a, "--diffuse-bounces")?.unwrap_or(d.lobe_bounces[0]),
            number(a, "--glossy-bounces")?.unwrap_or(d.lobe_bounces[1]),
            number(a, "--transmission-bounces")?.unwrap_or(d.lobe_bounces[2]),
        ],
        clamp: match number::<f32>(a, "--clamp")? {
            Some(x) if !(x.is_finite() && x >= 0.0) => return Err(format!("--clamp: expected a number of 0 or more, found {x}")),
            Some(x) => x,
            None => d.clamp,
        },
        seed: number(a, "--seed")?.unwrap_or(d.seed),
        device: match value(a, "--device") {
            None | Some("auto") => Device::Auto,
            Some("cpu") => Device::Cpu,
            Some("gpu") => Device::Gpu,
            Some(other) => return Err(format!("--device: expected auto, cpu or gpu, found {other:?}")),
        },
        exposure: number(a, "--exposure")?.unwrap_or(d.exposure),
        view: value(a, "--view").and_then(ViewTransform::from_id).unwrap_or(d.view),
        config_view: match value(a, "--view") {
            Some(v) if ViewTransform::from_id(v).is_none() => {
                if value(a, "--colour-config").is_none() {
                    return Err(format!("--view: expected standard, rec709, p3, film or aces (or a view of --colour-config), found {v:?}"));
                }
                Some(v.to_string())
            }
            _ => None,
        },
        working_space: value(a, "--working-space").map_or(d.working_space, str::to_string),
        look: value(a, "--look").map(str::to_string),
        colour_config: value(a, "--colour-config").map(str::to_string),
        region: parse_region(a)?,
        yaw: number(a, "--yaw")?,
        pitch: number(a, "--pitch")?,
        fov: number(a, "--fov")?,
        ortho: a.iter().any(|x| x == "--ortho"),
        sky,
        ground: !a.iter().any(|x| x == "--no-ground"),
        guiding: a.iter().any(|x| x == "--guiding"),
        splitting: a.iter().any(|x| x == "--splitting"),
        restir: parse_restir(a)?,
        denoise: parse_denoise(a)?,
        wide_bvh: parse_bvh(a)?,
        hardware_rays: a.iter().any(|x| x == "--hardware-rays"),
        half: a.iter().any(|x| x == "--half"),
        multi_part: a.iter().any(|x| x == "--multipart"),
        variant: number(a, "--variant")?,
        camera: value(a, "--camera").map(str::to_string),
        no_camera: a.iter().any(|x| x == "--no-camera"),
        frames: parse_frames(a)?,
        passes: parse_passes(a)?,
        adaptive: a.iter().any(|x| x == "--adaptive" || x == "--noise-threshold"),
        noise_threshold: match number::<f32>(a, "--noise-threshold")? {
            Some(x) if !(x.is_finite() && (1e-4..=1.0).contains(&x)) => {
                return Err(format!("--noise-threshold: expected a relative error from 0.0001 to 1, found {x}"));
            }
            Some(x) => x,
            None => d.noise_threshold,
        },
        min_samples: match number::<u32>(a, "--min-samples")? {
            Some(n) if n < 1 => return Err("--min-samples: expected 1 or more".into()),
            Some(n) => n,
            None => d.min_samples,
        },
        time_limit: match number::<f64>(a, "--time-limit")? {
            Some(t) if !(t.is_finite() && t > 0.0) => return Err(format!("--time-limit: expected a number of seconds above 0, found {t}")),
            Some(t) => Some(t.min(modelcraft_render::pathtrace::sampling::MAX_TIME_LIMIT)),
            None => None,
        },
        buckets: match number::<u32>(a, "--buckets")? {
            Some(n) if !(16..=4096).contains(&n) => return Err(format!("--buckets: expected a bucket side from 16 to 4096 pixels, found {n}")),
            n => n,
        },
        bucket_order: match value(a, "--bucket-order") {
            None => d.bucket_order,
            Some(v) => BucketOrder::from_id(v).ok_or_else(|| format!("--bucket-order: expected spiral or rows, found {v:?}"))?,
        },
        motion_blur: match number::<f32>(a, "--motion-blur")? {
            Some(x) if !(x.is_finite() && (0.0..=MAX_SHUTTER).contains(&x)) => {
                return Err(format!("--motion-blur: expected the shutter as a fraction of a frame, 0 (off) to {MAX_SHUTTER}, found {x}"));
            }
            x => x,
        },
        toon: parse_toon(a)?,
        contours: parse_contours(a)?,
        post: PostArgs::parse(a)?,
        atmosphere: AtmosphereArgs::parse(a)?,
    })
}

/// A flag that may be followed by a number: `None` when absent, `Some(None)` when given alone.
fn optional_number<T: std::str::FromStr>(a: &[String], name: &str) -> Result<Option<Option<T>>, String> {
    let Some(i) = a.iter().position(|x| x == name) else { return Ok(None) };
    match a.get(i + 1).map(String::as_str) {
        None => Ok(Some(None)),
        Some(next) if next.starts_with('-') => Ok(Some(None)),
        Some(v) => v.parse::<T>().map(|n| Some(Some(n))).map_err(|_| format!("{name}: {v:?} is not a number")),
    }
}

/// A number that must be finite.
fn finite(a: &[String], name: &str) -> Result<Option<f32>, String> {
    match number::<f32>(a, name)? {
        Some(x) if !x.is_finite() => Err(format!("{name}: expected a number, found {x}")),
        other => Ok(other),
    }
}

/// `--toon [BANDS]`, `--no-toon`, `--toon-softness`, `--toon-shadow`, `--toon-rim`.
pub fn parse_toon(a: &[String]) -> Result<ToonArgs, String> {
    let given = optional_number::<u32>(a, "--toon")?;
    let off = a.iter().any(|x| x == "--no-toon");
    if off && given.is_some() {
        return Err("--toon and --no-toon contradict each other".into());
    }
    Ok(ToonArgs {
        on: if off { Some(false) } else { given.map(|_| true) },
        bands: given.flatten(),
        softness: finite(a, "--toon-softness")?,
        shadow: finite(a, "--toon-shadow")?,
        rim: finite(a, "--toon-rim")?,
    })
}

/// `--contours [WIDTH]`, `--no-contours`, `--contour-color R,G,B`, `--contour-depth`, `--contour-angle`.
pub fn parse_contours(a: &[String]) -> Result<ContourArgs, String> {
    let given = optional_number::<f32>(a, "--contours")?;
    let off = a.iter().any(|x| x == "--no-contours");
    if off && given.is_some() {
        return Err("--contours and --no-contours contradict each other".into());
    }
    if given.flatten().is_some_and(|w| !w.is_finite()) {
        return Err("--contours: expected a width in pixels".into());
    }
    let color = match value(a, "--contour-color") {
        None => None,
        Some(v) => {
            let parts: Vec<f32> = v.split(',').filter_map(|p| p.trim().parse().ok()).filter(|c: &f32| c.is_finite()).collect();
            match parts.as_slice() {
                [g] => Some([*g; 3]),
                [r, g, b] => Some([*r, *g, *b]),
                _ => return Err(format!("--contour-color: expected one number or R,G,B, found {v:?}")),
            }
        }
    };
    Ok(ContourArgs {
        on: if off { Some(false) } else { given.map(|_| true) },
        width: given.flatten(),
        color,
        depth: finite(a, "--contour-depth")?,
        angle: finite(a, "--contour-angle")?,
    })
}

/// `--region X0,Y0,X1,Y1`: the part of the picture to render, as fractions from the top left.
pub fn parse_region(a: &[String]) -> Result<Option<[f32; 4]>, String> {
    let Some(v) = value(a, "--region") else { return Ok(None) };
    let bad = || format!("--region: expected X0,Y0,X1,Y1 with 0 <= X0 < X1 <= 1 and 0 <= Y0 < Y1 <= 1, found {v:?}");
    let parts: Vec<f32> = v.split(',').map(|p| p.trim().parse::<f32>().map_err(|_| bad())).collect::<Result<_, _>>()?;
    let [x0, y0, x1, y1] = parts.as_slice() else { return Err(bad()) };
    let ok = [x0, y0, x1, y1].iter().all(|c| c.is_finite() && (0.0..=1.0).contains(*c)) && x0 < x1 && y0 < y1;
    if !ok {
        return Err(bad());
    }
    Ok(Some([*x0, *y0, *x1, *y1]))
}

/// The project-style colour settings the arguments ask for.
pub fn colour_config(args: &RenderArgs) -> RenderConfig {
    RenderConfig {
        view: args.view,
        config_view: args.config_view.clone().unwrap_or_default(),
        working_space: args.working_space.clone(),
        look: args.look.clone().unwrap_or_default(),
        colour_config: args.colour_config.clone().unwrap_or_default(),
        exposure: args.exposure,
        region: args.region,
        ..RenderConfig::default()
    }
}

/// `--frames FIRST-LAST[:STEP]`: a range of frames to render to numbered files.
pub fn parse_frames(a: &[String]) -> Result<Option<(i32, i32, u32)>, String> {
    let Some(v) = value(a, "--frames") else { return Ok(None) };
    let bad = || format!("--frames: expected FIRST-LAST or FIRST-LAST:STEP (whole numbers), found {v:?}");
    let (range, step) = match v.split_once(':') {
        Some((r, s)) => (r, s.parse::<u32>().map_err(|_| bad())?),
        None => (v, 1),
    };
    // A minus sign can start either number: the range's own dash is the first one that follows a digit.
    let chars: Vec<(usize, char)> = range.char_indices().collect();
    let at = chars.windows(2).find(|w| w[0].1.is_ascii_digit() && w[1].1 == '-').map(|w| w[1].0).ok_or_else(bad)?;
    let (first, last) = (range[..at].parse::<i32>().map_err(|_| bad())?, range[at + 1..].parse::<i32>().map_err(|_| bad())?);
    if step == 0 || last < first {
        return Err(bad());
    }
    Ok(Some((first, last, step)))
}

/// `--passes albedo,normal,depth,motion,variance,diffuse,specular,emission,object_id,light_groups` (or `none`): the
/// EXR layers to keep.
pub fn parse_passes(a: &[String]) -> Result<Option<Vec<Pass>>, String> {
    let Some(v) = value(a, "--passes") else { return Ok(None) };
    if v == "none" {
        return Ok(Some(Vec::new()));
    }
    v.split(',')
        .map(|p| {
            Pass::from_id(p.trim()).ok_or_else(|| {
                format!("--passes: no pass {p:?} (albedo, normal, depth, motion, variance, diffuse, specular, emission, object_id, light_groups, or none)")
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// `--bvh binary|wide`: whether to trace through the 8-wide hierarchy.
pub fn parse_bvh(a: &[String]) -> Result<bool, String> {
    match value(a, "--bvh") {
        None | Some("binary") => Ok(false),
        Some("wide") => Ok(true),
        Some(other) => Err(format!("--bvh: expected binary or wide, found {other:?}")),
    }
}

/// `--denoise` alone means `nfor`; a mode may follow it.
pub fn parse_denoise(a: &[String]) -> Result<DenoiseMode, String> {
    let Some(i) = a.iter().position(|x| x == "--denoise") else { return Ok(DenoiseMode::Off) };
    match a.get(i + 1).map(String::as_str) {
        None => Ok(DenoiseMode::Nfor),
        Some(next) if next.starts_with('-') => Ok(DenoiseMode::Nfor),
        Some("off") => Ok(DenoiseMode::Off),
        Some("nfor") => Ok(DenoiseMode::Nfor),
        Some("svgf") => Ok(DenoiseMode::Svgf),
        Some(other) => Err(format!("--denoise: expected off, svgf or nfor, found {other:?}")),
    }
}

/// The `--restir`, `--restir-candidates` and `--restir-neighbors` options.
pub fn parse_restir(a: &[String]) -> Result<RestirSettings, String> {
    let mode = match value(a, "--restir") {
        None | Some("off") => RestirMode::Off,
        Some("unbiased") => RestirMode::Unbiased,
        Some("viewport") => RestirMode::Viewport,
        Some(other) => return Err(format!("--restir: expected off, unbiased or viewport, found {other:?}")),
    };
    let mut r = RestirSettings { mode, ..RestirSettings::default() };
    if let Some(n) = number::<u32>(a, "--restir-candidates")? {
        r.candidates = n.clamp(1, modelcraft_render::pathtrace::restir::MAX_CANDIDATES);
    }
    if let Some(n) = number::<u32>(a, "--restir-neighbors")? {
        r.neighbors = n.min(modelcraft_render::pathtrace::restir::MAX_NEIGHBORS);
    }
    Ok(r)
}

/// A built-in scene by name.
pub fn builtin(name: &str) -> Result<Scene, String> {
    scenes::by_name(name)
        .ok_or_else(|| format!("unknown built-in scene {name:?} ({}, water, furnace, campfire, mist, fur, subsurface)", scenes::BENCHMARKS.join(", ")))?
        .map_err(|e| e.to_string())
}

/// The view that frames the document and the lighting the arguments ask for; `--camera` picks
/// the project's render camera.
pub fn view_and_light(d: &mut Document, args: &RenderArgs) -> Result<(Camera, Lighting), String> {
    d.sync_sculpt();
    if let Some(v) = args.variant {
        d.scene.switch_variant(Some(v)).map_err(|e| e.to_string())?;
    }
    let mut cam = Camera::default();
    if let Some(v) = args.fov.filter(|v| v.is_finite()) {
        cam.fov_y = v.clamp(1.0, 170.0).to_radians();
    }
    if let Some(v) = args.yaw.filter(|v| v.is_finite()) {
        cam.yaw = v.to_radians();
    }
    if let Some(v) = args.pitch.filter(|v| v.is_finite()) {
        cam.pitch = v.clamp(-89.0, 89.0).to_radians();
    }
    if let Some((lo, hi)) = scene_bounds(&d.scene, &mut d.eval) {
        cam.frame(lo, hi);
    }
    if args.ortho {
        cam.projection = Projection::Orthographic;
    }
    let lighting = if let Some(path) = &args.env {
        Lighting::Image { image: load_panorama(path)?, rotation: args.env_rotation.to_radians() }
    } else if let Some([elevation, azimuth]) = args.sun {
        Lighting::Daylight { elevation: elevation.to_radians(), azimuth: azimuth.to_radians() }
    } else {
        args.sky.map_or(Lighting::Studio, |s| Lighting::Sky(glam::Vec3::from_array(s)))
    };
    if let Some(want) = &args.camera {
        let found = d.scene.cameras().into_iter().find(|id| d.scene.get(*id).is_some_and(|o| o.name == *want || id.0.to_string() == *want));
        d.scene.render.camera = Some(found.ok_or_else(|| format!("--camera: no camera named or numbered {want:?}"))?);
    }
    Ok((cam, lighting))
}

/// The path tracer's scene for a document, seen by a camera that frames everything.
pub fn document_scene(d: &mut Document, args: &RenderArgs) -> Result<Scene, String> {
    document_scene_report(d, args).map(|(scene, _)| scene)
}

/// [`document_scene`] and what render-time displacement did, for the run's description.
pub fn document_scene_report(d: &mut Document, args: &RenderArgs) -> Result<(Scene, DisplacementReport), String> {
    let (cam, lighting) = view_and_light(d, args)?;
    // The air the command line asks for, over the project's.
    d.scene.render.atmosphere = args.atmosphere.over(d.scene.render.atmosphere);
    // Motion blur: `--motion-blur` or the project's shutter, around the document's frame.
    let mut config = d.scene.render.clone();
    if let Some(s) = args.motion_blur {
        config.shutter = s;
    }
    let options = ExportOptions {
        lighting,
        ground: args.ground,
        aspect: args.width.max(1) as f32 / args.height.max(1) as f32,
        scene_camera: !args.no_camera,
        picture_height: args.height.max(1),
        shutter: config.shutter_interval(d.scene.anim.frame),
        ..ExportOptions::default()
    };
    let (builder, report) = export_builder_report(&d.scene, &mut d.eval, &cam, &options).map_err(|e| e.to_string())?;
    Ok((builder.build(), report))
}

/// The `displacement` part of a run's description; `null` when nothing asked for displacement.
pub fn displacement_json(report: &DisplacementReport) -> serde_json::Value {
    if *report == DisplacementReport::default() {
        return serde_json::Value::Null;
    }
    serde_json::json!({
        "objects": report.objects,
        "triangles": report.triangles,
        "cap_hit": report.cap_hit(),
        "capped": report.capped,
        "skipped": report.skipped,
    })
}

/// Render a range of frames of a document to numbered files.
fn run_frames(source: &str, out: &str, args: &RenderArgs, (first, last, step): (i32, i32, u32), d: &mut Document) -> Result<serde_json::Value, String> {
    let (viewport, lighting) = view_and_light(d, args)?;
    let lower = out.to_ascii_lowercase();
    let format = if lower.ends_with(".exr") { OutputFormat::Exr } else { OutputFormat::Png };
    let config = RenderConfig {
        camera: d.scene.render_camera().filter(|_| !args.no_camera),
        width: args.width,
        height: args.height,
        samples: args.samples,
        bounces: args.depth,
        lobe_bounces: args.lobe_bounces.map(|n| n.min(64)),
        clamp: args.clamp,
        frame_start: first,
        frame_end: last,
        frame_step: step,
        format,
        passes: args.passes.clone().unwrap_or_else(|| Pass::ALL.to_vec()),
        denoise: args.denoise != DenoiseMode::Off,
        exposure: args.exposure,
        exr_half: args.half,
        exr_parts: args.multi_part,
        view: args.view,
        config_view: args.config_view.clone().unwrap_or_default(),
        working_space: args.working_space.clone(),
        look: args.look.clone().unwrap_or_default(),
        colour_config: args.colour_config.clone().unwrap_or_default(),
        region: args.region.or(d.scene.render.region),
        output: out.to_string(),
        adaptive: args.adaptive,
        noise_threshold: args.noise_threshold,
        min_samples: args.min_samples,
        time_limit: args.time_limit.map_or(0.0, |t| t as f32),
        buckets: args.buckets.is_some(),
        bucket_size: args.buckets.unwrap_or(d.scene.render.bucket_size),
        bucket_order: args.bucket_order,
        shutter: args.motion_blur.unwrap_or(d.scene.render.shutter),
        toon: args.toon.over(d.scene.render.toon),
        contours: args.contours.over(d.scene.render.contours),
        post: args.post.over(d.scene.render.post),
        atmosphere: args.atmosphere.over(d.scene.render.atmosphere),
        ..d.scene.render.clone()
    };
    d.scene.render.atmosphere = config.atmosphere;
    let device = match args.device {
        Device::Auto => batch::Device::Auto,
        Device::Cpu => batch::Device::Cpu,
        Device::Gpu => batch::Device::Gpu,
    };
    let job = batch::Job { scene: d.scene.clone(), viewport, lighting, ground: args.ground, config, device, write: true };
    let t = Instant::now();
    let files = batch::run(&job, &AtomicBool::new(false), &batch::Progress::default(), &mut |f| eprintln!("frame {} done", f.frame))?;
    Ok(serde_json::json!({
        "source": source,
        "frames": files.len(),
        "files": files.iter().map(|f| f.display().to_string()).collect::<Vec<_>>(),
        "render_seconds": (t.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
    }))
}

/// What a render did, for the JSON line the command prints.
pub struct Report {
    pub film: Film,
    pub device: String,
    pub seconds: f64,
    /// The filtered image (mean radiance) and the seconds the filter took, when asked for.
    pub denoised: Option<(Vec<[f32; 3]>, f64)>,
    /// The time limit ended the render before its samples.
    pub time_limit_hit: bool,
    /// Adaptive sampling stopped every pixel before the samples ran out.
    pub converged: bool,
    /// Buckets finished and buckets in all, in a bucket render.
    pub buckets: Option<(usize, usize)>,
}

/// The GPU: one with ray-query hardware when asked for (and built for), else the usual one.
pub fn open_gpu(hardware_rays: bool) -> Option<GpuContext> {
    if hardware_rays {
        if let Some(ctx) = GpuContext::new_hardware() {
            return Some(ctx);
        }
        eprintln!(
            "note: hardware ray queries are not available (built with the hw-ray-query feature: {}); tracing in software",
            modelcraft_render::pathtrace_gpu::HARDWARE_RAYS_BUILT
        );
    }
    GpuContext::new()
}

/// The engine's settings for the arguments.
pub fn render_settings(args: &RenderArgs) -> RenderSettings {
    RenderSettings {
        width: args.width,
        height: args.height,
        integrator: IntegratorSettings {
            max_depth: args.depth,
            max_bounces_by_lobe: args.lobe_bounces,
            clamp_indirect: args.clamp,
            guiding: args.guiding,
            adaptive_splitting: args.splitting,
            restir: args.restir,
            toon: modelcraft_render::style::toon(&args.toon.over(ToonConfig::default())),
            ..IntegratorSettings::default()
        },
        seed: args.seed,
        adaptive: if args.adaptive { AdaptiveSampling::new(args.noise_threshold, args.min_samples) } else { AdaptiveSampling::OFF },
        ..RenderSettings::default()
    }
}

/// Render `scene` with the device the arguments ask for.
pub fn render(mut scene: Scene, args: &RenderArgs) -> Result<Report, String> {
    if args.wide_bvh && !scene.enable_wide_bvh() {
        eprintln!("note: this scene's tree does not fit the 8-wide form; using the binary tree");
    }
    let settings = render_settings(args);
    let gpu = match args.device {
        Device::Cpu => None,
        Device::Gpu => Some(open_gpu(args.hardware_rays).ok_or("no GPU adapter is available; use --device cpu")?),
        Device::Auto => open_gpu(args.hardware_rays).filter(|c| !c.caps.software),
    };
    let plan = Plan {
        samples: args.samples,
        time_limit: args.time_limit.and_then(modelcraft_render::pathtrace::sampling::time_limit),
        buckets: args.buckets.map(|size| (size, args.bucket_order)),
        single_pass: true,
        region: modelcraft_render::drive::region_tile(args.region, args.width, args.height),
    };
    let backend = gpu.as_ref().map(|c| c.caps.backend.clone()).unwrap_or_default();
    let options = GpuOptions { hardware_rays: args.hardware_rays };
    let done = drive(scene, settings, &plan, gpu.as_ref(), options, args.device == Device::Auto, &AtomicBool::new(false), None)?;
    if let Some(e) = &done.fallback {
        eprintln!("note: the GPU could not render this ({e}); using the CPU");
    }
    let device = match &done.gpu {
        Some(name) => format!("gpu: {name} ({backend}{})", if done.hardware_rays { ", ray queries" } else { "" }),
        None => format!("cpu: {} threads", std::thread::available_parallelism().map_or(1, usize::from)),
    };
    Ok(Report {
        device,
        seconds: done.seconds,
        denoised: None,
        time_limit_hit: done.time_limit_hit,
        converged: done.converged,
        buckets: done.buckets,
        film: done.film,
    })
}

/// Write the picture the arguments ask for: a PNG through their colour settings (view, look,
/// config) cut to the region, or an EXR in their working space with the region in place. Contour
/// lines are drawn into the picture in linear light, before the view (and written as the
/// `contour` layer of an EXR that asks for it).
pub fn write_output(out: &str, args: &RenderArgs, film: &Film, filtered: Option<&[[f32; 3]]>, attributes: Vec<(String, String)>) -> Result<(), String> {
    let colour = modelcraft_render::colour::Colour::of(&colour_config(args))?;
    let contours = args.contours.over(ContourConfig::default());
    let lines = modelcraft_render::style::coverage(film, &contours);
    if out.to_ascii_lowercase().ends_with(".exr") {
        let options = modelcraft_render::output::ExrOptions {
            half: args.half,
            multi_part: args.multi_part,
            attributes,
            space: colour.file.clone(),
            contour: lines,
            contour_color: contours.color,
        };
        modelcraft_render::output::write_exr(Path::new(out), film, filtered, args.passes.as_deref().unwrap_or(&Pass::ALL), args.region, &options)
    } else {
        let drawn = lines.map(|l| modelcraft_render::style::draw(film, filtered, &l, &contours));
        // Lens effects and the grade, in linear light before the view.
        let post = args.post.over(modelcraft_engine::scene::stage::PostConfig::default());
        let finished = modelcraft_render::output::finish(film, drawn.as_deref().or(filtered), &post);
        modelcraft_render::output::write_png_in(
            Path::new(out),
            film,
            finished.as_deref().or(drawn.as_deref()).or(filtered),
            args.exposure,
            &colour,
            args.region,
        )
    }
}

/// The whole command: load or build the scene, render, write the image, describe the run.
pub fn run(source: &str, out: &str, args: &RenderArgs, load: impl FnOnce(&str) -> Result<Document, String>) -> Result<serde_json::Value, String> {
    check_output(out)?;
    let t = Instant::now();
    if let Some(range) = args.frames {
        if source.starts_with("builtin:") {
            return Err("--frames needs a project or model file: the built-in scenes have no frames".into());
        }
        return run_frames(source, out, args, range, &mut load(source)?);
    }
    let (scene, displacement, args) = match source.strip_prefix("builtin:") {
        Some(name) => (builtin(name)?, DisplacementReport::default(), args.clone()),
        None => {
            let mut d = load(source)?;
            // The project's saved cel shading and contour lines, under the command line's options.
            let args = args.with_project_styles(&d.scene.render);
            let (scene, report) = document_scene_report(&mut d, &args)?;
            (scene, report, args)
        }
    };
    let build_seconds = t.elapsed().as_secs_f64();
    let triangles = scene.triangle_count();
    let mut described = finish(out, &args, render(scene, &args)?, triangles, build_seconds)?;
    if let Some(map) = described.as_object_mut() {
        map.insert("displacement".into(), displacement_json(&displacement));
    }
    Ok(described)
}

/// The picture formats the command writes.
pub fn check_output(out: &str) -> Result<(), String> {
    let lower = out.to_ascii_lowercase();
    if lower.ends_with(".png") || lower.ends_with(".exr") { Ok(()) } else { Err(format!("{out}: the output must be a .png or .exr file")) }
}

/// Filter the rendered film when asked to, write the picture and describe the run.
pub fn finish(out: &str, args: &RenderArgs, mut report: Report, triangles: usize, build_seconds: f64) -> Result<serde_json::Value, String> {
    let lower = out.to_ascii_lowercase();
    if args.denoise != DenoiseMode::Off {
        let t = Instant::now();
        let image = report.film.denoise(args.denoise).map_err(|e| e.to_string())?;
        report.denoised = Some((image, t.elapsed().as_secs_f64()));
    }
    let filtered = report.denoised.as_ref().map(|(image, _)| image.as_slice());
    let attributes = if lower.ends_with(".exr") {
        vec![("renderSeconds".into(), format!("{:.3}", report.seconds)), ("renderDevice".into(), report.device.clone())]
    } else {
        Vec::new()
    };
    write_output(out, args, &report.film, filtered, attributes)?;
    let contours = args.contours.over(ContourConfig::default());
    let pixels = f64::from(report.film.width) * f64::from(report.film.height);
    Ok(serde_json::json!({
        "output": out,
        "device": report.device,
        "width": report.film.width,
        "height": report.film.height,
        "samples": report.film.samples,
        "triangles": triangles,
        "scene_seconds": (build_seconds * 1000.0).round() / 1000.0,
        "render_seconds": (report.seconds * 1000.0).round() / 1000.0,
        "denoise": format!("{:?}", args.denoise).to_lowercase(),
        "toon": args.toon.over(ToonConfig::default()).enabled,
        "contours": contours.enabled,
        "denoise_seconds": report.denoised.as_ref().map(|(_, s)| (s * 1000.0).round() / 1000.0),
        "million_samples_per_second": (report.film.total_samples() as f64 / report.seconds.max(1e-9) / 1e6 * 100.0).round() / 100.0,
        "mean_samples_per_pixel": (report.film.total_samples() as f64 / pixels.max(1.0) * 100.0).round() / 100.0,
        "adaptive": args.adaptive.then(|| serde_json::json!({ "noise_threshold": args.noise_threshold, "min_samples": args.min_samples, "converged": report.converged })),
        "time_limit": args.time_limit,
        "time_limit_hit": report.time_limit_hit,
        "buckets": args.buckets.map(|size| serde_json::json!({
            "size": size,
            "order": args.bucket_order.id(),
            "done": report.buckets.map_or(0, |b| b.0),
            "total": report.buckets.map_or(0, |b| b.1),
        })),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_engine::Command;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_the_style_options_over_a_projects_own() {
        let a = parse(&args(&["--toon", "4", "--toon-rim", "0.5", "--contours", "--contour-color", "1,0,0", "--samples", "2"])).unwrap();
        assert_eq!((a.toon.on, a.toon.bands, a.toon.rim, a.contours.on, a.contours.width), (Some(true), Some(4), Some(0.5), Some(true), None));
        assert_eq!(a.contours.color, Some([1.0, 0.0, 0.0]));
        assert_eq!(a.samples, 2, "a flag alone does not swallow the next option");
        let t = a.toon.over(ToonConfig::default());
        assert!(t.enabled && t.bands == 4 && t.rim == 0.5 && t.shadow == ToonConfig::default().shadow);
        assert_eq!(render_settings(&a).integrator.toon.map(|t| t.bands), Some(4));
        assert_eq!(render_settings(&RenderArgs::default()).integrator.toon, None, "physically based unless asked");
        // A project's saved styles apply unless the command line changes them.
        let project = RenderConfig {
            toon: ToonConfig { enabled: true, bands: 3, ..ToonConfig::default() },
            contours: ContourConfig { enabled: true, width: 2.0, ..ContourConfig::default() },
            ..RenderConfig::default()
        };
        let kept = RenderArgs::default().with_project_styles(&project);
        assert_eq!(render_settings(&kept).integrator.toon.map(|t| t.bands), Some(3));
        assert_eq!(kept.contours.over(ContourConfig::default()).width, 2.0);
        let off = parse(&args(&["--no-toon", "--no-contours"])).unwrap().with_project_styles(&project);
        assert_eq!(render_settings(&off).integrator.toon, None);
        assert!(!off.contours.over(ContourConfig::default()).enabled);
        // Clamped, and nonsense refused.
        assert_eq!(parse(&args(&["--toon", "99"])).unwrap().toon.over(ToonConfig::default()).bands, 16);
        assert_eq!(parse(&args(&["--contours", "500"])).unwrap().contours.over(ContourConfig::default()).width, 16.0);
        for bad in [&["--toon", "many"][..], &["--toon", "2", "--no-toon"], &["--contours", "NaN"], &["--contour-color", "red"], &["--toon-rim", "inf"]] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(parse_passes(&args(&["--passes", "contour"])).unwrap(), Some(vec![Pass::Contour]));
    }

    #[test]
    fn a_toon_render_with_contours_writes_lined_pictures() {
        let dir = std::env::temp_dir().join(format!("mc-cli-toon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = parse(&args(&["--width", "48", "--height", "32", "--samples", "2", "--device", "cpu", "--toon", "--contours", "2"])).unwrap();
        let png = dir.join("t.png").display().to_string();
        let json = run("builtin:materials", &png, &a, |_| Err("no files".into())).unwrap();
        assert_eq!((json["toon"].as_bool(), json["contours"].as_bool()), (Some(true), Some(true)));
        let exr = dir.join("t.exr").display().to_string();
        run("builtin:materials", &exr, &RenderArgs { passes: Some(vec![Pass::Contour]), ..a }, |_| Err("no files".into())).unwrap();
        let part = craft_exr::decode::decode_part(&std::fs::read(&exr).unwrap(), 0, &|_| true, &craft_exr::decode::Limits::default()).unwrap();
        let lines = part.channels.iter().find(|c| c.name == "contour.A").unwrap().samples.to_f32();
        assert!(lines.iter().any(|v| *v > 0.9));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_options_and_rejects_bad_ones() {
        let a =
            parse(&args(&["--width", "64", "--height", "48", "--samples", "0", "--device", "cpu", "--sky", "0.5", "--no-ground", "--yaw", "30", "--ortho"]))
                .unwrap();
        assert_eq!(
            (a.width, a.height, a.samples, a.device, a.sky, a.ground, a.yaw, a.ortho),
            (64, 48, 1, Device::Cpu, Some([0.5; 3]), false, Some(30.0), true)
        );
        assert_eq!(parse(&[]).unwrap(), RenderArgs::default());
        let kinds = parse(&args(&["--diffuse-bounces", "2", "--transmission-bounces", "0"])).unwrap();
        assert_eq!(kinds.lobe_bounces, [2, RenderArgs::default().lobe_bounces[1], 0]);
        assert!(parse(&args(&["--glossy-bounces", "-1"])).is_err());
        assert!(parse(&args(&["--half"])).unwrap().half && !RenderArgs::default().half);
        assert!(parse(&args(&["--multipart"])).unwrap().multi_part && !RenderArgs::default().multi_part);
        assert_eq!(parse(&args(&["--view", "film"])).unwrap().view, ViewTransform::FilmCurve);
        assert!(parse(&args(&["--view", "sepia"])).is_err());
        assert_eq!(parse(&args(&["--clamp", "8"])).unwrap().clamp, 8.0);
        assert!(parse(&args(&["--clamp", "-1"])).is_err() && parse(&args(&["--clamp", "NaN"])).is_err());
        assert!(parse(&args(&["--width", "wide"])).is_err());
        assert!(parse(&args(&["--device", "abacus"])).is_err());
        assert!(parse(&args(&["--sky", "1,2"])).is_err());
        let lit = parse(&args(&["--sun", "35,120", "--env", "sky.hdr", "--env-rotation", "90"])).unwrap();
        assert_eq!((lit.sun, lit.env.as_deref(), lit.env_rotation), (Some([35.0, 120.0]), Some("sky.hdr"), 90.0));
        assert!(parse(&args(&["--sun", "high"])).is_err());
        assert!(load_panorama("/nonexistent/sky.hdr").is_err());
        assert!(builtin("teapot").is_err());
    }

    #[test]
    fn region_and_colour_options_render_only_the_region_and_label_the_exr() {
        assert_eq!(parse(&args(&["--region", "0.25,0,0.75,0.5"])).unwrap().region, Some([0.25, 0.0, 0.75, 0.5]));
        for bad in ["0.5,0.5,0.4,0.9", "0,0,1", "a,b,c,d", "-0.1,0,1,1", "0,0,1.5,1", "NaN,0,1,1"] {
            assert!(parse(&args(&["--region", bad])).is_err(), "{bad}");
        }
        let views = parse(&args(&["--view", "aces", "--working-space", "acescg", "--look", "a.cube"])).unwrap();
        assert_eq!(
            (views.view, views.working_space.as_str(), views.look.as_deref(), views.config_view),
            (ViewTransform::AcesStyle, "acescg", Some("a.cube"), None)
        );
        assert!(parse(&args(&["--view", "Warm"])).is_err(), "a config view needs a config");
        assert_eq!(parse(&args(&["--view", "Warm", "--colour-config", "c.toml"])).unwrap().config_view.as_deref(), Some("Warm"));
        let dir = std::env::temp_dir().join(format!("modelcraft-region-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = RenderArgs {
            width: 32,
            height: 24,
            samples: 2,
            device: Device::Cpu,
            region: Some([0.5, 0.5, 1.0, 1.0]),
            working_space: "acescg".into(),
            ..RenderArgs::default()
        };
        let report = render(builtin("cornell").unwrap(), &small).unwrap();
        assert_eq!(report.film.total_samples(), 2 * 16 * 12, "only the region's pixels were rendered");
        let exr = dir.join("r.exr");
        run("builtin:cornell", exr.to_str().unwrap(), &small, |_| Err("no files".into())).unwrap();
        let bytes = std::fs::read(&exr).unwrap();
        let info = craft_exr::decode::parts(&bytes, &craft_exr::decode::Limits::default()).unwrap();
        assert_eq!((info[0].data_window.x, info[0].data_window.y, info[0].data_window.width, info[0].display_window.width), (16, 12, 16, 32));
        assert_eq!(info[0].text("workingSpace"), Some("acescg"));
        let png = dir.join("r.png");
        run("builtin:cornell", png.to_str().unwrap(), &RenderArgs { view: ViewTransform::DisplayP3, ..small.clone() }, |_| Err("no files".into())).unwrap();
        assert!(std::fs::metadata(&png).unwrap().len() > 0);
        // A look file that is not there is an error, not a crash.
        let missing = RenderArgs { look: Some(dir.join("none.cube").display().to_string()), ..small };
        assert!(run("builtin:cornell", png.to_str().unwrap(), &missing, |_| Err("no files".into())).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_the_denoise_option_and_writes_the_filtered_picture() {
        let one = |l: &[&str]| parse(&args(l)).unwrap().denoise;
        assert_eq!(
            (one(&[]), one(&["--denoise"]), one(&["--denoise", "svgf"]), one(&["--denoise", "--seed", "3"])),
            (DenoiseMode::Off, DenoiseMode::Nfor, DenoiseMode::Svgf, DenoiseMode::Nfor)
        );
        assert!(parse(&args(&["--denoise", "blur"])).is_err());
        let dir = std::env::temp_dir().join(format!("modelcraft-denoise-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = RenderArgs { width: 32, height: 24, samples: 4, device: Device::Cpu, denoise: DenoiseMode::Nfor, ..RenderArgs::default() };
        let exr = dir.join("c.exr");
        let report = run("builtin:cornell", exr.to_str().unwrap(), &small, |_| Err("no files".into())).unwrap();
        assert_eq!(report["denoise"], "nfor");
        assert!(report["denoise_seconds"].as_f64().is_some());
        assert!(std::fs::metadata(&exr).unwrap().len() > 0);
        let png = dir.join("c.png");
        run("builtin:cornell", png.to_str().unwrap(), &small, |_| Err("no files".into())).unwrap();
        assert!(std::fs::metadata(&png).unwrap().len() > 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn lens_options_change_the_saved_picture() {
        let dir = std::env::temp_dir().join(format!("modelcraft-lens-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plain = RenderArgs { width: 32, height: 24, samples: 2, device: Device::Cpu, ..RenderArgs::default() };
        let lens =
            parse(&args(&["--width", "32", "--height", "24", "--samples", "2", "--device", "cpu", "--bloom", "0.3", "--vignette", "1", "--saturation", "0"]))
                .unwrap();
        assert_eq!(lens.post.bloom, Some(0.3));
        let read = |name: &str, a: &RenderArgs| {
            let out = dir.join(name);
            run("builtin:cornell", out.to_str().unwrap(), a, |_| Err("no files".into())).unwrap();
            std::fs::read(&out).unwrap()
        };
        assert_ne!(read("plain.png", &plain), read("lens.png", &lens), "the lens changes the picture");
        assert_eq!(read("plain.png", &plain), read("again.png", &plain), "and only the lens: the same render twice is the same");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_frame_ranges_and_passes() {
        let f = |l: &[&str]| parse(&args(l)).map(|a| a.frames);
        assert_eq!(f(&["--frames", "1-24"]), Ok(Some((1, 24, 1))));
        assert_eq!(f(&["--frames", "0-100:5"]), Ok(Some((0, 100, 5))));
        assert_eq!(f(&["--frames", "-10--2"]), Ok(Some((-10, -2, 1))));
        assert_eq!(f(&[]), Ok(None));
        for bad in ["5", "9-3", "1-3:0", "a-b", "1-3:x", ""] {
            assert!(f(&["--frames", bad]).is_err(), "{bad:?}");
        }
        let p = |l: &[&str]| parse(&args(l)).map(|a| a.passes);
        assert_eq!(p(&["--passes", "depth,albedo"]), Ok(Some(vec![Pass::Depth, Pass::Albedo])));
        assert_eq!(p(&["--passes", "none"]), Ok(Some(vec![])));
        assert_eq!(p(&["--passes", "light_groups,emission"]), Ok(Some(vec![Pass::LightGroups, Pass::Emission])));
        assert_eq!(p(&[]), Ok(None));
        assert!(p(&["--passes", "depth,shine"]).is_err());
    }

    #[test]
    fn renders_through_a_camera_object_lit_by_a_light_object_and_a_range_of_frames() {
        use modelcraft_engine::StageCommand;
        use modelcraft_engine::scene::ObjectKind;
        use modelcraft_engine::scene::stage::{CameraData, LightData, LightKind};
        let dir = std::env::temp_dir().join(format!("modelcraft-frames-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scene = |_: &str| {
            let mut d = Document::new();
            let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).map_err(|e| e.to_string())?.created[0];
            let lamp = d
                .execute(Command::Stage(StageCommand::AddLight { kind: "point".into(), name: None, parent: None, transform: None }))
                .map_err(|e| e.to_string())?
                .created[0];
            d.execute(Command::Stage(StageCommand::SetLight { id: lamp, light: LightData { intensity: 60.0, ..LightData::of(LightKind::Point) } }))
                .map_err(|e| e.to_string())?;
            let cam = d
                .execute(Command::Stage(StageCommand::AddCamera { name: Some("Shot".into()), parent: None, transform: None }))
                .map_err(|e| e.to_string())?
                .created[0];
            d.execute(Command::Stage(StageCommand::SetCamera { id: cam, camera: CameraData { focal_length: 35.0, ..CameraData::default() } }))
                .map_err(|e| e.to_string())?;
            // The cube turns over the frames.
            for (frame, y) in [(0.0, 0.0), (10.0, 45.0)] {
                d.execute(Command::Anim(modelcraft_engine::anim::AnimCommand::SetKey {
                    id: cube,
                    path: "rotate.y".into(),
                    frame: Some(frame),
                    value: Some(y),
                }))
                .map_err(|e| e.to_string())?;
            }
            assert!(matches!(d.scene.get(lamp).map(|o| &o.kind), Some(ObjectKind::Light { .. })));
            Ok(d)
        };
        let small = RenderArgs {
            width: 32,
            height: 24,
            samples: 4,
            device: Device::Cpu,
            camera: Some("Shot".into()),
            frames: Some((0, 10, 10)),
            ..RenderArgs::default()
        };
        let out = dir.join("shot_####.png");
        let report = run("scene", out.to_str().unwrap(), &small, scene).unwrap();
        assert_eq!(report["frames"], 2);
        for name in ["shot_0000.png", "shot_0010.png"] {
            let image = craft_image_codecs::decode(&std::fs::read(dir.join(name)).unwrap()).unwrap();
            assert_eq!((image.width(), image.height()), (32, 24), "{name}");
        }
        // A camera that does not exist, a built-in scene and a range with nothing to write are errors.
        assert!(run("scene", out.to_str().unwrap(), &RenderArgs { camera: Some("Nobody".into()), ..small.clone() }, scene).is_err());
        assert!(run("builtin:cornell", out.to_str().unwrap(), &small, |_| Err("not used".into())).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A light group set by command reaches an EXR as a layer of its own, and light linking set by
    /// command keeps the light off the object.
    #[test]
    fn light_groups_and_links_set_by_command_reach_the_exr() {
        use modelcraft_engine::StageCommand;
        let dir = std::env::temp_dir().join(format!("modelcraft-light-groups-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scene = |exclude: bool| {
            move |_: &str| -> Result<Document, String> {
                let mut d = Document::new();
                let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).map_err(|e| e.to_string())?.created[0];
                let lamp = d
                    .execute(Command::Stage(StageCommand::AddLight { kind: "point".into(), name: None, parent: None, transform: None }))
                    .map_err(|e| e.to_string())?
                    .created[0];
                d.execute(Command::Stage(StageCommand::SetLightGroup { id: lamp, group: "key".into() })).map_err(|e| e.to_string())?;
                if exclude {
                    let cmd: Command =
                        serde_json::from_str(&format!(r#"{{"cmd":"stage","op":"link_light","id":{},"mode":"exclude","objects":[{}]}}"#, lamp.0, cube.0))
                            .map_err(|e| e.to_string())?;
                    d.execute(cmd).map_err(|e| e.to_string())?;
                }
                Ok(d)
            }
        };
        let small = RenderArgs { width: 24, height: 16, samples: 4, device: Device::Cpu, passes: Some(vec![Pass::LightGroups]), ..RenderArgs::default() };
        let key = |exclude: bool| {
            let out = dir.join(format!("groups-{exclude}.exr"));
            run("scene", out.to_str().unwrap(), &small, scene(exclude)).unwrap();
            let bytes = std::fs::read(&out).unwrap();
            let part = craft_exr::decode::decode_part(&bytes, 0, &|_| true, &craft_exr::decode::Limits::default()).unwrap();
            let mut names: Vec<String> = part.channels.iter().map(|c| c.name.clone()).collect();
            names.sort();
            assert_eq!(names, ["A", "B", "G", "R", "light_key.B", "light_key.G", "light_key.R"]);
            part.channels.iter().find(|c| c.name == "light_key.G").unwrap().samples.to_f32().iter().map(|v| f64::from(*v)).sum::<f64>()
        };
        assert!(key(false) > 0.0, "the lamp lights the cube and the ground");
        assert!(key(true) < key(false), "kept off the cube, the lamp adds less");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_the_bvh_option_and_renders_the_same_picture_either_way() {
        assert!(!parse(&args(&[])).unwrap().wide_bvh && parse(&args(&["--bvh", "wide"])).unwrap().wide_bvh);
        assert!(parse(&args(&["--bvh", "quad"])).is_err());
        let small = RenderArgs { width: 24, height: 18, samples: 4, device: Device::Cpu, ..RenderArgs::default() };
        let plain = render(builtin("showcase").unwrap(), &small).unwrap().film;
        let wide = render(builtin("showcase").unwrap(), &RenderArgs { wide_bvh: true, ..small }).unwrap().film;
        assert_eq!(plain.sum, wide.sum);
    }

    #[test]
    fn parses_the_sampling_options_and_reports_what_they_did() {
        let a = parse(&args(&["--noise-threshold", "0.05", "--min-samples", "4", "--time-limit", "30", "--buckets", "32", "--bucket-order", "rows"])).unwrap();
        assert!(a.adaptive, "a threshold turns adaptive sampling on");
        assert_eq!((a.noise_threshold, a.min_samples, a.time_limit, a.buckets, a.bucket_order), (0.05, 4, Some(30.0), Some(32), BucketOrder::Rows));
        let d = parse(&[]).unwrap();
        assert!(!d.adaptive && d.time_limit.is_none() && d.buckets.is_none());
        assert!(parse(&args(&["--adaptive"])).unwrap().adaptive);
        for bad in [
            &["--noise-threshold", "0"][..],
            &["--noise-threshold", "NaN"],
            &["--noise-threshold", "2"],
            &["--min-samples", "0"],
            &["--time-limit", "0"],
            &["--time-limit", "-1"],
            &["--time-limit", "inf"],
            &["--buckets", "8"],
            &["--buckets", "5000"],
            &["--bucket-order", "zigzag"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(parse(&args(&["--time-limit", "1e300"])).unwrap().time_limit, Some(modelcraft_render::pathtrace::sampling::MAX_TIME_LIMIT));
        let dir = std::env::temp_dir().join(format!("modelcraft-sampling-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = RenderArgs { width: 32, height: 24, samples: 64, device: Device::Cpu, ..RenderArgs::default() };
        let out = dir.join("s.png");
        let go = |a: &RenderArgs| run("builtin:cornell", out.to_str().unwrap(), a, |_| Err("no files".into())).unwrap();
        // Adaptive: fewer samples than the cap on average, and the report says so.
        let adaptive = go(&RenderArgs { adaptive: true, noise_threshold: 0.2, min_samples: 4, ..small.clone() });
        assert_eq!(adaptive["samples"], 64);
        let mean = adaptive["mean_samples_per_pixel"].as_f64().unwrap();
        assert!((4.0..64.0).contains(&mean), "{mean}");
        assert_eq!(adaptive["adaptive"]["min_samples"], 4);
        assert!(adaptive["time_limit"].is_null() && adaptive["time_limit_hit"] == false && adaptive["buckets"].is_null());
        // A time limit that is reached at once: the render stops after its first pass.
        let limited = go(&RenderArgs { samples: 1 << 20, time_limit: Some(1e-6), ..small.clone() });
        assert_eq!((limited["time_limit_hit"].as_bool(), limited["samples"].as_u64()), (Some(true), Some(1)));
        // Buckets: the same picture as without them, bucket by bucket.
        let tiled = go(&RenderArgs { samples: 4, buckets: Some(16), ..small.clone() });
        assert_eq!(
            (tiled["buckets"]["done"].as_u64(), tiled["buckets"]["total"].as_u64(), tiled["buckets"]["order"].as_str()),
            (Some(4), Some(4), Some("spiral"))
        );
        let plain = render(builtin("cornell").unwrap(), &RenderArgs { samples: 4, ..small.clone() }).unwrap().film;
        let bucketed = render(builtin("cornell").unwrap(), &RenderArgs { samples: 4, buckets: Some(16), ..small.clone() }).unwrap().film;
        assert_eq!(plain, bucketed);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parses_the_resampling_options() {
        let a = parse(&args(&["--restir", "unbiased", "--restir-candidates", "100", "--restir-neighbors", "2"])).unwrap();
        assert_eq!((a.restir.mode, a.restir.candidates, a.restir.neighbors), (RestirMode::Unbiased, modelcraft_render::pathtrace::restir::MAX_CANDIDATES, 2));
        assert_eq!(parse(&args(&["--restir", "viewport"])).unwrap().restir.mode, RestirMode::Viewport);
        assert_eq!(parse(&[]).unwrap().restir.mode, RestirMode::Off);
        assert!(parse(&args(&["--restir", "always"])).is_err() && parse(&args(&["--restir-candidates", "many"])).is_err());
        // A render with it on produces a lit picture and says so.
        let dir = std::env::temp_dir().join(format!("modelcraft-restir-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = RenderArgs { width: 32, height: 24, samples: 4, device: Device::Cpu, restir: a.restir, ..RenderArgs::default() };
        let report = run("builtin:night-street", dir.join("n.png").to_str().unwrap(), &small, |_| Err("no files".into())).unwrap();
        assert_eq!(report["samples"], 4);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn renders_a_document_and_a_builtin_scene_to_png() {
        let dir = std::env::temp_dir().join(format!("modelcraft-render-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = RenderArgs { width: 40, height: 30, samples: 8, device: Device::Cpu, ..RenderArgs::default() };
        let out = dir.join("cube.png");
        let report = run("scene", out.to_str().unwrap(), &small, |_| {
            let mut d = Document::new();
            d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).map_err(|e| e.to_string())?;
            Ok(d)
        })
        .unwrap();
        assert_eq!(report["triangles"], 16);
        assert_eq!(report["samples"], 8);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let image = craft_image_codecs::decode(&bytes).unwrap();
        assert_eq!((image.width(), image.height()), (40, 30));

        let out = dir.join("cornell.png");
        let report = run("builtin:cornell", out.to_str().unwrap(), &small, |_| Err("not used".into())).unwrap();
        assert!(report["device"].as_str().unwrap().starts_with("cpu"));
        assert!(out.exists());
        // Daylight, and a panorama written here in the Radiance format (flat pixels, no run-length coding).
        let cube = |_: &str| {
            let mut d = Document::new();
            d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).map_err(|e| e.to_string())?;
            Ok(d)
        };
        let out = dir.join("day.png");
        run("scene", out.to_str().unwrap(), &RenderArgs { sun: Some([40.0, 30.0]), ..small.clone() }, cube).unwrap();
        let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 4 +X 8\n".to_vec();
        for _ in 0..32 {
            hdr.extend_from_slice(&[128, 128, 128, 129]);
        }
        let pano = dir.join("flat.hdr");
        std::fs::write(&pano, hdr).unwrap();
        let image = load_panorama(pano.to_str().unwrap()).unwrap();
        assert_eq!((image.width(), image.height()), (8, 4));
        assert!((image.get(0, 0, false)[0] - 1.0).abs() < 0.02, "RGBE (128, 129) is 1.0");
        let out = dir.join("pano.png");
        run("scene", out.to_str().unwrap(), &RenderArgs { env: Some(pano.display().to_string()), ..small.clone() }, cube).unwrap();
        std::fs::write(&pano, b"not a picture").unwrap();
        assert!(run("scene", out.to_str().unwrap(), &RenderArgs { env: Some(pano.display().to_string()), ..small.clone() }, cube).is_err());
        // EXR: linear radiance plus the feature images, read back through craft-exr.
        let out = dir.join("cornell.exr");
        run("builtin:cornell", out.to_str().unwrap(), &small, |_| Err("not used".into())).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let part = craft_exr::decode::decode_part(&bytes, 0, &|_| true, &craft_exr::decode::Limits::none()).unwrap();
        for name in ["R", "G", "B", "A", "albedo.R", "N.X", "Z", "motion.X", "variance", "object_id"] {
            assert_eq!(part.channel(name).map(|c| c.samples.len()), Some(40 * 30), "{name}");
        }
        // The back wall's normal faces the camera (+z) and its depth is the room's.
        let centre = 8 * 40 + 20;
        assert!(part.channel("N.Z").unwrap().samples.get_f32(centre) > 0.9);
        assert!((part.channel("Z").unwrap().samples.get_f32(centre) - 5.6).abs() < 0.3);
        assert!(run("builtin:cornell", "out.jpg", &small, |_| Err("not used".into())).is_err());
        assert!(run("missing.glb", out.to_str().unwrap(), &small, |p| Err(format!("{p}: no such file"))).is_err());
        // An impossible size is an error, not a crash.
        assert!(run("builtin:cornell", out.to_str().unwrap(), &RenderArgs { width: 0, ..small.clone() }, |_| Err("not used".into())).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn motion_blur_is_parsed_checked_and_reaches_the_export() {
        assert_eq!(parse(&args(&[])).unwrap().motion_blur, None);
        assert_eq!(parse(&args(&["--motion-blur", "0.5"])).unwrap().motion_blur, Some(0.5));
        for bad in ["-1", "2", "nan", "x"] {
            assert!(parse(&args(&["--motion-blur", bad])).is_err(), "{bad}");
        }
        // A cube sliding along x: with a shutter the exported scene moves, without one it does not.
        let mut d = Document::new();
        let cube = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
        d.scene.set_key(cube, "translate.x", 0.0, Some(0.0)).unwrap();
        d.scene.set_key(cube, "translate.x", 10.0, Some(10.0)).unwrap();
        d.scene.set_frame(5.0);
        let small = RenderArgs { width: 32, height: 24, samples: 2, device: Device::Cpu, ..RenderArgs::default() };
        assert!(document_scene(&mut d, &small).unwrap().motion.is_none());
        assert!(document_scene(&mut d, &RenderArgs { motion_blur: Some(0.5), ..small.clone() }).unwrap().motion.is_some());
        assert!(document_scene(&mut d, &RenderArgs { motion_blur: Some(0.0), ..small }).unwrap().motion.is_none());
    }
}
