//! What a render writes and what the picture viewer keeps.
//!
//! - [`write_picture`] saves a film as an 8-bit sRGB PNG or a 32-bit float EXR with the chosen
//!   [`Pass`]es as layers, cut to the project's region.
//! - [`numbered`] names the files of a frame queue.
//! - [`History`] keeps the pictures of past renders, bounded by memory, for the picture viewer;
//!   [`Histogram`] and [`difference`] describe and compare them.
//!
//! Everything here is plain data: no window and no GPU.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use craft_render_core::Film;
use modelcraft_scene::stage::{OutputFormat, Pass, RenderConfig, ViewTransform};

use crate::colour::{Colour, FileSpace};

/// The part of a `width × height` picture a region (fractions: left, top, right, bottom) keeps, as
/// `(x, y, width, height)` in pixels; the whole picture without a region, and always at least one
/// pixel.
pub fn crop_rect(width: u32, height: u32, region: Option<[f32; 4]>) -> (u32, u32, u32, u32) {
    let Some(r) = region.filter(|r| r.iter().all(|v| v.is_finite())) else { return (0, 0, width, height) };
    let x0 = ((r[0].clamp(0.0, 1.0) * width as f32).floor() as u32).min(width.saturating_sub(1));
    let y0 = ((r[1].clamp(0.0, 1.0) * height as f32).floor() as u32).min(height.saturating_sub(1));
    let x1 = ((r[2].clamp(0.0, 1.0) * width as f32).ceil() as u32).clamp(x0 + 1, width.max(1));
    let y1 = ((r[3].clamp(0.0, 1.0) * height as f32).ceil() as u32).clamp(y0 + 1, height.max(1));
    (x0, y0, x1 - x0, y1 - y0)
}

fn crop_plane<T: Copy>(src: &[T], width: u32, rect: (u32, u32, u32, u32)) -> Vec<T> {
    let (x, y, w, h) = rect;
    let mut out = Vec::with_capacity(w as usize * h as usize);
    for row in y..y + h {
        let start = row as usize * width as usize + x as usize;
        if let Some(line) = src.get(start..start + w as usize) {
            out.extend_from_slice(line);
        }
    }
    out
}

/// The film as 8-bit sRGB (opaque RGBA), or the filtered image when there is one, scaled by
/// `2^exposure` and turned into colours by `view`.
pub fn display_pixels(film: &Film, filtered: Option<&[[f32; 3]]>, exposure: f32, view: ViewTransform) -> Vec<u8> {
    match filtered {
        Some(image) => image_to_display(image, exposure, view),
        None => image_to_display(&film.mean(), exposure, view),
    }
}

/// [`display_pixels`] through a project's colour settings (its view, config view and looks).
pub fn display_pixels_in(film: &Film, filtered: Option<&[[f32; 3]]>, exposure: f32, colour: &Colour) -> Vec<u8> {
    match filtered {
        Some(image) => colour.display(image, exposure),
        None => colour.display(&film.mean(), exposure),
    }
}

/// Linear light to 8-bit display colours through a built-in view transform.
pub fn image_to_display(image: &[[f32; 3]], exposure: f32, view: ViewTransform) -> Vec<u8> {
    Colour::builtin(view).display(image, exposure)
}

/// The film curve: Narkowicz's rational fit of the ACES reference rendering and display
/// transform for sRGB ("ACES Filmic Tone Mapping Curve", 2016), with his 0.6 pre-scale so mid
/// grey lands where the full transform puts it. Rises from 0 and reaches white near twelve times
/// white (the fit tends to about 1.03 and is held at 1); not a number is black.
pub fn film_curve(x: f32) -> f32 {
    if !x.is_finite() {
        return if x == f32::INFINITY { 1.0 } else { 0.0 };
    }
    let x = (x * 0.6).max(0.0);
    let (a, b, c, d, e) = (2.51, 0.03, 2.43, 0.59, 0.14);
    ((x * (a * x + b)) / (x * (c * x + d) + e)).clamp(0.0, 1.0)
}

/// The picture (the filtered one when given, else the film's mean) with the lens effects and the
/// grade of `post`, or `None` when `post` changes nothing.
pub fn finish(film: &Film, filtered: Option<&[[f32; 3]]>, post: &modelcraft_scene::stage::PostConfig) -> Option<Vec<[f32; 3]>> {
    if post.is_identity() {
        return None;
    }
    match filtered {
        Some(image) => crate::lens::apply(image, film.width, film.height, post),
        None => crate::lens::apply(&film.mean(), film.width, film.height, post),
    }
}

/// Save a PNG: the picture (or the filtered one) cut to `region`.
pub fn write_png(path: &Path, film: &Film, filtered: Option<&[[f32; 3]]>, exposure: f32, view: ViewTransform, region: Option<[f32; 4]>) -> Result<(), String> {
    write_png_in(path, film, filtered, exposure, &Colour::builtin(view), region)
}

/// [`write_png`] through a project's colour settings.
pub fn write_png_in(path: &Path, film: &Film, filtered: Option<&[[f32; 3]]>, exposure: f32, colour: &Colour, region: Option<[f32; 4]>) -> Result<(), String> {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let rect = crop_rect(film.width, film.height, region);
    let pixels = display_pixels_in(film, filtered, exposure, colour);
    let rgba: Vec<[u8; 4]> = pixels.as_chunks::<4>().0.to_vec();
    let cut: Vec<u8> = crop_plane(&rgba, film.width, rect).into_iter().flatten().collect();
    let image = Image::from_raw(rect.2, rect.3, ChannelLayout::Rgba, SampleType::U8, cut).map_err(|e| e.to_string())?;
    let bytes = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Largest finite half float.
const HALF_MAX: f32 = 65_504.0;

/// How an EXR is laid out and what it says about the render.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExrOptions {
    /// Colour layers as 16-bit floats (depth stays 32-bit).
    pub half: bool,
    /// One part per layer (picture, albedo, normal, depth, motion, variance, and the diffuse,
    /// specular and emission light passes) instead of one part holding every channel by its
    /// layer name.
    pub multi_part: bool,
    /// Text attributes written into every part besides the software name and sample count, such
    /// as the render time and the device.
    pub attributes: Vec<(String, String)>,
    /// The working space the colour layers are written in (its chromaticities label the file);
    /// linear Rec. 709, the light as traced, by default.
    pub space: FileSpace,
    /// Contour lines: how much of each film pixel a line covers ([`crate::style::coverage`]).
    /// They are drawn into the picture in `contour_color`, and written as the `contour` layer
    /// when the passes ask for [`Pass::Contour`].
    pub contour: Option<Vec<f32>>,
    pub contour_color: [f32; 3],
}

