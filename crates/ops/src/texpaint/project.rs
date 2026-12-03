//! Projection painting: a picture laid over the view and painted onto the surface through the
//! camera.
//!
//! A [`Projection`] records where the picture was: the matrix that takes the object's space to the
//! view's clip space (the view's projection × view × the object's world matrix), the viewport's
//! size, and the [`Overlay`] (where the picture's centre sits on the viewport, its scale and its
//! turn). Each texel's point on the surface is taken through the matrix to the viewport and the
//! picture is sampled there (bilinear, between pixel centres). Triangles turned away from the view
//! are skipped; with `occlude`, points hidden behind the object's own surface are skipped too (a
//! depth buffer of the mesh as the view sees it).
//!
//! The picture either gives the colour ([`ProjectMode::Image`]) or masks the brush's value
//! ([`ProjectMode::Stencil`]: light parts paint; [`ProjectMode::InvertedStencil`]: dark parts).
//! [`Projector::paint`] mixes the result into a layer over every texel the picture reaches, or
//! only where a stroke's [`Mask`] reaches. Texels are worked out tile by tile in a fixed order, so
//! a projection replays to the same texels, and the working memory is one tile at a time.
//!
//! The math is the usual pinhole camera (homogeneous coordinates, the perspective divide) and
//! barycentric interpolation inside each triangle's UV layout.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use super::brush::{Edges, Mask, PAD, Surface, mix};
use super::{Channel, TILE, TILE_BYTES, Tiles};
use crate::OpError;

/// Longest side of a projection image.
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// Most pixels of a projection image (16 MiB of RGBA).
pub const MAX_IMAGE_PIXELS: u64 = 2048 * 2048;
/// Most projection images in one document.
pub const MAX_IMAGES: usize = 32;
/// Longest image name.
pub const MAX_IMAGE_NAME: usize = 128;
/// Largest viewport side a projection accepts.
pub const MAX_VIEWPORT: f32 = 16384.0;
/// Smallest and largest overlay scale (viewport units per image pixel).
pub const MIN_SCALE: f32 = 1e-4;
pub const MAX_SCALE: f32 = 1e4;
/// Farthest the overlay's centre may sit from the viewport's corner.
pub const MAX_OFFSET: f32 = 1e7;
/// Longest side of the depth buffer used to skip hidden points.
pub const DEPTH_SIDE: u32 = 1024;
/// Most triangle-in-tile entries one projection may sort (a bound on memory).
pub const MAX_BIN_ENTRIES: usize = 20_000_000;
/// Most texel visits one projection may make (a bound on the work).
pub const MAX_VISITS: u64 = 800_000_000;
/// Most tiles of worked-out values a projector keeps for a stroke's preview.
const MAX_CACHE_TILES: usize = 1024;
/// A triangle counts as facing the view when its normal and the view ray meet at least this
/// steeply (cosine), so faces seen edge-on are left alone.
const FACING_MIN: f32 = 0.01;
/// Weights below this are left out: they would not change an eight-bit coverage, only leave a
/// colour behind under zero coverage.
const MIN_WEIGHT: f32 = 1.0 / 1024.0;
/// Smallest clip-space w of a point in front of the camera.
const W_EPS: f32 = 1e-6;

/// The pixels of a projection image: RGBA, eight bits each. In JSON (commands, the journal) they
/// are one base64 string; in a project file they are a PNG blob.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImageBytes(pub Arc<Vec<u8>>);

impl std::fmt::Debug for ImageBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageBytes({} bytes)", self.0.len())
    }
}

