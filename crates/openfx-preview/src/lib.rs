//! Preview pictures for the effect engines (smoke, fire, water, plants): enough of a renderer to
//! look at a result without the application.
//!
//! - [`Image`]: linear RGB pixels, saved as an 8-bit PNG (tone-mapped, sRGB-encoded). The PNG is
//!   written from the PNG and zlib specifications with stored (uncompressed) blocks, so there is
//!   no codec dependency.
//! - [`draw_mesh`]: z-buffered triangles with per-pixel normals, one sun, a sky and ground
//!   ambient term, and back-lighting for thin leaves.
//! - [`draw_volume`]: a ray-marched density grid lit by the sun through the volume (with the
//!   octave approximation of multiple scattering of Wrenninge, Kulla and Lundqvist, "Oz: the
//!   great and volumetric", 2013), with emission from a temperature and a flame grid.
//!
//! These pictures are for judging shape, motion and colour quickly. The application's path
//! tracer is the reference for final images.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::path::Path;

use glam::{Mat4, Vec3, Vec4};
use rayon::prelude::*;

/// Longest side of a picture.
pub const MAX_SIDE: usize = 8192;
/// Most steps one ray takes through a volume.
pub const MAX_MARCH_STEPS: usize = 2048;

/// A picture in linear RGB, rows top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Vec3>,
}

impl Image {
    /// A picture of `width` × `height` pixels (each 1 to [`MAX_SIDE`]) filled with `fill`.
    pub fn new(width: usize, height: usize, fill: Vec3) -> Image {
        let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
        Image { width, height, pixels: vec![fill; width * height] }
    }

    pub fn get(&self, x: usize, y: usize) -> Vec3 {
        if x < self.width { self.pixels.get(y * self.width + x).copied().unwrap_or(Vec3::ZERO) } else { Vec3::ZERO }
    }

    pub fn put(&mut self, x: usize, y: usize, c: Vec3) {
        if x < self.width
            && let Some(p) = self.pixels.get_mut(y * self.width + x)
        {
            *p = c;
        }
    }

    /// Copy `other` into this picture with its top-left corner at `(x, y)`; what falls outside is dropped.
    pub fn blit(&mut self, other: &Image, x: usize, y: usize) {
        for row in 0..other.height {
            for col in 0..other.width {
                self.put(x + col, y + row, other.get(col, row));
            }
        }
    }

    /// The picture as 8-bit sRGB bytes, three per pixel: tone-mapped (the extended curve of
    /// Reinhard et al., "Photographic Tone Reproduction for Digital Images", 2002, per channel,
    /// white at 6) and encoded with the sRGB transfer function.
    pub fn to_rgb8(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 3);
        for p in &self.pixels {
            for c in p.to_array() {
                out.push(encode(c));
            }
        }
        out
    }

    /// Save as a PNG file (8-bit RGB).
    pub fn save_png(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, png_bytes(self.width, self.height, &self.to_rgb8()))
    }
}

/// Several pictures side by side, `columns` per row, on a dark background.
pub fn sheet(images: &[Image], columns: usize) -> Image {
    let columns = columns.clamp(1, 16);
    let (cw, ch) = images.iter().fold((1, 1), |(w, h), i| (w.max(i.width), h.max(i.height)));
    let rows = images.len().div_ceil(columns).max(1);
    let mut out = Image::new(cw * columns.min(images.len().max(1)), ch * rows, Vec3::splat(0.02));
    for (n, image) in images.iter().enumerate() {
        out.blit(image, (n % columns) * cw, (n / columns) * ch);
    }
    out
}

const WHITE: f32 = 6.0;