/// Save an OpenEXR of float channels: `R G B A` (linear radiance, neither exposed nor tone mapped,
/// and the share of samples not covered by a holdout object), then each pass in the customary
/// layer names (`albedo.R/G/B`, `N.X/Y/Z`, `Z`, `motion.X/Y`, `variance`, `object_id`); a filtered
/// picture is `R G B A` and the original `noisy.R/G/B`. With [`ExrOptions::multi_part`] each layer
/// is a part of its own (`rgba`, `noisy`, `albedo`, `normal`, `depth`, `motion`, `variance`,
/// `object_id` with the channel `id`) with plain channel names. With [`ExrOptions::half`] every
/// channel but depth and the object ID is a 16-bit float (held to the half range, so nothing
/// becomes infinite). Every part names the renderer, the sample count, the working space and the
/// caller's attributes, and the file carries the chromaticities of [`ExrOptions::space`], the
/// colour layers converted into it. [`Pass::LightGroups`] adds a layer `light_<group>` per light
/// group of the film (`light_<group>.R/G/B`, or a part of that name), in the working space too.
/// With a region, the display window is the whole picture and the data window the region's
/// pixels, where they lie in it.
pub fn write_exr(
    path: &Path,
    film: &Film,
    filtered: Option<&[[f32; 3]]>,
    passes: &[Pass],
    region: Option<[f32; 4]>,
    options: &ExrOptions,
) -> Result<(), String> {
    let bytes = exr_bytes(film, filtered, passes, region, options)?;
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// One layer of an EXR: its part name, and its channels with their values over the whole film.
struct Layer {
    part: String,
    /// Stored as 32-bit floats even in a half file (depth, object IDs).
    depth: bool,
    channels: Vec<(String, Vec<f32>)>,
}

/// The bytes [`write_exr`] writes.
pub fn exr_bytes(film: &Film, filtered: Option<&[[f32; 3]]>, passes: &[Pass], region: Option<[f32; 4]>, options: &ExrOptions) -> Result<Vec<u8>, String> {
    use craft_exr::decode::{Compression, Window, f16};
    use craft_exr::write::{Channel, Metadata, Part, RowSamples, write_scanlines_with_metadata};
    let rect = crop_rect(film.width, film.height, region);
    // Every layer is a per-pixel mean: each pixel divides by its own sample count (adaptive
    // sampling and buckets give pixels different counts).
    // Colour layers are converted into the working space; normals, depth and motion are not colours.
    let of3 = |src: &[[f32; 3]], c: usize| options.space.convert(&film.mean_of(src)).iter().map(|p| p[c]).collect::<Vec<f32>>();
    let rgb = |src: &dyn Fn(usize) -> Vec<f32>, names: [&str; 3]| names.iter().enumerate().map(|(c, n)| (n.to_string(), src(c))).collect::<Vec<_>>();
    // Coverage: the share of samples that saw anything but a holdout object.
    let alpha = || ("A".to_string(), film.mean_scalar(&film.alpha).into_iter().map(|a| a.clamp(0.0, 1.0)).collect::<Vec<f32>>());
    let mut layers = Vec::new();
    // The picture carries its contour lines; the noisy original and the passes do not.
    let lines = options.contour.as_deref().filter(|c| c.len() == film.sum.len());
    let drawn = lines.map(|c| {
        let mut image = filtered.map_or_else(|| film.mean(), <[[f32; 3]]>::to_vec);
        craft_render_core::contour::composite(&mut image, c, options.contour_color);
        image
    });
    match (drawn.as_deref().or(filtered), filtered.is_some()) {
        (Some(image), noisy) => {
            let image = options.space.convert(image);
            let mut channels = rgb(&|c| image.iter().map(|p| p[c]).collect(), ["R", "G", "B"]);
            channels.push(alpha());
            layers.push(Layer { part: "rgba".into(), depth: false, channels });
            if noisy {
                layers.push(Layer { part: "noisy".into(), depth: false, channels: rgb(&|c| of3(&film.sum, c), ["R", "G", "B"]) });
            }
        }
        (None, _) => {
            let mut channels = rgb(&|c| of3(&film.sum, c), ["R", "G", "B"]);
            channels.push(alpha());
            layers.push(Layer { part: "rgba".into(), depth: false, channels });
        }
    }
    if passes.contains(&Pass::Albedo) {
        layers.push(Layer { part: "albedo".into(), depth: false, channels: rgb(&|c| of3(&film.albedo, c), ["R", "G", "B"]) });
    }
    if passes.contains(&Pass::Normal) {
        let normals = film.mean_of(&film.normal);
        layers.push(Layer { part: "normal".into(), depth: false, channels: rgb(&|c| normals.iter().map(|p| p[c]).collect(), ["X", "Y", "Z"]) });
    }
    if passes.contains(&Pass::Depth) {
        layers.push(Layer { part: "depth".into(), depth: true, channels: vec![("Z".into(), film.mean_scalar(&film.depth))] });
    }
    if passes.contains(&Pass::Motion) {
        let motion = film.mean_of2(&film.motion);
        let m = |c: usize| motion.iter().map(|m| m[c]).collect::<Vec<f32>>();
        layers.push(Layer { part: "motion".into(), depth: false, channels: vec![("X".into(), m(0)), ("Y".into(), m(1))] });
    }
    if passes.contains(&Pass::Variance) {
        layers.push(Layer { part: "variance".into(), depth: false, channels: vec![("V".into(), film.variance())] });
    }
    // The light passes add up to the picture (unfiltered).
    for (pass, part, sums) in
        [(Pass::Diffuse, "diffuse", &film.diffuse), (Pass::Specular, "specular", &film.specular), (Pass::Emission, "emission", &film.emission)]
    {
        if passes.contains(&pass) {
            layers.push(Layer { part: part.into(), depth: false, channels: rgb(&|c| of3(sums, c), ["R", "G", "B"]) });
        }
    }
    // One layer per light group, `light_<name>`: the light of that group's lights.
    if passes.contains(&Pass::LightGroups) {
        for g in &film.light_groups {
            layers.push(Layer { part: format!("light_{}", g.name), depth: false, channels: rgb(&|c| of3(&g.sum, c), ["R", "G", "B"]) });
        }
    }
    if passes.contains(&Pass::ObjectId) {
        // The integer ID of sample 0's first hit, neither filtered nor averaged.
        layers.push(Layer { part: "object_id".into(), depth: true, channels: vec![("id".into(), film.object_id.iter().map(|id| *id as f32).collect())] });
    }
    if let (true, Some(c)) = (passes.contains(&Pass::Contour), lines) {
        layers.push(Layer { part: "contour".into(), depth: false, channels: vec![("A".into(), c.to_vec())] });
    }
    // In one part, layers are told apart by their channel names, as before.
    let single_name = |layer: &Layer, channel: &str| -> String {
        match layer.part.as_str() {
            "rgba" => channel.to_string(),
            "noisy" => format!("noisy.{channel}"),
            "albedo" => format!("albedo.{channel}"),
            "normal" => format!("N.{channel}"),
            "depth" => "Z".into(),
            "motion" => format!("motion.{channel}"),
            "diffuse" => format!("diffuse.{channel}"),
            "specular" => format!("specular.{channel}"),
            "emission" => format!("emission.{channel}"),
            "object_id" => "object_id".into(),
            "variance" => "variance".into(),
            "contour" => format!("contour.{channel}"),
            light => format!("{light}.{channel}"),
        }
    };
    // Every plane cut to the region, with its name and stored type, part by part.
    let mut parts: Vec<(Option<&str>, Vec<(String, craft_exr::SampleType, Vec<f32>)>)> = Vec::new();
    for layer in &layers {
        let sample = if options.half && !layer.depth { craft_exr::SampleType::F16 } else { craft_exr::SampleType::F32 };
        let planes = layer.channels.iter().map(|(name, values)| {
            let name = if options.multi_part { name.clone() } else { single_name(layer, name) };
            (name, sample, crop_plane(values, film.width, rect))
        });
        if options.multi_part || parts.is_empty() {
            parts.push((options.multi_part.then_some(layer.part.as_str()), planes.collect()));
        } else if let Some((_, all)) = parts.first_mut() {
            all.extend(planes);
        }
    }
    let descriptors: Vec<Vec<Channel>> =
        parts.iter().map(|(_, planes)| planes.iter().map(|(name, sample, _)| Channel { name, sample: *sample }).collect()).collect();
    // The whole picture is the display window; the region's pixels are the data window, in place.
    let display = Window { x: 0, y: 0, width: film.width, height: film.height };
    let window = Window { x: rect.0 as i32, y: rect.1 as i32, width: rect.2, height: rect.3 };
    let part_list: Vec<Part> = parts
        .iter()
        .zip(&descriptors)
        .map(|((name, _), channels)| Part { name: *name, data_window: window, channels, compression: Compression::Zip16 })
        .collect();
    let samples = film.samples.to_string();
    let mean_samples = format!("{:.2}", film.total_samples() as f64 / film.sum.len().max(1) as f64);
    let mut text: Vec<(&str, &str)> =
        vec![("renderer", concat!("ModelCraft ", env!("CARGO_PKG_VERSION"))), ("samples", samples.as_str()), ("workingSpace", options.space.name.as_str())];
    // With adaptive sampling or a stopped bucket render, pixels hold different numbers of samples.
    if !film.is_uniform() {
        text.push(("meanSamples", mean_samples.as_str()));
    }
    text.extend(options.attributes.iter().take(64).map(|(k, v)| (k.as_str(), v.as_str())));
    let per_part: Vec<&[(&str, &str)]> = parts.iter().map(|_| text.as_slice()).collect();
    let metadata = Metadata { chromaticities: Some(options.space.chromaticities), text_attributes: &per_part };
    let width = rect.2 as usize;
    let mut out = std::io::Cursor::new(Vec::new());
    write_scanlines_with_metadata(&mut out, display, &part_list, &metadata, |part, row, channel, buffer| {
        let values = parts.get(part).and_then(|(_, planes)| planes.get(channel)).map(|(_, _, v)| v.as_slice()).unwrap_or_default();
        let line = values.get(row * width..(row + 1) * width).unwrap_or_default();
        match buffer {
            RowSamples::F16(dst) => {
                for (d, v) in dst.iter_mut().zip(line) {
                    *d = f16::from_f32(if v.is_nan() { 0.0 } else { v.clamp(-HALF_MAX, HALF_MAX) });
                }
                Ok(line.len().min(dst.len()))
            }
            RowSamples::F32(dst) => {
                for (d, v) in dst.iter_mut().zip(line) {
                    *d = *v;
                }
                Ok(line.len().min(dst.len()))
            }
            RowSamples::U32(dst) => Ok(dst.len()),
        }
    })
    .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Save a film as the project's settings say: format, passes, region, exposure, colour
/// (reading the project's colour config and look files) and contour lines.
pub fn write_picture(path: &Path, film: &Film, filtered: Option<&[[f32; 3]]>, config: &RenderConfig) -> Result<(), String> {
    write_picture_in(path, film, filtered, config, &Colour::of(config)?)
}

/// [`write_picture`] with the colour settings read already (a queue reads them once).
pub fn write_picture_in(path: &Path, film: &Film, filtered: Option<&[[f32; 3]]>, config: &RenderConfig, colour: &Colour) -> Result<(), String> {
    let c = config.sanitized();
    let lines = crate::style::coverage(film, &c.contours);
    match c.format {
        OutputFormat::Png => {
            let drawn = lines.map(|l| crate::style::draw(film, filtered, &l, &c.contours));
            let finished = finish(film, drawn.as_deref().or(filtered), &c.post);
            write_png_in(path, film, finished.as_deref().or(drawn.as_deref()).or(filtered), c.exposure, colour, c.region)
        }
        OutputFormat::Exr => {
            let options = ExrOptions {
                half: c.exr_half,
                multi_part: c.exr_parts,
                attributes: Vec::new(),
                space: colour.file.clone(),
                contour: lines,
                contour_color: c.contours.color,
            };
            write_exr(path, film, filtered, &c.passes, c.region, &options)
        }
    }
}

/// The file a frame of a queue is written to. `base` with `#` signs in its name has them replaced
/// by the frame number (`shot_####.png`, four digits); otherwise `_` and four digits go before the
/// extension. Negative frames keep their sign, and the extension is `format`'s.
pub fn numbered(base: &Path, frame: i32, format: OutputFormat) -> PathBuf {
    let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "render".into());
    let hashes = stem.chars().filter(|c| *c == '#').count();
    let name = if hashes > 0 {
        let first = stem.find('#').unwrap_or(0);
        let last = stem.rfind('#').map_or(first, |i| i + 1);
        let digits = hashes.min(12);
        format!("{}{:0digits$}{}", &stem[..first], frame, &stem[last..], digits = digits)
    } else {
        format!("{stem}_{frame:04}")
    };
    base.with_file_name(format!("{name}.{}", format.extension()))
}

// ---------------------------------------------------------------- the picture viewer's data

/// A finished render kept for the picture viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// What it was: the frame or time, for the list.
    pub label: String,
    pub size: [u32; 2],
    /// Opaque sRGB RGBA bytes, rows from the top.
    pub pixels: Vec<u8>,
    pub samples: u32,
    pub seconds: f64,
}