impl Serialize for ImageBytes {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64_encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for ImageBytes {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<ImageBytes, D::Error> {
        let text = String::deserialize(d)?;
        base64_decode(&text).map(|v| ImageBytes(Arc::new(v))).ok_or_else(|| serde::de::Error::custom("the image pixels are not base64"))
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (RFC 4648) with padding.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let ch = |i: u32| char::from(B64.get((i & 63) as usize).copied().unwrap_or(b'A'));
    for c in bytes.chunks(3) {
        let b0 = u32::from(c.first().copied().unwrap_or(0));
        let b1 = u32::from(c.get(1).copied().unwrap_or(0));
        let b2 = u32::from(c.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ch(n >> 18));
        out.push(ch(n >> 12));
        out.push(if c.len() > 1 { ch(n >> 6) } else { '=' });
        out.push(if c.len() > 2 { ch(n) } else { '=' });
    }
    out
}

/// [`base64_encode`] the other way; `None` for anything that is not base64 (whitespace is
/// skipped).
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        let v: u8 = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        Some(u32::from(v))
    };
    let digits: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let body = digits.strip_suffix(b"==").or_else(|| digits.strip_suffix(b"=")).unwrap_or(&digits);
    if body.contains(&b'=') || body.len() % 4 == 1 || (digits.len() != body.len() && !digits.len().is_multiple_of(4)) {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3 + 2);
    for c in body.chunks(4) {
        let mut n = 0u32;
        for (i, b) in c.iter().enumerate() {
            n |= value(*b)? << (18 - 6 * i as u32);
        }
        out.push((n >> 16) as u8);
        if c.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if c.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// A picture to project: RGBA pixels, eight bits each, sRGB colour, rows from the top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaintImage {
    /// A hash of the size and the pixels; projections name the image by it.
    pub id: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// The pixels (`width × height × 4` bytes); a project file keeps them as a PNG blob.
    #[serde(default)]
    pub rgba: ImageBytes,
}

/// Why pixels cannot be a projection image.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("a projection image is 1 to {MAX_IMAGE_SIDE} pixels on a side and {MAX_IMAGE_PIXELS} pixels at most")]
    Size,
    #[error("the image has {got} bytes where {want} were expected")]
    Pixels { got: usize, want: usize },
}

/// Whether `width × height` is a size a projection image may have.
pub fn image_size_ok(width: u32, height: u32) -> bool {
    (1..=MAX_IMAGE_SIDE).contains(&width) && (1..=MAX_IMAGE_SIDE).contains(&height) && u64::from(width) * u64::from(height) <= MAX_IMAGE_PIXELS
}

/// FNV-1a over the size and the pixels (never 0).
fn image_id(width: u32, height: u32, rgba: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for b in width.to_le_bytes().iter().chain(height.to_le_bytes().iter()).chain(rgba) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h.max(1)
}

/// An image name trimmed and cut to [`MAX_IMAGE_NAME`] characters without control characters.
pub fn clean_image_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).take(MAX_IMAGE_NAME).collect();
    let n = n.trim();
    if n.is_empty() { "Image".to_string() } else { n.to_string() }
}

impl PaintImage {
    pub fn new(name: &str, width: u32, height: u32, rgba: Arc<Vec<u8>>) -> Result<PaintImage, ImageError> {
        if !image_size_ok(width, height) {
            return Err(ImageError::Size);
        }
        let want = width as usize * height as usize * 4;
        if rgba.len() != want {
            return Err(ImageError::Pixels { got: rgba.len(), want });
        }
        Ok(PaintImage { id: image_id(width, height, &rgba), name: clean_image_name(name), width, height, rgba: ImageBytes(rgba) })
    }

    /// Whether the size is allowed and the pixels match it.
    pub fn has_pixels(&self) -> bool {
        image_size_ok(self.width, self.height) && self.rgba.0.len() == self.width as usize * self.height as usize * 4
    }

    pub fn heap_bytes(&self) -> usize {
        self.rgba.0.len() + self.name.len()
    }

    fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        let o = (y as usize * self.width as usize + x as usize) * 4;
        match self.rgba.0.get(o..o + 4) {
            Some(p) => [f32::from(p[0]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[2]) / 255.0, f32::from(p[3]) / 255.0],
            None => [0.0; 4],
        }
    }

    /// The colour at image point `(x, y)` (pixels from the top-left corner), bilinear between
    /// pixel centres and held at the edges, as 0 to 1 numbers (sRGB colour, alpha); `None` outside
    /// the image.
    pub fn sample(&self, x: f32, y: f32) -> Option<[f32; 4]> {
        let (w, h) = (self.width as f32, self.height as f32);
        if !(x.is_finite() && y.is_finite()) || x < 0.0 || y < 0.0 || x > w || y > h || !self.has_pixels() {
            return None;
        }
        let fx = (x - 0.5).clamp(0.0, w - 1.0);
        let fy = (y - 0.5).clamp(0.0, h - 1.0);
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let (a, b, c, d) = (self.pixel(x0, y0), self.pixel(x1, y0), self.pixel(x0, y1), self.pixel(x1, y1));
        let mut out = [0.0; 4];
        for (k, o) in out.iter_mut().enumerate() {
            let top = a[k] + (b[k] - a[k]) * tx;
            let bottom = c[k] + (d[k] - c[k]) * tx;
            *o = (top + (bottom - top) * ty).clamp(0.0, 1.0);
        }
        Some(out)
    }
}

