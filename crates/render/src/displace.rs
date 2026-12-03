//! Render-time displacement with adaptive subdivision.
//!
//! A surface whose material displaces it is split until its edges look short in the picture, then
//! every point is moved along the smooth normal by `(height − neutral height) × scale`, the height
//! read from the material's height map at the point's texture coordinates (bilinear), and the
//! shading normals are made again from the moved surface.
//!
//! The splitting is decided per edge, as in Reyes dicing (Cook, Carpenter and Catmull, "The Reyes
//! Image Rendering Architecture", SIGGRAPH 1987) and in crack-free adaptive tessellation in
//! general: whether an edge is halved depends only on its two end points (their size in the
//! picture and the edge's level), so the two triangles that share it always agree, and the new
//! point in its middle is made once and shared. A triangle with one, two or three halved edges is
//! cut into two, three or four, and the pieces are looked at again. Points that sit at the same
//! place are welded first, and a point's height is the mean over the texture coordinates its
//! corners have, so texture seams do not tear the surface either.
//!
//! The number of triangles is capped per object and per render. When the asked detail would go
//! over, the target edge length is doubled until it fits (at worst no splitting at all), and the
//! object is reported as capped instead of the render failing.

use std::collections::HashMap;

use craft_render_core::Camera as TraceCamera;
use craft_render_core::shapes::MeshData;
use craft_render_core::texture::Image;
use glam::{Mat4, Vec2, Vec3};
use modelcraft_scene::displacement::Displacement;

/// Most triangles one displaced object (or one instanced source) is split into.
pub const MAX_OBJECT_TRIANGLES: usize = 4_000_000;
/// Most displaced triangles in one render, instances counted one by one. Well under the path
/// tracer's own limit (`craft_render_core::scene::MAX_TRIANGLES`).
pub const MAX_TOTAL_TRIANGLES: usize = 24_000_000;
/// How often the target edge length is doubled before splitting is given up for the object.
const COARSER_TRIES: u32 = 12;

/// How long a world-space edge looks in the picture, from the render camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    eye: Vec3,
    /// World units one pixel covers at distance 1 (perspective) or anywhere (orthographic).
    per_pixel: f32,
    orthographic: bool,
}

impl View {
    /// The view of `camera` in a picture `picture_height` pixels high.
    pub fn new(camera: &TraceCamera, picture_height: u32) -> View {
        let rows = picture_height.max(1) as f32;
        match camera.ortho_height {
            Some(h) if h.is_finite() && h > 0.0 => View { eye: camera.eye, per_pixel: h / rows, orthographic: true },
            _ => {
                let fov = if camera.fov_y.is_finite() { camera.fov_y.clamp(1e-3, 3.1) } else { 0.8 };
                View { eye: camera.eye, per_pixel: 2.0 * (fov * 0.5).tan() / rows, orthographic: false }
            }
        }
    }

    /// The length of the edge `a`–`b` in pixels, measured where its middle is. An edge behind the
    /// camera is measured by its distance too, so reflections of it keep their detail.
    pub fn pixels(&self, a: Vec3, b: Vec3) -> f32 {
        let unit = if self.orthographic { self.per_pixel } else { self.per_pixel * ((a + b) * 0.5).distance(self.eye).max(1e-4) };
        a.distance(b) / unit.max(1e-12)
    }

    /// Distance from the eye, for choosing the nearest of several placements.
    pub fn distance(&self, p: Vec3) -> f32 {
        p.distance(self.eye)
    }
}

/// A displaced surface.
#[derive(Clone, Debug)]
pub struct Displaced {
    pub mesh: MeshData,
    /// The asked detail went over the triangle budget and was reduced.
    pub capped: bool,
    /// The target edge length that was used, in pixels (larger than asked when capped).
    pub edge_pixels: f32,
}