impl Picture {
    pub fn bytes(&self) -> usize {
        self.pixels.len() + self.label.len() + 64
    }
}

/// Past renders, newest last, held within a memory budget: adding one evicts the oldest ones
/// until the rest fit, and a picture larger than the whole budget is not kept.
#[derive(Clone, Debug)]
pub struct History {
    budget: usize,
    items: VecDeque<Picture>,
}

/// The default memory a history may hold.
pub const HISTORY_BYTES: usize = 256 << 20;

impl Default for History {
    fn default() -> Self {
        History::new(HISTORY_BYTES)
    }
}

impl History {
    pub fn new(budget: usize) -> History {
        History { budget, items: VecDeque::new() }
    }

    /// Keep `picture`; returns false (and keeps nothing new) when it alone is over the budget or
    /// its pixels do not match its size.
    pub fn push(&mut self, picture: Picture) -> bool {
        let expect = (picture.size[0] as usize).saturating_mul(picture.size[1] as usize).saturating_mul(4);
        if picture.bytes() > self.budget || picture.pixels.len() != expect || expect == 0 {
            return false;
        }
        self.items.push_back(picture);
        while self.bytes() > self.budget && self.items.len() > 1 {
            self.items.pop_front();
        }
        true
    }

    pub fn bytes(&self) -> usize {
        self.items.iter().map(Picture::bytes).sum()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&Picture> {
        self.items.get(i)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Picture> {
        self.items.iter()
    }

    pub fn remove(&mut self, i: usize) -> Option<Picture> {
        self.items.remove(i)
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// Number of bins in a histogram.
pub const BINS: usize = 64;

/// How many pixels of a picture have each brightness, per colour channel and overall.
#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    pub red: [u32; BINS],
    pub green: [u32; BINS],
    pub blue: [u32; BINS],
    /// Brightness (Rec. 709 weights on the encoded values).
    pub luma: [u32; BINS],
    pub pixels: u32,
}

impl Histogram {
    /// Count the pixels of sRGB RGBA bytes.
    pub fn of(rgba: &[u8]) -> Histogram {
        let mut h = Histogram { red: [0; BINS], green: [0; BINS], blue: [0; BINS], luma: [0; BINS], pixels: 0 };
        let bin = |v: u8| (v as usize * BINS / 256).min(BINS - 1);
        for p in rgba.as_chunks::<4>().0 {
            h.red[bin(p[0])] += 1;
            h.green[bin(p[1])] += 1;
            h.blue[bin(p[2])] += 1;
            let l = (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])).round() as u8;
            h.luma[bin(l)] += 1;
            h.pixels = h.pixels.saturating_add(1);
        }
        h
    }

    /// The tallest bin of any channel, for scaling a drawing.
    pub fn peak(&self) -> u32 {
        [&self.red, &self.green, &self.blue].into_iter().flat_map(|c| c.iter().copied()).max().unwrap_or(0)
    }
}

/// How two pictures of the same size differ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difference {
    /// Mean absolute difference of the colour channels, 0 to 1.
    pub mean: f32,
    /// Largest difference in any channel, 0 to 1.
    pub max: f32,
    /// Share of pixels that differ by more than one level.
    pub changed: f32,
}