/// `width × height` RGBA pixels made small enough for a projection image (a box filter), or as
/// they are when they already fit. `None` when the pixels do not match the size.
pub fn fit_image(width: u32, height: u32, rgba: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return None;
    }
    if image_size_ok(width, height) {
        return Some((width, height, rgba.to_vec()));
    }
    let by_side = f64::from(MAX_IMAGE_SIDE) / f64::from(width.max(height));
    let by_area = (MAX_IMAGE_PIXELS as f64 / (f64::from(width) * f64::from(height))).sqrt();
    let k = by_side.min(by_area).min(1.0);
    let w = ((f64::from(width) * k).floor() as u32).clamp(1, MAX_IMAGE_SIDE);
    let h = ((f64::from(height) * k).floor() as u32).clamp(1, MAX_IMAGE_SIDE);
    let span = |i: u32, out: u32, src: u32| -> (u32, u32) {
        let a = (u64::from(i) * u64::from(src) / u64::from(out)) as u32;
        let b = (u64::from(i + 1) * u64::from(src)).div_ceil(u64::from(out)) as u32;
        (a.min(src - 1), b.max(a + 1).min(src))
    };
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        let (y0, y1) = span(y, h, height);
        for x in 0..w {
            let (x0, x1) = span(x, w, width);
            let mut acc = [0u64; 4];
            let mut n = 0u64;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let o = (sy as usize * width as usize + sx as usize) * 4;
                    if let Some(p) = rgba.get(o..o + 4) {
                        for (a, v) in acc.iter_mut().zip(p) {
                            *a += u64::from(*v);
                        }
                        n += 1;
                    }
                }
            }
            let n = n.max(1);
            out.extend(acc.iter().map(|a| ((a + n / 2) / n).min(255) as u8));
        }
    }
    Some((w, h, out))
}

/// Where the picture sits on the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    /// The picture's centre, in viewport units from the top-left corner (x right, y down).
    pub center: [f32; 2],
    /// Viewport units per image pixel.
    pub scale: f32,
    /// The turn in degrees, clockwise on the screen.
    #[serde(default)]
    pub rotation: f32,
}

impl Default for Overlay {
    fn default() -> Overlay {
        Overlay { center: [0.0, 0.0], scale: 1.0, rotation: 0.0 }
    }
}

impl Overlay {
    /// Finite numbers in range.
    pub fn is_valid(&self) -> bool {
        self.center.iter().all(|c| c.is_finite() && c.abs() <= MAX_OFFSET)
            && self.scale.is_finite()
            && (MIN_SCALE..=MAX_SCALE).contains(&self.scale)
            && self.rotation.is_finite()
    }

    /// This overlay with every number made valid (non-finite ones replaced by the default).
    pub fn sanitized(self) -> Overlay {
        let c = |v: f32| if v.is_finite() { v.clamp(-MAX_OFFSET, MAX_OFFSET) } else { 0.0 };
        Overlay {
            center: [c(self.center[0]), c(self.center[1])],
            scale: if self.scale.is_finite() { self.scale.clamp(MIN_SCALE, MAX_SCALE) } else { 1.0 },
            rotation: if self.rotation.is_finite() { self.rotation.rem_euclid(360.0) } else { 0.0 },
        }
    }

    fn sin_cos(&self) -> (f32, f32) {
        self.rotation.rem_euclid(360.0).to_radians().sin_cos()
    }