/// What displacement did in one export, for the render's report.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplacementReport {
    /// Objects (and instanced sources) that were displaced.
    pub objects: usize,
    /// Displaced triangles in the render, each instance counted.
    pub triangles: usize,
    /// Objects whose detail was reduced to stay under the triangle caps.
    pub capped: Vec<String>,
    /// Objects that ask for displacement but have no height map or no texture coordinates.
    pub skipped: Vec<String>,
}

impl DisplacementReport {
    /// True when a triangle cap reduced any object's detail.
    pub fn cap_hit(&self) -> bool {
        !self.capped.is_empty()
    }
}

/// One triangle while splitting: welded point indices, its corners' texture coordinates, and the
/// level of each edge (edge `i` runs from corner `i` to corner `i + 1`).
#[derive(Clone, Copy)]
struct Tri {
    v: [u32; 3],
    uv: [Vec2; 3],
    level: [u8; 3],
}

/// The splitting of one surface: the points (object space, their smooth normal and where they are
/// in the world) and the finished triangles.
struct Tess<'a> {
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    world_pos: Vec<Vec3>,
    middles: HashMap<(u32, u32), u32>,
    out: Vec<([u32; 3], [Vec2; 3])>,
    world: Mat4,
    view: &'a View,
    target: f32,
    max_level: u8,
}

/// The split asked for would make more triangles than the budget.
struct Overflow;

impl Tess<'_> {
    /// Whether the edge `a`–`b` at `level` is halved: a function of the edge alone.
    fn splits(&self, a: u32, b: u32, level: u8) -> bool {
        if level >= self.max_level {
            return false;
        }
        match (self.world_pos.get(a as usize), self.world_pos.get(b as usize)) {
            (Some(pa), Some(pb)) => self.view.pixels(*pa, *pb) > self.target,
            _ => false,
        }
    }

    /// The point in the middle of `a`–`b`, made once for both triangles that share the edge.
    fn middle(&mut self, a: u32, b: u32) -> u32 {
        let key = (a.min(b), a.max(b));
        if let Some(m) = self.middles.get(&key) {
            return *m;
        }
        let at = |v: &[Vec3], i: u32| v.get(i as usize).copied().unwrap_or(Vec3::ZERO);
        let (p0, p1) = (at(&self.pos, key.0), at(&self.pos, key.1));
        let (n0, n1) = (at(&self.nrm, key.0), at(&self.nrm, key.1));
        let p = (p0 + p1) * 0.5;
        self.pos.push(p);
        // Opposite normals fall back to the lower-numbered point's, the same from either side.
        self.nrm.push((n0 + n1).normalize_or(n0));
        self.world_pos.push(self.world.transform_point3(p));
        let id = (self.pos.len() - 1) as u32;
        self.middles.insert(key, id);
        id
    }

    fn length(&self, a: u32, b: u32) -> f32 {
        match (self.world_pos.get(a as usize), self.world_pos.get(b as usize)) {
            (Some(pa), Some(pb)) => pa.distance(*pb),
            _ => 0.0,
        }
    }

    /// Split every triangle until no edge asks for it, or fail when the result would pass `budget`.
    fn run(&mut self, start: &[Tri], budget: usize) -> Result<(), Overflow> {
        let mut stack: Vec<Tri> = start.iter().rev().copied().collect();
        while let Some(t) = stack.pop() {
            let flags = [0, 1, 2].map(|i| self.splits(t.v[i], t.v[(i + 1) % 3], t.level[i]));
            let count = flags.iter().filter(|f| **f).count();
            if count == 0 {
                if self.out.len() >= budget {
                    return Err(Overflow);
                }
                self.out.push((t.v, t.uv));
                continue;
            }
            // Turn the triangle so the cases below see one shape: one split on edge 0, two splits
            // on edges 0 and 1 (edge 2 kept).
            let r = match count {
                1 => flags.iter().position(|f| *f).unwrap_or(0),
                2 => (flags.iter().position(|f| !*f).unwrap_or(2) + 1) % 3,
                _ => 0,
            };
            let k = |i: usize| (i + r) % 3;
            let v = [t.v[k(0)], t.v[k(1)], t.v[k(2)]];
            let uv = [t.uv[k(0)], t.uv[k(1)], t.uv[k(2)]];
            let l = [t.level[k(0)], t.level[k(1)], t.level[k(2)]];
            let inner = l.iter().copied().max().unwrap_or(0).saturating_add(1);
            let up = |x: u8| x.saturating_add(1);
            // Points 0–2 are the corners, 3–5 the middles of edges 0, 1 and 2 (when split).
            let mut ids = [v[0], v[1], v[2], 0, 0, 0];
            let mut uvs = [uv[0], uv[1], uv[2], Vec2::ZERO, Vec2::ZERO, Vec2::ZERO];
            let split = [true, count >= 2, count == 3];
            for e in 0..3 {
                if split[e] {
                    ids[3 + e] = self.middle(v[e], v[(e + 1) % 3]);
                    uvs[3 + e] = (uv[e] + uv[(e + 1) % 3]) * 0.5;
                }
            }
            let child = |p: [usize; 3], level: [u8; 3]| Tri { v: p.map(|i| ids[i]), uv: p.map(|i| uvs[i]), level };
            match count {
                1 => {
                    stack.push(child([0, 3, 2], [up(l[0]), inner, l[2]]));
                    stack.push(child([3, 1, 2], [up(l[0]), l[1], inner]));
                }
                2 => {
                    stack.push(child([3, 1, 4], [up(l[0]), up(l[1]), inner]));
                    // The quad left over is cut along its shorter diagonal.
                    if self.length(ids[0], ids[4]) <= self.length(ids[3], ids[2]) {
                        stack.push(child([0, 3, 4], [up(l[0]), inner, inner]));
                        stack.push(child([0, 4, 2], [inner, up(l[1]), l[2]]));
                    } else {
                        stack.push(child([0, 3, 2], [up(l[0]), inner, l[2]]));
                        stack.push(child([3, 4, 2], [inner, up(l[1]), inner]));
                    }
                }
                _ => {
                    stack.push(child([0, 3, 5], [up(l[0]), inner, up(l[2])]));
                    stack.push(child([3, 1, 4], [up(l[0]), up(l[1]), inner]));
                    stack.push(child([5, 4, 2], [inner, up(l[1]), up(l[2])]));
                    stack.push(child([3, 4, 5], [inner, inner, inner]));
                }
            }
        }
        Ok(())
    }
}