/// Compare two pictures; `None` when their sizes differ.
pub fn difference(a: &Picture, b: &Picture) -> Option<Difference> {
    if a.size != b.size || a.pixels.len() != b.pixels.len() || a.pixels.is_empty() {
        return None;
    }
    let (mut sum, mut max, mut changed) = (0u64, 0u8, 0usize);
    for (p, q) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0) {
        let d = (0..3).map(|k| p[k].abs_diff(q[k])).collect::<Vec<u8>>();
        sum += d.iter().map(|v| u64::from(*v)).sum::<u64>();
        max = max.max(d.iter().copied().max().unwrap_or(0));
        if d.iter().any(|v| *v > 1) {
            changed += 1;
        }
    }
    let n = (a.pixels.len() / 4) as f64;
    Some(Difference { mean: (sum as f64 / (3.0 * 255.0 * n)) as f32, max: f32::from(max) / 255.0, changed: (changed as f64 / n) as f32 })
}

/// The two pictures side by side in one: columns left of `at` (0..1 across) from `a`, the rest
/// from `b`. `None` when their sizes differ.
pub fn split(a: &Picture, b: &Picture, at: f32) -> Option<Vec<u8>> {
    if a.size != b.size || a.pixels.len() != b.pixels.len() {
        return None;
    }
    let w = a.size[0] as usize;
    let cut = ((at.clamp(0.0, 1.0) * w as f32).round() as usize).min(w);
    let mut out = Vec::with_capacity(a.pixels.len());
    for (row_a, row_b) in a.pixels.chunks_exact(w * 4).zip(b.pixels.chunks_exact(w * 4)) {
        out.extend_from_slice(&row_a[..cut * 4]);
        out.extend_from_slice(&row_b[cut * 4..]);
    }
    Some(out)
}