    /// The viewport point of image point `p` (pixels from the image's top-left corner) for an
    /// image of `width × height` pixels.
    pub fn to_view(&self, width: u32, height: u32, p: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.sin_cos();
        let d = Vec2::new(p[0] - width as f32 * 0.5, p[1] - height as f32 * 0.5) * self.scale;
        [self.center[0] + c * d.x - s * d.y, self.center[1] + s * d.x + c * d.y]
    }

    /// The image point under viewport point `v`.
    pub fn to_image(&self, width: u32, height: u32, v: [f32; 2]) -> [f32; 2] {
        let (s, c) = self.sin_cos();
        let d = Vec2::new(v[0] - self.center[0], v[1] - self.center[1]);
        let r = Vec2::new(c * d.x + s * d.y, -s * d.x + c * d.y) / self.scale;
        [r.x + width as f32 * 0.5, r.y + height as f32 * 0.5]
    }

    /// The viewport points of the image's corners: top-left, top-right, bottom-right,
    /// bottom-left.
    pub fn corners(&self, width: u32, height: u32) -> [[f32; 2]; 4] {
        let (w, h) = (width as f32, height as f32);
        [
            self.to_view(width, height, [0.0, 0.0]),
            self.to_view(width, height, [w, 0.0]),
            self.to_view(width, height, [w, h]),
            self.to_view(width, height, [0.0, h]),
        ]
    }
}

/// What the projected picture does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMode {
    /// Paint the picture's colour (for scalar channels, its brightness), covering by its alpha.
    #[default]
    Image,
    /// Paint the brush's value where the picture is light.
    Stencil,
    /// Paint the brush's value where the picture is dark.
    InvertedStencil,
}

/// A projection as commands store it: everything needed to paint it again without the live view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    /// The projection image's id.
    pub image: u64,
    /// The object's space to clip space (projection × view × the object's world matrix),
    /// column-major; the perspective divide gives x and y from -1 to 1 across the viewport (y up).
    pub clip: [f32; 16],
    /// The viewport's width and height, in the units of the overlay.
    pub viewport: [f32; 2],
    pub overlay: Overlay,
    #[serde(default)]
    pub mode: ProjectMode,
    /// Skip points hidden behind the object's own surface.
    #[serde(default)]
    pub occlude: bool,
}

/// One triangle placed in a tile: its index and the whole-texture shift of its UV layout (for
/// triangles laid out past the texture's edge, which wrap).
#[derive(Clone, Copy, Debug)]
struct Inst {
    tri: u32,
    ox: i32,
    oy: i32,
}

/// Worked-out values of one texel: the weight before the stroke's mask and strength, and the
/// value to paint (linear).
type Texel = (f32, [f32; 3]);

/// Nearest depth of the mesh at each pixel of a small copy of the viewport.
struct Depth {
    w: u32,
    h: u32,
    z: Vec<f32>,
    /// Distance in the object's space within which a point still counts as the visible surface.
    bias: f32,
}