/// Displace `data` (object space, placed by `world`) by `height` as `settings` say, splitting it
/// to at most `budget` triangles (never fewer than it has). `None` when the surface cannot be
/// displaced: no texture coordinates or normals per corner (a mesh too dense for them), or a bad
/// index.
pub fn displace(data: &MeshData, height: &Image, settings: &Displacement, view: &View, world: Mat4, budget: usize) -> Option<Displaced> {
    let settings = settings.sanitized();
    let tris = data.indices.len();
    let uvs = data.uvs.as_ref().filter(|u| u.len() == tris)?;
    let normals = data.normals.as_ref().filter(|n| n.len() == tris)?;
    let world = if world.is_finite() { world } else { Mat4::IDENTITY };
    // Weld corners at the same place; a welded point's normal is the mean of its corners'.
    let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
    let mut pos: Vec<Vec3> = Vec::new();
    let mut nsum: Vec<Vec3> = Vec::new();
    let mut start: Vec<Tri> = Vec::new();
    start.try_reserve_exact(tris).ok()?;
    for ((tri, n), uv) in data.indices.iter().zip(normals).zip(uvs) {
        let mut v = [0u32; 3];
        for c in 0..3 {
            let p = *data.positions.get(tri[c] as usize)?;
            if !p.is_finite() {
                return None;
            }
            // `+ 0.0` makes −0 and +0 one key.
            let key = (p + Vec3::ZERO).to_array().map(f32::to_bits);
            let id = *weld.entry(key).or_insert_with(|| {
                pos.push(p);
                nsum.push(Vec3::ZERO);
                (pos.len() - 1) as u32
            });
            if let Some(s) = nsum.get_mut(id as usize) {
                *s += n[c].normalize_or_zero();
            }
            v[c] = id;
        }
        start.push(Tri { v, uv: uv.map(|t| if t.is_finite() { t } else { Vec2::ZERO }), level: [0; 3] });
    }
    let nrm: Vec<Vec3> = nsum.iter().map(|s| s.normalize_or_zero()).collect();
    let world_pos: Vec<Vec3> = pos.iter().map(|p| world.transform_point3(*p)).collect();
    let budget = budget.max(tris);
    let max_level = u8::try_from(settings.max_level).unwrap_or(u8::MAX);
    let mut target = settings.edge_pixels;
    // With no room left beyond the surface as it is, go straight to the try that splits nothing.
    let mut attempt = if budget <= tris && max_level > 0 { COARSER_TRIES + 1 } else { 0 };
    let tess = loop {
        // The last try splits nothing, which always fits.
        let level = if attempt > COARSER_TRIES { 0 } else { max_level };
        let mut t = Tess {
            pos: pos.clone(),
            nrm: nrm.clone(),
            world_pos: world_pos.clone(),
            middles: HashMap::new(),
            out: Vec::new(),
            world,
            view,
            target,
            max_level: level,
        };
        match t.run(&start, if level == 0 { usize::MAX } else { budget }) {
            Ok(()) => break t,
            Err(Overflow) => {
                attempt += 1;
                target *= 2.0;
            }
        }
    };
    let capped = attempt > 0;
    // Each point's height is the mean over its corners' texture coordinates (seams differ).
    let mut hsum = vec![0.0f32; tess.pos.len()];
    let mut hcount = vec![0u32; tess.pos.len()];
    for (v, uv) in &tess.out {
        for c in 0..3 {
            let h = height.sample_gray(uv[c].x, uv[c].y, true);
            let h = if h.is_finite() { h } else { settings.midlevel };
            if let (Some(s), Some(n)) = (hsum.get_mut(v[c] as usize), hcount.get_mut(v[c] as usize)) {
                *s += h;
                *n += 1;
            }
        }
    }
    let positions: Vec<Vec3> = tess
        .pos
        .iter()
        .zip(&tess.nrm)
        .zip(hsum.iter().zip(&hcount))
        .map(|((p, n), (s, c))| {
            if *c == 0 {
                return *p;
            }
            let moved = *p + *n * ((s / *c as f32 - settings.midlevel) * settings.scale);
            if moved.is_finite() { moved } else { *p }
        })
        .collect();
    // Shading normals from the moved surface: area-weighted face normals around each point.
    let mut acc = vec![Vec3::ZERO; positions.len()];
    let at = |i: u32| positions.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    for (v, _) in &tess.out {
        let face = (at(v[1]) - at(v[0])).cross(at(v[2]) - at(v[0]));
        if face.is_finite() {
            for i in v {
                if let Some(a) = acc.get_mut(*i as usize) {
                    *a += face;
                }
            }
        }
    }
    let vertex_normal = |i: u32| {
        let fallback = tess.nrm.get(i as usize).copied().unwrap_or(Vec3::ZERO);
        acc.get(i as usize).map_or(fallback, |a| a.normalize_or(fallback))
    };
    let mut indices = Vec::with_capacity(tess.out.len());
    let mut out_normals = Vec::with_capacity(tess.out.len());
    let mut out_uvs = Vec::with_capacity(tess.out.len());
    for (v, uv) in &tess.out {
        indices.push(*v);
        out_normals.push(v.map(vertex_normal));
        out_uvs.push(*uv);
    }
    Some(Displaced { mesh: MeshData { positions, indices, normals: Some(out_normals), uvs: Some(out_uvs) }, capped, edge_pixels: target })
}

#[cfg(test)]
#[path = "displace_tests.rs"]
mod tests;