/// The absolute difference of two pictures, multiplied by `gain` so small differences show.
pub fn difference_image(a: &Picture, b: &Picture, gain: f32) -> Option<Vec<u8>> {
    if a.size != b.size || a.pixels.len() != b.pixels.len() {
        return None;
    }
    let gain = if gain.is_finite() { gain.clamp(0.0, 1000.0) } else { 1.0 };
    let mut out = Vec::with_capacity(a.pixels.len());
    for (p, q) in a.pixels.as_chunks::<4>().0.iter().zip(b.pixels.as_chunks::<4>().0) {
        for k in 0..3 {
            out.push((f32::from(p[k].abs_diff(q[k])) * gain).min(255.0) as u8);
        }
        out.push(255);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(label: &str, w: u32, h: u32, rgb: [u8; 3]) -> Picture {
        Picture { label: label.into(), size: [w, h], pixels: (0..w * h).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect(), samples: 4, seconds: 0.1 }
    }

    fn film(w: u32, h: u32) -> Film {
        let mut f = Film::new(w, h).unwrap();
        f.samples = 2;
        for (i, p) in f.sum.iter_mut().enumerate() {
            *p = [i as f32, 0.5, 1.0];
        }
        f
    }

    #[test]
    fn a_region_cuts_whole_pixels_and_never_nothing() {
        assert_eq!(crop_rect(200, 100, None), (0, 0, 200, 100));
        assert_eq!(crop_rect(200, 100, Some([0.25, 0.0, 0.75, 0.5])), (50, 0, 100, 50));
        assert_eq!(crop_rect(10, 10, Some([0.99, 0.99, 1.0, 1.0])), (9, 9, 1, 1));
        assert_eq!(crop_rect(10, 10, Some([0.5, 0.5, 0.5, 0.5])), (5, 5, 1, 1), "an empty region keeps one pixel");
        assert_eq!(crop_rect(10, 10, Some([f32::NAN, 0.0, 1.0, 1.0])), (0, 0, 10, 10));
    }

    #[test]
    fn frames_are_numbered_before_the_extension_or_in_the_hashes() {
        let n = |b: &str, f: i32, fmt| numbered(Path::new(b), f, fmt).display().to_string();
        assert_eq!(n("/out/shot.png", 7, OutputFormat::Png), "/out/shot_0007.png");
        assert_eq!(n("/out/shot_##.png", 7, OutputFormat::Png), "/out/shot_07.png");
        assert_eq!(n("/out/a####b.png", 12345, OutputFormat::Exr), "/out/a12345b.exr", "a frame wider than the hashes is not cut");
        assert_eq!(n("shot.png", -3, OutputFormat::Png), "shot_-003.png");
        assert_eq!(n("/out/shot.jpg", 1, OutputFormat::Exr), "/out/shot_0001.exr");
    }

    #[test]
    fn the_history_holds_to_its_memory_budget_and_drops_the_oldest() {
        let one = picture("a", 8, 8, [10, 20, 30]);
        let each = one.bytes();
        let mut h = History::new(each * 2 + each / 2);
        assert!(h.push(one));
        assert!(h.push(picture("b", 8, 8, [1, 1, 1])));
        assert!(h.push(picture("c", 8, 8, [2, 2, 2])));
        assert_eq!(h.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), vec!["b", "c"], "the oldest went");
        assert!(h.bytes() <= each * 2 + each / 2);
        // A picture over the whole budget is refused and the rest stays; a lying size is refused.
        assert!(!h.push(picture("big", 64, 64, [0; 3])));
        assert!(!h.push(Picture { size: [9, 9], ..picture("lie", 8, 8, [0; 3]) }));
        assert_eq!(h.len(), 2);
        h.remove(0);
        assert_eq!(h.get(0).map(|p| p.label.as_str()), Some("c"));
        h.clear();
        assert!(h.is_empty() && h.bytes() == 0);
    }

    #[test]
    fn the_histogram_counts_every_pixel_once_per_channel() {
        let mut p = picture("x", 4, 4, [0, 128, 255]);
        p.pixels[0..4].copy_from_slice(&[255, 255, 255, 255]);
        let h = Histogram::of(&p.pixels);
        assert_eq!(h.pixels, 16);
        for c in [&h.red, &h.green, &h.blue, &h.luma] {
            assert_eq!(c.iter().sum::<u32>(), 16);
        }
        assert_eq!((h.blue[BINS - 1], h.red[0], h.red[BINS - 1], h.green[BINS / 2]), (16, 15, 1, 15));
        assert_eq!(h.peak(), 16);
        assert_eq!(Histogram::of(&[]).peak(), 0);
    }

    #[test]
    fn two_pictures_compare_split_and_difference() {
        let a = picture("a", 4, 2, [100, 100, 100]);
        let b = picture("b", 4, 2, [110, 100, 100]);
        let d = difference(&a, &b).unwrap();
        assert!((d.mean - 10.0 / 765.0).abs() < 1e-6 && (d.max - 10.0 / 255.0).abs() < 1e-6 && d.changed == 1.0, "{d:?}");
        assert_eq!(difference(&a, &a).unwrap(), Difference { mean: 0.0, max: 0.0, changed: 0.0 });
        assert!(difference(&a, &picture("c", 2, 2, [0; 3])).is_none());
        // Half and half: the left columns are A's, the right B's.
        let s = split(&a, &b, 0.5).unwrap();
        assert_eq!((s[0], s[4 * 4 - 4], s.len()), (100, 110, a.pixels.len()));
        assert_eq!(split(&a, &b, 5.0).unwrap(), a.pixels, "past the end it is all A");
        let img = difference_image(&a, &b, 10.0).unwrap();
        assert_eq!((img[0], img[1], img[3]), (100, 0, 255));
        assert_eq!(difference_image(&a, &b, f32::NAN).unwrap()[0], 10);
    }

    #[test]
    fn the_film_curve_rolls_highlights_off_and_keeps_order() {
        assert_eq!((film_curve(0.0), film_curve(-3.0), film_curve(f32::NAN), film_curve(f32::INFINITY)), (0.0, 0.0, 0.0, 1.0));
        // Strictly rising up to ten times white, never falling beyond (the fit tends to about
        // 1.03, so it reaches white near twelve times white and holds there), below 1 well past
        // white, and reaching it.
        let mut last = 0.0;
        for i in 1..4000 {
            let x = i as f32 * 0.01;
            let y = film_curve(x);
            if x <= 10.0 {
                assert!(y > last, "rising at {x}");
            } else {
                assert!(y >= last, "never falling, at {x}");
            }
            last = y;
        }
        assert!(film_curve(1.0) < 0.9 && film_curve(4.0) < 1.0 && film_curve(1e4) > 0.999);
        // Mid grey stays a mid tone.
        assert!((0.1..0.25).contains(&film_curve(0.18)), "{}", film_curve(0.18));
        // Through the output: standard clips a bright patch that the film curve still separates.
        let image = [[1.5, 1.5, 1.5], [3.0, 3.0, 3.0]];
        let std8 = image_to_display(&image, 0.0, ViewTransform::Standard);
        let film8 = image_to_display(&image, 0.0, ViewTransform::FilmCurve);
        assert_eq!((std8[0], std8[4]), (255, 255), "both clip");
        assert!(film8[0] < film8[4] && film8[4] < 255, "{film8:?}");
        assert_eq!((film8[3], film8.len()), (255, 8));
    }

    #[test]
    fn a_multi_part_exr_has_a_part_per_layer_and_every_exr_says_what_made_it() {
        use craft_exr::decode::{Limits, decode_part, parts};
        let f = film(8, 4);
        let extra = vec![("renderSeconds".to_string(), "1.500".to_string())];
        // One part: the channels by layer name, as before, now with the render's facts.
        let one = exr_bytes(&f, None, &[Pass::Albedo, Pass::Depth], None, &ExrOptions { attributes: extra.clone(), ..ExrOptions::default() }).unwrap();
        let info = parts(&one, &Limits::default()).unwrap();
        assert_eq!(info.len(), 1);
        assert_eq!((info[0].text("samples"), info[0].text("renderSeconds")), (Some("2"), Some("1.500")));
        assert!(info[0].text("renderer").is_some_and(|s| s.starts_with("ModelCraft ")));
        let mut names: Vec<String> = decode_part(&one, 0, &|_| true, &Limits::default()).unwrap().channels.into_iter().map(|c| c.name).collect();
        names.sort();
        assert_eq!(names, ["A", "B", "G", "R", "Z", "albedo.B", "albedo.G", "albedo.R"]);
        // A part per layer, each named, with plain channel names and the same facts.
        let many = exr_bytes(
            &f,
            None,
            &Pass::ALL,
            Some([0.0, 0.0, 0.5, 1.0]),
            &ExrOptions { multi_part: true, half: true, attributes: extra, ..ExrOptions::default() },
        )
        .unwrap();
        let info = parts(&many, &Limits::default()).unwrap();
        let part_names: Vec<&str> = info.iter().filter_map(|p| p.name.as_deref()).collect();
        assert_eq!(
            part_names,
            ["rgba", "albedo", "normal", "depth", "motion", "variance", "diffuse", "specular", "emission", "object_id"],
            "no contour layer without lines"
        );
        assert!(info.iter().all(|p| p.text("renderSeconds") == Some("1.500") && (p.data_window.width, p.data_window.height) == (4, 4)), "cut to the region");
        let depth = info.iter().position(|p| p.name.as_deref() == Some("depth")).unwrap();
        let d = decode_part(&many, depth, &|_| true, &Limits::default()).unwrap();
        assert!(matches!(d.channels[0].samples, craft_exr::decode::Samples::F32(_)), "depth keeps 32 bits in a half file");
        let rgba = decode_part(&many, 0, &|_| true, &Limits::default()).unwrap();
        let r = rgba.channels.iter().find(|c| c.name.ends_with('R')).unwrap().samples.to_f32();
        // The film's red is its pixel index (over 2 samples, times 2): row 1 of the cut starts at pixel 8.
        assert!((r[4] - 4.0).abs() < 1e-2, "{:?}", &r[..8]);
    }

    #[test]
    fn a_region_exr_keeps_its_place_in_the_picture_and_names_its_working_space() {
        use craft_exr::decode::{Limits, decode_part, parts};
        let mut f = film(8, 4);
        f.sum.fill([2.0, 0.0, 0.0]);
        let space = Colour::file_space(&crate::colour::Space::acescg()).unwrap();
        let options = ExrOptions { space, ..ExrOptions::default() };
        let bytes = exr_bytes(&f, None, &[Pass::Albedo], Some([0.25, 0.5, 0.75, 1.0]), &options).unwrap();
        let info = parts(&bytes, &Limits::default()).unwrap();
        let w = &info[0];
        assert_eq!((w.display_window.x, w.display_window.y, w.display_window.width, w.display_window.height), (0, 0, 8, 4), "the whole picture");
        assert_eq!((w.data_window.x, w.data_window.y, w.data_window.width, w.data_window.height), (2, 2, 4, 2), "the region, where it lies");
        assert_eq!(w.text("workingSpace"), Some("acescg"));
        // The chromaticities attribute holds the AP1 primaries.
        let at = bytes.windows(14).position(|b| b == b"chromaticities").unwrap();
        let red_x = f32::from_le_bytes(bytes[at + 15 + 15 + 4..at + 15 + 15 + 8].try_into().unwrap());
        assert!((red_x - 0.713).abs() < 1e-6, "{red_x}");
        // Pure Rec. 709 red (a mean of 1) is ACEScg's mix of the three.
        let part = decode_part(&bytes, 0, &|_| true, &Limits::default()).unwrap();
        let channel = |n: &str| part.channels.iter().find(|c| c.name == n).unwrap().samples.to_f32();
        let (r, g, b) = (channel("R"), channel("G"), channel("B"));
        assert!((r[0] - 0.6131).abs() < 2e-3 && (g[0] - 0.0702).abs() < 2e-3 && (b[0] - 0.0206).abs() < 2e-3, "{} {} {}", r[0], g[0], b[0]);
        assert_eq!(r.len(), 8);
        // Without a region the windows are the whole picture and the light stays Rec. 709.
        let plain = exr_bytes(&f, None, &[], None, &ExrOptions::default()).unwrap();
        let info = parts(&plain, &Limits::default()).unwrap();
        assert_eq!((info[0].data_window.x, info[0].data_window.width, info[0].text("workingSpace")), (0, 8, Some("rec709")));
    }

    #[test]
    fn light_groups_are_layers_of_their_own_named_by_the_group() {
        use craft_exr::decode::{Limits, decode_part, parts};
        let mut f = film(8, 4);
        f.set_light_groups(&["key".to_string(), "rim".to_string()]);
        f.light_groups[1].sum[5] = [4.0, 6.0, 8.0];
        let one = exr_bytes(&f, None, &[Pass::LightGroups], None, &ExrOptions::default()).unwrap();
        let part = decode_part(&one, 0, &|_| true, &Limits::default()).unwrap();
        let mut names: Vec<String> = part.channels.iter().map(|c| c.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["A", "B", "G", "R", "light_key.B", "light_key.G", "light_key.R", "light_rim.B", "light_rim.G", "light_rim.R"]);
        let g = part.channels.iter().find(|c| c.name == "light_rim.G").unwrap().samples.to_f32();
        assert!((g[5] - 3.0).abs() < 1e-6, "the mean over the film's 2 samples: {}", g[5]);
        let many = exr_bytes(&f, None, &[Pass::LightGroups], None, &ExrOptions { multi_part: true, ..ExrOptions::default() }).unwrap();
        let info = parts(&many, &Limits::default()).unwrap();
        assert_eq!(info.iter().filter_map(|p| p.name.as_deref()).collect::<Vec<_>>(), ["rgba", "light_key", "light_rim"]);
        // Without the pass, or without groups, there are no such layers (only R, G, B and A).
        assert_eq!(decode_part(&exr_bytes(&f, None, &[], None, &ExrOptions::default()).unwrap(), 0, &|_| true, &Limits::default()).unwrap().channels.len(), 4);
        let plain = film(8, 4);
        assert_eq!(
            decode_part(&exr_bytes(&plain, None, &[Pass::LightGroups], None, &ExrOptions::default()).unwrap(), 0, &|_| true, &Limits::default())
                .unwrap()
                .channels
                .len(),
            4
        );
    }

    #[test]
    fn exr_layers_divide_each_pixel_by_its_own_samples() {
        use craft_exr::decode::{Limits, decode_part, parts};
        // Pixel 1 holds one sample where the others hold two (adaptive sampling stopped it).
        let mut f = film(4, 1);
        f.depth = vec![4.0, 3.0, 4.0, 4.0];
        f.motion = vec![[2.0, 0.0], [1.0, 1.0], [0.0; 2], [0.0; 2]];
        f.set_counts(vec![2, 1, 2, 2], vec![1, 0, 1, 1]).unwrap();
        let bytes = exr_bytes(&f, None, &[Pass::Depth, Pass::Motion], None, &ExrOptions::default()).unwrap();
        let part = decode_part(&bytes, 0, &|_| true, &Limits::default()).unwrap();
        let get = |name: &str| part.channels.iter().find(|c| c.name == name).unwrap().samples.to_f32();
        assert_eq!(get("R"), vec![0.0, 1.0, 1.0, 1.5], "sum over count: 0/2, 1/1, 2/2, 3/2");
        assert_eq!(get("Z"), vec![2.0, 3.0, 2.0, 2.0]);
        assert_eq!(get("motion.X"), vec![1.0, 1.0, 0.0, 0.0]);
        assert_eq!(parts(&bytes, &Limits::default()).unwrap()[0].text("meanSamples"), Some("1.75"));
        let uniform = exr_bytes(&film(4, 1), None, &[], None, &ExrOptions::default()).unwrap();
        assert_eq!(parts(&uniform, &Limits::default()).unwrap()[0].text("meanSamples"), None);
    }

    #[test]
    fn half_float_exr_keeps_depth_full_and_never_writes_infinity() {
        use craft_exr::decode::{Limits, Samples, decode_part};
        let mut f = film(8, 4);
        // A sun glint far past the half range, and a value half rounds.
        f.sum[0] = [1.0e7 * f.samples as f32, 0.25 * f.samples as f32, f32::NAN];
        let read = |half: bool| {
            decode_part(
                &exr_bytes(&f, None, &[Pass::Depth, Pass::Albedo], None, &ExrOptions { half, ..ExrOptions::default() }).unwrap(),
                0,
                &|_| true,
                &Limits::default(),
            )
            .unwrap()
        };
        let (h, full) = (read(true), read(false));
        let get = |p: &craft_exr::decode::Part, name: &str| p.channels.iter().find(|c| c.name == name).map(|c| c.samples.clone()).unwrap();
        assert!(matches!(get(&h, "R"), Samples::F16(_)) && matches!(get(&h, "albedo.G"), Samples::F16(_)));
        assert!(matches!(get(&h, "Z"), Samples::F32(_)), "depth keeps 32 bits");
        assert!(matches!(get(&full, "R"), Samples::F32(_)));
        let (r, g, b) = (get(&h, "R").to_f32(), get(&h, "G").to_f32(), get(&h, "B").to_f32());
        assert_eq!((r[0], g[0], b[0]), (65_504.0, 0.25, 0.0), "held at the largest half, exact, and NaN written as 0");
        // Elsewhere half agrees with the float file to half's precision, and the file is smaller.
        let rf = get(&full, "R").to_f32();
        assert!(r.iter().zip(&rf).skip(1).all(|(a, b)| (a - b).abs() <= 1e-3 * b.abs().max(1.0)));
        assert!(
            exr_bytes(&f, None, &Pass::ALL, None, &ExrOptions { half: true, ..ExrOptions::default() }).unwrap().len()
                < exr_bytes(&f, None, &Pass::ALL, None, &ExrOptions::default()).unwrap().len()
        );
    }

    #[test]
    fn pictures_are_written_cut_and_with_the_chosen_passes() {
        let dir = std::env::temp_dir().join(format!("mc-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = film(8, 4);
        let png = dir.join("a.png");
        write_png(&png, &f, None, 0.0, ViewTransform::Standard, Some([0.0, 0.0, 0.5, 1.0])).unwrap();
        let back = craft_image_codecs::decode(&std::fs::read(&png).unwrap()).unwrap();
        assert_eq!((back.width(), back.height()), (4, 4));
        // The EXR holds exactly the layers asked for.
        let names = |passes: &[Pass]| {
            let path = dir.join("a.exr");
            write_exr(&path, &f, None, passes, None, &ExrOptions::default()).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let part = craft_exr::decode::decode_part(&bytes, 0, &|_| true, &craft_exr::decode::Limits::default()).unwrap();
            let mut n: Vec<String> = part.channels.iter().map(|c| c.name.clone()).collect();
            n.sort();
            n
        };
        assert_eq!(names(&[]), vec!["A", "B", "G", "R"]);
        assert_eq!(names(&[Pass::Depth, Pass::Variance]), vec!["A", "B", "G", "R", "Z", "variance"]);
        assert_eq!(names(&[Pass::ObjectId]), vec!["A", "B", "G", "R", "object_id"]);
        assert_eq!(names(&Pass::ALL).len(), 4 + 3 + 3 + 1 + 2 + 1 + 9 + 1);
        // By the project's settings, to the format it names.
        let cfg = RenderConfig { format: OutputFormat::Exr, passes: vec![Pass::Normal], region: Some([0.0, 0.0, 0.5, 0.5]), ..Default::default() };
        write_picture(&dir.join("b.exr"), &f, None, &cfg).unwrap();
        assert!(std::fs::metadata(dir.join("b.exr")).unwrap().len() > 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn contour_lines_go_into_the_picture_and_their_own_layer() {
        use craft_exr::decode::{Limits, decode_part};
        let f = film(8, 4);
        let mut lines = vec![0.0f32; 32];
        lines[5] = 1.0;
        lines[6] = 0.5;
        let options = ExrOptions { contour: Some(lines.clone()), contour_color: [0.0, 0.0, 0.0], ..ExrOptions::default() };
        let read = |passes: &[Pass], filtered: Option<&[[f32; 3]]>| {
            let part = decode_part(&exr_bytes(&f, filtered, passes, None, &options).unwrap(), 0, &|_| true, &Limits::default()).unwrap();
            part.channels.into_iter().map(|c| (c.name, c.samples.to_f32())).collect::<std::collections::BTreeMap<_, _>>()
        };
        let with = read(&[Pass::Contour], None);
        assert_eq!(with["contour.A"], lines);
        let mean = f.mean();
        assert_eq!((with["R"][5], with["R"][6], with["R"][7]), (0.0, mean[6][0] * 0.5, mean[7][0]), "black lines, half over a half-covered pixel");
        assert!(!with.contains_key("noisy.R"), "lines alone are not a filtered picture");
        assert!(!read(&[], None).contains_key("contour.A"), "the layer only when asked for");
        let filtered = vec![[2.0f32; 3]; 32];
        let both = read(&[Pass::Contour], Some(&filtered));
        assert_eq!((both["R"][0], both["R"][5], both["noisy.R"][5]), (2.0, 0.0, mean[5][0]));
        // The project's settings draw them into a PNG too.
        let dir = std::env::temp_dir().join(format!("mc-contour-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = film(8, 8);
        for i in 0..64 {
            g.depth[i] = if i % 8 >= 4 { 2.0 * g.samples as f32 } else { 0.0 };
            g.normal[i] = if i % 8 >= 4 { [0.0, 0.0, g.samples as f32] } else { [0.0; 3] };
        }
        let cfg = RenderConfig { contours: modelcraft_scene::stage::ContourConfig { enabled: true, width: 1.0, ..Default::default() }, ..Default::default() };
        write_picture(&dir.join("c.png"), &g, None, &cfg).unwrap();
        let png = craft_image_codecs::decode(&std::fs::read(dir.join("c.png")).unwrap()).unwrap();
        let px = png.to_rgba8();
        assert_eq!(&px[4 * 4..4 * 4 + 3], &[0, 0, 0], "the square's left column is lined");
        std::fs::remove_dir_all(&dir).ok();
    }
}