impl Depth {
    fn build(surface: &Surface, clip: &Mat4, viewport: Vec2) -> Result<Depth, OpError> {
        let k = (DEPTH_SIDE as f32 / viewport.x.max(viewport.y)).min(1.0);
        let w = ((viewport.x * k).ceil() as u32).clamp(1, DEPTH_SIDE);
        let h = ((viewport.y * k).ceil() as u32).clamp(1, DEPTH_SIDE);
        let mut z = vec![f32::INFINITY; w as usize * h as usize];
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let mut visits: u64 = 0;
        for tri in &surface.tris {
            lo = lo.min(tri.lo);
            hi = hi.max(tri.hi);
            let mut s = [Vec2::ZERO; 3];
            let mut d = [0.0f32; 3];
            let mut ok = true;
            for (i, p) in tri.p.iter().enumerate() {
                let c = *clip * p.extend(1.0);
                if c.w.is_nan() || c.w <= W_EPS {
                    ok = false;
                    break;
                }
                let n = c.truncate() / c.w;
                if !n.is_finite() {
                    ok = false;
                    break;
                }
                s[i] = Vec2::new((n.x * 0.5 + 0.5) * w as f32, (0.5 - n.y * 0.5) * h as f32);
                d[i] = n.z;
            }
            if !ok {
                continue;
            }
            let area = (s[1] - s[0]).perp_dot(s[2] - s[0]);
            if !area.is_finite() || area.abs() < 1e-12 {
                continue;
            }
            let bl = s[0].min(s[1]).min(s[2]);
            let bh = s[0].max(s[1]).max(s[2]);
            let x0 = (bl.x - 0.5).ceil().max(0.0);
            let y0 = (bl.y - 0.5).ceil().max(0.0);
            let x1 = (bh.x - 0.5).floor().min(w as f32 - 1.0);
            let y1 = (bh.y - 0.5).floor().min(h as f32 - 1.0);
            if x1 < x0 || y1 < y0 {
                continue;
            }
            let (x0, y0, x1, y1) = (x0 as u32, y0 as u32, x1 as u32, y1 as u32);
            visits = visits.saturating_add(u64::from(x1 - x0 + 1) * u64::from(y1 - y0 + 1));
            if visits > MAX_VISITS {
                return Err(OpError::Invalid("the mesh covers too much of the view to test what is hidden; turn off skipping hidden surfaces".into()));
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let b0 = (s[2] - s[1]).perp_dot(q - s[1]) / area;
                    let b1 = (s[0] - s[2]).perp_dot(q - s[2]) / area;
                    let b2 = 1.0 - b0 - b1;
                    if b0 < -1e-5 || b1 < -1e-5 || b2 < -1e-5 {
                        continue;
                    }
                    let depth = d[0] * b0 + d[1] * b1 + d[2] * b2;
                    if let Some(slot) = z.get_mut(y as usize * w as usize + x as usize)
                        && depth < *slot
                    {
                        *slot = depth;
                    }
                }
            }
        }
        let diag = if lo.is_finite() && hi.is_finite() { (hi - lo).length() } else { 1.0 };
        Ok(Depth { w, h, z, bias: (diag * 0.005).max(1e-6) })
    }

    /// Whether the point `p` (object space) at normalised device point `ndc` lies behind the
    /// nearest surface by more than the bias (and about three depth pixels).
    fn hidden(&self, p: Vec3, ndc: Vec3, inv: &Mat4) -> bool {
        let bx = (ndc.x * 0.5 + 0.5) * self.w as f32;
        let by = (0.5 - ndc.y * 0.5) * self.h as f32;
        if !(bx >= 0.0 && by >= 0.0 && bx < self.w as f32 && by < self.h as f32) {
            return false;
        }
        let Some(&near) = self.z.get(by as usize * self.w as usize + bx as usize) else { return false };
        if near.is_nan() || near >= ndc.z {
            return false;
        }
        let q = inv.project_point3(Vec3::new(ndc.x, ndc.y, near));
        let pixel = inv.project_point3(Vec3::new(ndc.x + 2.0 / self.w as f32, ndc.y, ndc.z)).distance(p);
        let gap = p.distance(q);
        gap.is_finite() && gap > self.bias + 3.0 * if pixel.is_finite() { pixel } else { 0.0 }
    }
}

/// A projection made ready for one surface: the picture, the view, which triangles face it and
/// which tiles each reaches.
pub struct Projector {
    image: PaintImage,
    clip: Mat4,
    inv: Mat4,
    viewport: Vec2,
    overlay: Overlay,
    mode: ProjectMode,
    channel: Channel,
    value: [f32; 3],
    side: u32,
    tris: usize,
    bins: HashMap<u32, Vec<Inst>>,
    depth: Option<Depth>,
    cache: Option<HashMap<u32, Arc<Vec<Texel>>>>,
    visits: u64,
}