fn encode(c: f32) -> u8 {
    let c = if c.is_finite() { c.max(0.0) } else { 0.0 };
    let mapped = (c * (1.0 + c / (WHITE * WHITE)) / (1.0 + c)).clamp(0.0, 1.0);
    let srgb = if mapped <= 0.003_130_8 { 12.92 * mapped } else { 1.055 * mapped.powf(1.0 / 2.4) - 0.055 };
    (srgb * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (n, slot) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    table
}

fn chunk(out: &mut Vec<u8>, table: &[u32; 256], kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = 0xFFFF_FFFFu32;
    for b in kind.iter().chain(data) {
        crc = table[((crc ^ u32::from(*b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&(crc ^ 0xFFFF_FFFF).to_be_bytes());
}

/// A PNG file of `width` × `height` 8-bit RGB pixels (`rgb` holds three bytes per pixel, rows top
/// to bottom; missing bytes are black).
pub fn png_bytes(width: usize, height: usize, rgb: &[u8]) -> Vec<u8> {
    let (width, height) = (width.clamp(1, MAX_SIDE), height.clamp(1, MAX_SIDE));
    let stride = width * 3;
    // Each row: filter type 0 (none), then the pixels.
    let mut raw = Vec::with_capacity((stride + 1) * height);
    for y in 0..height {
        raw.push(0u8);
        let row = rgb.get(y * stride..(y + 1) * stride).unwrap_or(&[]);
        raw.extend_from_slice(row);
        raw.resize(raw.len() + stride - row.len(), 0);
    }
    // zlib: a header, stored deflate blocks of at most 65535 bytes, the Adler-32 of the data.
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let blocks = raw.len().div_ceil(65535);
    for (n, block) in raw.chunks(65535).enumerate() {
        z.push(u8::from(n + 1 == blocks));
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let table = crc_table();
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&(width as u32).to_be_bytes());
    header.extend_from_slice(&(height as u32).to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, &table, *b"IHDR", &header);
    chunk(&mut out, &table, *b"IDAT", &z);
    chunk(&mut out, &table, *b"IEND", &[]);
    out
}

/// A pinhole camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    /// Vertical field of view, degrees.
    pub fov_y_deg: f32,
}

impl Camera {
    fn basis(&self) -> (Vec3, Vec3, Vec3, f32) {
        let forward = (self.target - self.eye).try_normalize().unwrap_or(Vec3::NEG_Z);
        let right = forward.cross(self.up).try_normalize().unwrap_or_else(|| forward.any_orthonormal_vector());
        let up = right.cross(forward);
        let tan = (self.fov_y_deg.clamp(1.0, 170.0).to_radians() * 0.5).tan();
        (forward, right, up, tan)
    }

    /// The ray through the picture at `(u, v)`, both 0 to 1 with `v` down: its origin and unit direction.
    pub fn ray(&self, u: f32, v: f32, aspect: f32) -> (Vec3, Vec3) {
        let (forward, right, up, tan) = self.basis();
        let dir = forward + right * ((2.0 * u - 1.0) * tan * aspect) + up * ((1.0 - 2.0 * v) * tan);
        (self.eye, dir.try_normalize().unwrap_or(forward))
    }

    /// Where a world point lands: `x` and `y` are within `-w..=w` when it is inside a picture of
    /// this aspect ratio (width over height, `y` up), and `w` is its distance along the view.
    pub fn project(&self, p: Vec3, aspect: f32) -> Vec4 {
        let (forward, right, up, tan) = self.basis();
        let rel = p - self.eye;
        Vec4::new(rel.dot(right) / (tan * aspect.max(1e-3)), rel.dot(up) / tan, 0.0, rel.dot(forward))
    }
}

/// A picture with, per pixel, the distance from the eye to what is drawn there (infinite for
/// the background).
#[derive(Clone, Debug)]
pub struct Frame {
    pub image: Image,
    pub depth: Vec<f32>,
}

impl Frame {
    pub fn new(width: usize, height: usize) -> Frame {
        let image = Image::new(width, height, Vec3::ZERO);
        let depth = vec![f32::INFINITY; image.pixels.len()];
        Frame { image, depth }
    }

    /// Fill the background with a gradient from `zenith` at the top to `horizon` at the bottom.
    pub fn sky(&mut self, horizon: Vec3, zenith: Vec3) {
        let (w, h) = (self.image.width, self.image.height);
        for y in 0..h {
            let t = y as f32 / (h.max(2) - 1) as f32;
            let c = zenith.lerp(horizon, t * t);
            for x in 0..w {
                if self.depth.get(y * w + x).is_some_and(|d| d.is_infinite()) {
                    self.image.put(x, y, c);
                }
            }
        }
    }
}

/// One sun and the light of the sky and the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// From a surface toward the sun.
    pub dir_to_light: Vec3,
    pub color: Vec3,
    /// Light arriving from above and from below.
    pub ambient_sky: Vec3,
    pub ambient_ground: Vec3,
}

impl Default for Light {
    fn default() -> Self {
        Light {
            dir_to_light: Vec3::new(-0.5, 0.8, 0.35),
            color: Vec3::splat(2.6),
            ambient_sky: Vec3::new(0.32, 0.4, 0.55),
            ambient_ground: Vec3::new(0.12, 0.1, 0.08),
        }
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    world: Vec3,
    normal: Vec3,
    color: Vec3,
    clip: Vec4,
}

impl Vertex {
    fn lerp(&self, o: &Vertex, t: f32) -> Vertex {
        Vertex {
            world: self.world.lerp(o.world, t),
            normal: self.normal.lerp(o.normal, t),
            color: self.color.lerp(o.color, t),
            clip: self.clip.lerp(o.clip, t),
        }
    }
}

const NEAR_W: f32 = 0.05;

/// The part of a triangle in front of the camera (a triangle, a quad or nothing).
fn clip_near(tri: &[Vertex; 3]) -> Vec<Vertex> {
    let mut out = Vec::with_capacity(4);
    for i in 0..3 {
        let (a, b) = (&tri[i], &tri[(i + 1) % 3]);
        let (ia, ib) = (a.clip.w > NEAR_W, b.clip.w > NEAR_W);
        if ia {
            out.push(*a);
        }
        if ia != ib {
            let t = (NEAR_W - a.clip.w) / (b.clip.w - a.clip.w);
            if t.is_finite() {
                out.push(a.lerp(b, t.clamp(0.0, 1.0)));
            }
        }
    }
    out
}

struct Shade {
    eye: Vec3,
    to_light: Vec3,
    light: Light,
    base: Vec3,
    two_sided: bool,
    translucency: f32,
}

fn raster(frame: &mut Frame, tri: [Vertex; 3], face: Vec3, s: &Shade) {
    let (w, h) = (frame.image.width, frame.image.height);
    let screen = tri.map(|v| {
        let inv = 1.0 / v.clip.w;
        ((v.clip.x * inv * 0.5 + 0.5) * w as f32, (0.5 - v.clip.y * inv * 0.5) * h as f32, inv)
    });
    if !screen.iter().all(|p| p.0.is_finite() && p.1.is_finite() && p.2.is_finite()) {
        return;
    }
    let edge = |a: (f32, f32, f32), b: (f32, f32, f32), x: f32, y: f32| (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
    let area = edge(screen[0], screen[1], screen[2].0, screen[2].1);
    if area.abs() < 1e-9 {
        return;
    }
    let min_x = screen.iter().fold(f32::MAX, |m, p| m.min(p.0)).floor().max(0.0) as usize;
    let max_x = (screen.iter().fold(f32::MIN, |m, p| m.max(p.0)).ceil().max(0.0) as usize).min(w.saturating_sub(1));
    let min_y = screen.iter().fold(f32::MAX, |m, p| m.min(p.1)).floor().max(0.0) as usize;
    let max_y = (screen.iter().fold(f32::MIN, |m, p| m.max(p.1)).ceil().max(0.0) as usize).min(h.saturating_sub(1));
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
            let w0 = edge(screen[1], screen[2], cx, cy) / area;
            let w1 = edge(screen[2], screen[0], cx, cy) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            // Perspective-correct weights.
            let (a0, a1, a2) = (w0 * screen[0].2, w1 * screen[1].2, w2 * screen[2].2);
            let sum = a0 + a1 + a2;
            if sum <= 0.0 {
                continue;
            }
            let (b0, b1, b2) = (a0 / sum, a1 / sum, a2 / sum);
            let world = tri[0].world * b0 + tri[1].world * b1 + tri[2].world * b2;
            let dist = (world - s.eye).length();
            let at = py * w + px;
            let Some(depth) = frame.depth.get_mut(at) else { continue };
            if dist >= *depth || dist.is_nan() {
                continue;
            }
            let mut n = (tri[0].normal * b0 + tri[1].normal * b1 + tri[2].normal * b2).try_normalize().unwrap_or(face);
            let view = (s.eye - world).try_normalize().unwrap_or(Vec3::Y);
            if s.two_sided && n.dot(view) < 0.0 {
                n = -n;
            }
            let towards = n.dot(s.to_light);
            let direct = towards.max(0.0) + (-towards).max(0.0) * s.translucency;
            let ambient = s.light.ambient_ground.lerp(s.light.ambient_sky, n.y * 0.5 + 0.5);
            let tint = tri[0].color * b0 + tri[1].color * b1 + tri[2].color * b2;
            *depth = dist;
            if let Some(p) = frame.image.pixels.get_mut(at) {
                *p = s.base * tint * (s.light.color * direct + ambient);
            }
        }
    }
}

/// Draw triangles into `frame`: z-buffered, with per-pixel normals, Lambert shading from the
/// sun, sky and ground ambient light, and for `translucency` above zero light coming through
/// from behind (leaves). `colors` tints `base` per vertex. Vertices are placed by `xf`.
/// Triangles that name a missing vertex are skipped.
pub fn draw_mesh(
    frame: &mut Frame,
    cam: &Camera,
    light: &Light,
    xf: Mat4,
    positions: &[Vec3],
    normals: &[Vec3],
    colors: Option<&[Vec3]>,
    indices: &[u32],
    base: Vec3,
    two_sided: bool,
    translucency: f32,
) {
    let (w, h) = (frame.image.width, frame.image.height);
    let aspect = w as f32 / h.max(1) as f32;
    let normal_xf = xf.inverse().transpose();
    let shade = Shade {
        eye: cam.eye,
        to_light: light.dir_to_light.try_normalize().unwrap_or(Vec3::Y),
        light: *light,
        base,
        two_sided,
        translucency: if translucency.is_finite() { translucency.clamp(0.0, 1.0) } else { 0.0 },
    };
    for t in indices.as_chunks::<3>().0 {
        let corner = |i: u32| -> Option<Vertex> {
            let i = i as usize;
            let world = xf.transform_point3(*positions.get(i)?);
            if !world.is_finite() {
                return None;
            }
            let normal = normals.get(i).map(|n| normal_xf.transform_vector3(*n)).unwrap_or(Vec3::ZERO);
            let color = colors.and_then(|c| c.get(i)).copied().unwrap_or(Vec3::ONE);
            Some(Vertex { world, normal, color, clip: cam.project(world, aspect) })
        };
        let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else { continue };
        let face = (b.world - a.world).cross(c.world - a.world).try_normalize().unwrap_or(Vec3::Y);
        let poly = clip_near(&[a, b, c]);
        for k in 1..poly.len().saturating_sub(1) {
            raster(frame, [poly[0], poly[k], poly[k + 1]], face, &shade);
        }
    }
}

/// A density grid to draw: `dims` cells of side `cell` from the corner `origin`, x fastest.
pub struct Volume<'a> {
    pub dims: [usize; 3],
    pub origin: Vec3,
    pub cell: f32,
    /// Smoke per cell.
    pub density: &'a [f32],
    /// Kelvin per cell, if the gas glows.
    pub temperature: Option<&'a [f32]>,
    /// Flame per cell, if the gas glows.
    pub flame: Option<&'a [f32]>,
    /// Light lost per metre at density one.
    pub extinction: f32,
    /// Share of the lost light that is scattered rather than absorbed.
    pub albedo: Vec3,
    /// Light given off per metre at a temperature (kelvin) and a flame amount.
    pub emit: &'a (dyn Fn(f32, f32) -> Vec3 + Sync),
}

/// Trilinear sample of `f` at `p` in cell units (cell centres at halves), clamped to the grid.
fn sample(dims: [usize; 3], f: &[f32], p: Vec3) -> f32 {
    let max = Vec3::new(dims[0] as f32 - 1.0, dims[1] as f32 - 1.0, dims[2] as f32 - 1.0);
    let c = (p - Vec3::splat(0.5)).clamp(Vec3::ZERO, max.max(Vec3::ZERO));
    let (i0, j0, k0) = (c.x as usize, c.y as usize, c.z as usize);
    let (i1, j1, k1) = ((i0 + 1).min(dims[0] - 1), (j0 + 1).min(dims[1] - 1), (k0 + 1).min(dims[2] - 1));
    let (tx, ty, tz) = (c.x - i0 as f32, c.y - j0 as f32, c.z - k0 as f32);
    let at = |i: usize, j: usize, k: usize| f.get((k * dims[1] + j) * dims[0] + i).copied().unwrap_or(0.0);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(mix(at(i0, j0, k0), at(i1, j0, k0), tx), mix(at(i0, j1, k0), at(i1, j1, k0), tx), ty),
        mix(mix(at(i0, j0, k1), at(i1, j0, k1), tx), mix(at(i0, j1, k1), at(i1, j1, k1), tx), ty),
        tz,
    )
}

/// For every cell, the optical depth from its centre out of the grid along `dir` (cell units).
fn depth_grid(vol: &Volume<'_>, dir: Vec3) -> Vec<f32> {
    let [nx, ny, nz] = vol.dims;
    let hi = Vec3::new(nx as f32, ny as f32, nz as f32);
    let per_step = vol.extinction * vol.cell;
    let limit = (nx + ny + nz).min(MAX_MARCH_STEPS);
    let mut out = vec![0.0f32; nx * ny * nz];
    out.par_chunks_mut(nx.max(1)).enumerate().for_each(|(row, slots)| {
        let (j, k) = (row % ny, row / ny);
        for (i, slot) in slots.iter_mut().enumerate() {
            let mut p = Vec3::new(i as f32 + 0.5, j as f32 + 0.5, k as f32 + 0.5);
            let mut tau = 0.0;
            for _ in 0..limit {
                p += dir;
                if p.cmplt(Vec3::ZERO).any() || p.cmpgt(hi).any() || tau > 30.0 {
                    break;
                }
                tau += sample(vol.dims, vol.density, p).max(0.0) * per_step;
            }
            *slot = tau;
        }
    });
    out
}

/// Light that still arrives through an optical depth `tau`, counting light scattered more than
/// once: a sum of octaves, each with half the extinction and half the weight of the one before.
fn through(tau: f32) -> f32 {
    let (mut sum, mut weight, mut scale, mut total) = (0.0, 1.0, 1.0, 0.0);
    for _ in 0..4 {
        sum += weight * (-tau * scale).exp();
        total += weight;
        weight *= 0.5;
        scale *= 0.5;
    }
    sum / total
}

fn hash(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Draw a density grid over what is in `frame` already (in front of its depths): smoke lit by
/// the sun and the sky through the volume, and the glow of its flame. A volume whose grids do
/// not match its size is not drawn.
pub fn draw_volume(frame: &mut Frame, cam: &Camera, light: &Light, vol: &Volume<'_>) {
    let [nx, ny, nz] = vol.dims;
    let cells = nx.saturating_mul(ny).saturating_mul(nz);
    let fits = |g: Option<&[f32]>| g.is_none_or(|g| g.len() == cells);
    if cells == 0
        || vol.density.len() != cells
        || !fits(vol.temperature)
        || !fits(vol.flame)
        || vol.cell <= 0.0
        || !vol.cell.is_finite()
        || !vol.origin.is_finite()
    {
        return;
    }
    let to_light = light.dir_to_light.try_normalize().unwrap_or(Vec3::Y);
    let sun_depth = depth_grid(vol, to_light);
    let sky_depth = depth_grid(vol, Vec3::Y);
    let (w, h) = (frame.image.width, frame.image.height);
    let aspect = w as f32 / h.max(1) as f32;
    let lo = vol.origin;
    let hi = vol.origin + Vec3::new(nx as f32, ny as f32, nz as f32) * vol.cell;
    let step = vol.cell * 0.5;
    let depth = &frame.depth;
    frame.image.pixels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.iter_mut().enumerate() {
            let (origin, dir) = cam.ray((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32, aspect);
            // The slab test against the grid's box.
            let inv = dir.recip();
            let (t_a, t_b) = ((lo - origin) * inv, (hi - origin) * inv);
            let near = t_a.min(t_b).max_element().max(0.0);
            let far = t_a.max(t_b).min_element().min(depth.get(y * w + x).copied().unwrap_or(f32::INFINITY));
            if near >= far || near.is_nan() || far.is_nan() {
                continue;
            }
            let mut t = near + step * hash(x as u32, y as u32);
            let (mut seen, mut left) = (Vec3::ZERO, 1.0f32);
            for _ in 0..MAX_MARCH_STEPS {
                if t >= far || left < 0.003 {
                    break;
                }
                let p = (origin + dir * t - lo) / vol.cell;
                let d = sample(vol.dims, vol.density, p).max(0.0);
                let glow = match (vol.temperature, vol.flame) {
                    (Some(k), Some(f)) => {
                        let flame = sample(vol.dims, f, p);
                        if flame > 1e-4 { (vol.emit)(sample(vol.dims, k, p), flame) } else { Vec3::ZERO }
                    }
                    _ => Vec3::ZERO,
                };
                if d > 1e-5 || glow != Vec3::ZERO {
                    let sigma = d * vol.extinction;
                    let kept = (-sigma * step).exp();
                    let lit = light.color * through(sample(vol.dims, &sun_depth, p))
                        + light.ambient_sky * through(sample(vol.dims, &sky_depth, p))
                        + light.ambient_ground * 0.5;
                    seen += left * (vol.albedo * lit * (1.0 - kept) + glow * step);
                    left *= kept;
                }
                t += step;
            }
            if seen.is_finite() {
                *pixel = seen + *pixel * left;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_has_the_signature_the_size_and_a_valid_checksum() {
        let image = Image::new(3, 2, Vec3::new(1.0, 0.0, 0.0));
        let bytes = png_bytes(image.width, image.height, &image.to_rgb8());
        assert_eq!(&bytes[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&bytes[16..24], &[0, 0, 0, 3, 0, 0, 0, 2]);
        // The CRC of the empty IEND chunk is a known constant of the format.
        assert_eq!(&bytes[bytes.len() - 4..], &[0xAE, 0x42, 0x60, 0x82]);
    }

    #[test]
    fn a_triangle_in_front_of_the_camera_is_drawn_and_one_behind_is_not() {
        let cam = Camera { eye: Vec3::new(0.0, 0.0, 5.0), target: Vec3::ZERO, up: Vec3::Y, fov_y_deg: 40.0 };
        let positions = [Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let normals = [Vec3::Z; 3];
        let mut frame = Frame::new(64, 64);
        draw_mesh(&mut frame, &cam, &Light::default(), Mat4::IDENTITY, &positions, &normals, None, &[0, 1, 2], Vec3::ONE, true, 0.0);
        assert!(frame.depth[32 * 64 + 32].is_finite(), "the centre pixel is covered");
        assert!((frame.depth[32 * 64 + 32] - 5.0).abs() < 0.05);
        assert!(frame.depth[0].is_infinite(), "the corner is not");
        let mut behind = Frame::new(64, 64);
        draw_mesh(&mut behind, &cam, &Light::default(), Mat4::from_translation(Vec3::Z * 10.0), &positions, &normals, None, &[0, 1, 2], Vec3::ONE, true, 0.0);
        assert!(behind.depth.iter().all(|d| d.is_infinite()));
    }

    #[test]
    fn a_dense_volume_hides_the_background_and_an_empty_one_does_not() {
        let cam = Camera { eye: Vec3::new(0.5, 0.5, 4.0), target: Vec3::new(0.5, 0.5, 0.5), up: Vec3::Y, fov_y_deg: 30.0 };
        let none = |_: f32, _: f32| Vec3::ZERO;
        for (density, hidden) in [(0.0f32, false), (50.0, true)] {
            let grid = vec![density; 8 * 8 * 8];
            let vol = Volume {
                dims: [8, 8, 8],
                origin: Vec3::ZERO,
                cell: 0.125,
                density: &grid,
                temperature: None,
                flame: None,
                extinction: 4.0,
                albedo: Vec3::splat(0.9),
                emit: &none,
            };
            let mut frame = Frame::new(32, 32);
            frame.image.pixels.iter_mut().for_each(|p| *p = Vec3::new(0.0, 0.0, 9.0));
            draw_volume(&mut frame, &cam, &Light::default(), &vol);
            let centre = frame.image.get(16, 16);
            assert_eq!(centre.z < 4.0, hidden, "density {density}: {centre}");
        }
    }
}