impl Projector {
    /// Check `projection` against `image` and get ready to paint `surface`'s texels of `channel`;
    /// `value` is the brush's value (linear) for the stencil modes.
    pub fn new(image: &PaintImage, projection: &Projection, surface: &Surface, channel: Channel, value: [f32; 3]) -> Result<Projector, OpError> {
        if image.id != projection.image {
            return Err(OpError::Invalid("the projection names another image".into()));
        }
        if !image.has_pixels() {
            return Err(OpError::Invalid("the projection image has no pixels".into()));
        }
        let [vw, vh] = projection.viewport;
        if !(vw.is_finite() && vh.is_finite() && (1.0..=MAX_VIEWPORT).contains(&vw) && (1.0..=MAX_VIEWPORT).contains(&vh)) {
            return Err(OpError::Invalid(format!("the viewport is 1 to {MAX_VIEWPORT} units on a side")));
        }
        if !projection.overlay.is_valid() {
            return Err(OpError::Invalid(format!(
                "the image's place must be finite numbers, its scale {MIN_SCALE} to {MAX_SCALE} and its centre within {MAX_OFFSET} of the view"
            )));
        }
        if !projection.clip.iter().all(|v| v.is_finite()) {
            return Err(OpError::Invalid("the view matrix must be finite numbers".into()));
        }
        let clip = Mat4::from_cols_array(&projection.clip);
        let det = clip.determinant();
        if !det.is_finite() || det.abs() < 1e-30 {
            return Err(OpError::Invalid("the view matrix cannot be inverted".into()));
        }
        let inv = clip.inverse();
        if !inv.to_cols_array().iter().all(|v| v.is_finite()) {
            return Err(OpError::Invalid("the view matrix cannot be inverted".into()));
        }
        if !value.iter().all(|v| v.is_finite()) {
            return Err(OpError::Invalid("the value must be numbers".into()));
        }
        let side = surface.side();
        // Which triangles face the view: the view ray through the centroid against the normal.
        let mut bins: HashMap<u32, Vec<Inst>> = HashMap::new();
        let mut entries = 0usize;
        let across = side.div_ceil(TILE);
        for (i, tri) in surface.tris.iter().enumerate() {
            let centre = (tri.p[0] + tri.p[1] + tri.p[2]) / 3.0;
            let c = clip * centre.extend(1.0);
            if c.w.is_nan() || c.w <= W_EPS {
                continue;
            }
            let n = c.truncate() / c.w;
            let ray = inv.project_point3(Vec3::new(n.x, n.y, 1.0)) - inv.project_point3(Vec3::new(n.x, n.y, 0.0));
            let ray = ray.normalize_or_zero();
            if ray == Vec3::ZERO || !ray.is_finite() || tri.normal.dot(ray) > -FACING_MIN {
                continue;
            }
            // The texel box the triangle reaches (with padding), and the texture copies it spans.
            let tlo = tri.t[0].min(tri.t[1]).min(tri.t[2]) - Vec2::splat(PAD + 0.5);
            let thi = tri.t[0].max(tri.t[1]).max(tri.t[2]) + Vec2::splat(PAD + 0.5);
            if !(tlo.is_finite() && thi.is_finite()) {
                continue;
            }
            let x0 = ((tlo.x - 0.5).ceil() as i64).clamp(-(1 << 40), 1 << 40);
            let x1 = ((thi.x - 0.5).floor() as i64).clamp(-(1 << 40), 1 << 40);
            let y0 = ((tlo.y - 0.5).ceil() as i64).clamp(-(1 << 40), 1 << 40);
            let y1 = ((thi.y - 0.5).floor() as i64).clamp(-(1 << 40), 1 << 40);
            if x1 < x0 || y1 < y0 {
                continue;
            }
            let side64 = i64::from(side);
            let (ox0, oy0) = (x0.div_euclid(side64), y0.div_euclid(side64));
            let ox1 = x1.div_euclid(side64).min(ox0 + 2);
            let oy1 = y1.div_euclid(side64).min(oy0 + 2);
            for oy in oy0..=oy1 {
                for ox in ox0..=ox1 {
                    let lx0 = (x0 - ox * side64).max(0);
                    let lx1 = (x1 - ox * side64).min(side64 - 1);
                    let ly0 = (y0 - oy * side64).max(0);
                    let ly1 = (y1 - oy * side64).min(side64 - 1);
                    if lx1 < lx0 || ly1 < ly0 {
                        continue;
                    }
                    let (Ok(oxi), Ok(oyi)) = (i32::try_from(ox), i32::try_from(oy)) else { continue };
                    let t = (lx0 as u32 / TILE, lx1 as u32 / TILE, ly0 as u32 / TILE, ly1 as u32 / TILE);
                    for ty in t.2..=t.3 {
                        for tx in t.0..=t.1 {
                            entries += 1;
                            if entries > MAX_BIN_ENTRIES {
                                return Err(OpError::Invalid("the mesh has too many triangles for this texture size to project onto".into()));
                            }
                            bins.entry(ty * across + tx).or_default().push(Inst { tri: i as u32, ox: oxi, oy: oyi });
                        }
                    }
                }
            }
        }
        let viewport = Vec2::new(vw, vh);
        let depth = if projection.occlude { Some(Depth::build(surface, &clip, viewport)?) } else { None };
        Ok(Projector {
            image: image.clone(),
            clip,
            inv,
            viewport,
            overlay: projection.overlay,
            mode: projection.mode,
            channel,
            value: value.map(|v| v.clamp(0.0, 1.0)),
            side,
            tris: surface.tris.len(),
            bins,
            depth,
            cache: None,
            visits: 0,
        })
    }

    /// Keep the worked-out tiles between calls to [`Projector::paint`] (a stroke's preview paints
    /// the same tiles again with each dab). The result does not change.
    pub fn keep_tiles(&mut self) {
        self.cache.get_or_insert_with(HashMap::new);
    }

    /// Tiles some facing triangle reaches.
    pub fn tile_count(&self) -> usize {
        self.bins.len()
    }

    /// The weight and value the picture gives the surface point `p`, when it is seen.
    fn texel(&self, p: Vec3) -> Option<Texel> {
        let c = self.clip * p.extend(1.0);
        if c.w.is_nan() || c.w <= W_EPS {
            return None;
        }
        let ndc = c.truncate() / c.w;
        if !ndc.is_finite() {
            return None;
        }
        let v = [(ndc.x * 0.5 + 0.5) * self.viewport.x, (0.5 - ndc.y * 0.5) * self.viewport.y];
        if v[0] < 0.0 || v[1] < 0.0 || v[0] > self.viewport.x || v[1] > self.viewport.y {
            return None;
        }
        let i = self.overlay.to_image(self.image.width, self.image.height, v);
        let s = self.image.sample(i[0], i[1])?;
        if self.depth.as_ref().is_some_and(|d| d.hidden(p, ndc, &self.inv)) {
            return None;
        }
        let lum = (0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2]).clamp(0.0, 1.0);
        Some(match self.mode {
            ProjectMode::Image => {
                let value = if self.channel.is_colour() { [srgb_to_linear_f(s[0]), srgb_to_linear_f(s[1]), srgb_to_linear_f(s[2])] } else { [lum; 3] };
                (s[3], value)
            }
            ProjectMode::Stencil => (lum * s[3], self.value),
            ProjectMode::InvertedStencil => ((1.0 - lum) * s[3], self.value),
        })
    }

    /// The worked-out texels of tile `t`: for each, the triangle that gives it the most weight.
    fn tile_values(&mut self, surface: &Surface, t: u32) -> Result<Arc<Vec<Texel>>, OpError> {
        if let Some(v) = self.cache.as_ref().and_then(|c| c.get(&t)) {
            return Ok(v.clone());
        }
        let mut best: Vec<Texel> = vec![(0.0, [0.0; 3]); (TILE * TILE) as usize];
        let across = self.side.div_ceil(TILE);
        let (x0, y0) = (i64::from(t % across * TILE), i64::from(t / across * TILE));
        let x1 = (x0 + i64::from(TILE)).min(i64::from(self.side)) - 1;
        let y1 = (y0 + i64::from(TILE)).min(i64::from(self.side)) - 1;
        let s = self.side as f32;
        let mut visits = self.visits;
        let empty = Vec::new();
        let list = self.bins.get(&t).unwrap_or(&empty);
        for inst in list {
            let Some(tri) = surface.tris.get(inst.tri as usize) else { continue };
            let shift = Vec2::new(inst.ox as f32 * s, inst.oy as f32 * s);
            let ts = [tri.t[0] - shift, tri.t[1] - shift, tri.t[2] - shift];
            let tlo = ts[0].min(ts[1]).min(ts[2]) - Vec2::splat(PAD + 0.5);
            let thi = ts[0].max(ts[1]).max(ts[2]) + Vec2::splat(PAD + 0.5);
            let ax0 = ((tlo.x - 0.5).ceil() as i64).max(x0);
            let ax1 = ((thi.x - 0.5).floor() as i64).min(x1);
            let ay0 = ((tlo.y - 0.5).ceil() as i64).max(y0);
            let ay1 = ((thi.y - 0.5).floor() as i64).min(y1);
            if ax1 < ax0 || ay1 < ay0 {
                continue;
            }
            visits = visits.saturating_add(((ax1 - ax0 + 1) * (ay1 - ay0 + 1)) as u64);
            if visits > MAX_VISITS {
                return Err(OpError::Invalid("the projection reaches too many texels; use a smaller texture".into()));
            }
            let edges = Edges::new(&ts);
            let wrapped = inst.ox != 0 || inst.oy != 0;
            for y in ay0..=ay1 {
                for x in ax0..=ax1 {
                    let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let Some(b) = edges.weights(q) else { continue };
                    // Padding stays on this side of the texture's edge, as the brush keeps it.
                    if wrapped && b.iter().any(|v| *v < 0.0) {
                        continue;
                    }
                    let pos = tri.p[0] * b[0] + tri.p[1] * b[1] + tri.p[2] * b[2];
                    let Some((w, value)) = self.texel(pos) else { continue };
                    let o = ((y - y0) * i64::from(TILE) + (x - x0)) as usize;
                    if let Some(slot) = best.get_mut(o)
                        && w > slot.0
                    {
                        *slot = (w, value);
                    }
                }
            }
        }
        self.visits = visits;
        let v = Arc::new(best);
        if let Some(c) = self.cache.as_mut()
            && c.len() < MAX_CACHE_TILES
        {
            c.insert(t, v.clone());
        }
        Ok(v)
    }

    /// `before` with the projection mixed in at `strength` (0 to 1): over every texel the picture
    /// reaches, or, with `mask`, weighed by the stroke's mask where it reaches. Tiles the
    /// projection does not change stay shared with `before`.
    pub fn paint(&mut self, surface: &Surface, before: &Tiles, strength: f32, mask: Option<&Mask>) -> Result<Tiles, OpError> {
        if surface.side() != self.side || surface.tris.len() != self.tris || before.side() != self.side || mask.is_some_and(|m| m.side() != self.side) {
            return Err(OpError::Invalid("the surface, the layer and the projection differ in size".into()));
        }
        if !strength.is_finite() {
            return Err(OpError::Invalid("the strength must be a number".into()));
        }
        let strength = strength.clamp(0.0, 1.0);
        let mut keys: Vec<u32> = self.bins.keys().copied().collect();
        keys.sort_unstable();
        if let Some(m) = mask {
            keys.retain(|t| m.reaches(*t));
        }
        let across = self.side.div_ceil(TILE);
        let mut out = before.clone();
        for t in keys {
            let values = self.tile_values(surface, t)?;
            let (x0, y0) = (t % across * TILE, t / across * TILE);
            let Some(slot) = out.slot_mut(t as usize) else { continue };
            let mut bytes = match slot.as_ref() {
                Some(b) => (**b).clone(),
                None => vec![0u8; TILE_BYTES],
            };
            let mut changed = false;
            for (o, (px, (w, value))) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values.iter()).enumerate() {
                if *w <= 0.0 {
                    continue;
                }
                let m = match mask {
                    Some(m) => {
                        let (x, y) = (x0 + o as u32 % TILE, y0 + o as u32 / TILE);
                        if x >= self.side || y >= self.side { 0.0 } else { m.get(x, y) }
                    }
                    None => 1.0,
                };
                let w = (*w * m * strength).min(1.0);
                if w.is_nan() || w < MIN_WEIGHT {
                    continue;
                }
                mix(px, self.channel, w, *value, false);
                changed = true;
            }
            if changed {
                *slot = if bytes.as_chunks::<4>().0.iter().all(|p| p[3] == 0) { None } else { Some(Arc::new(bytes)) };
            }
        }
        Ok(out)
    }
}

/// sRGB (0 to 1) to linear (IEC 61966-2-1).
fn srgb_to_linear_f(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
