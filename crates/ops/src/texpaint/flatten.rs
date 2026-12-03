//! A channel's layers blended into one map, normal maps from height, and padding past the UV
//! islands' edges.

use glam::Vec2;

use super::brush::{Edges, Surface};
use super::{Channel, TexturePaint, decode, linear_to_srgb, unit_to_u8};

/// Largest side [`flatten`] makes.
pub const MAX_OUT_SIDE: u32 = super::MAX_SIDE;

/// The layers of `channel` blended bottom to top over `base` (the material's flat value, linear),
/// at `out_side` texels square (the paint's own size gives every texel; smaller sizes take the
/// nearest texel). Rows from the top (`v = 1`). `None` when the channel has nothing visible
/// painted, or `out_side` is 0 or above [`MAX_OUT_SIDE`].
pub fn flatten(paint: &TexturePaint, channel: Channel, base: [f32; 3], out_side: u32) -> Option<Vec<[f32; 3]>> {
    if out_side == 0 || out_side > MAX_OUT_SIDE || !paint.shows(channel) {
        return None;
    }
    let base = base.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    let layers: Vec<_> = paint.layers(channel).iter().filter(|l| l.visible && l.opacity > 0.0 && !l.texels.is_empty()).collect();
    let size = paint.size;
    let mut out = Vec::new();
    out.try_reserve_exact((out_side as usize) * (out_side as usize)).ok()?;
    for y in 0..out_side {
        let sy = (u64::from(y) * u64::from(size) / u64::from(out_side)) as u32;
        for x in 0..out_side {
            let sx = (u64::from(x) * u64::from(size) / u64::from(out_side)) as u32;
            let mut c = base;
            for l in &layers {
                let p = l.texels.get(sx, sy);
                if p[3] == 0 {
                    continue;
                }
                let d = decode(channel, p);
                let a = d[3] * l.opacity;
                for k in 0..3 {
                    let top = l.blend.apply(c[k], d[k]);
                    c[k] += (top - c[k]) * a;
                }
            }
            out.push(c);
        }
    }
    Some(out)
}

/// The slope scale of the normal map made from `paint`'s height: its `bump` at the texture's
/// size, so the same painted bump tilts the same at every resolution.
pub fn normal_strength(paint: &TexturePaint) -> f32 {
    paint.bump * paint.size as f32 / 64.0
}

/// A tangent-space normal map (encoded `0.5 n + 0.5`, green up as glTF reads it) from a square of
/// heights `side` wide, the texture tiling at its edges. Built on `craft-texture`'s Sobel normal.
pub fn height_to_normal(height: &[[f32; 3]], side: u32, strength: f32) -> Vec<[f32; 3]> {
    let s = side as i64;
    if s == 0 || height.len() as i64 != s * s {
        return Vec::new();
    }
    let at = |x: i64, y: i64| height.get((y.rem_euclid(s) * s + x.rem_euclid(s)) as usize).map_or(0.5, |h| h[0]);
    let mut out = Vec::with_capacity(height.len());
    for y in 0..s {
        for x in 0..s {
            let h = [-1i64, 0, 1].map(|dy| [-1i64, 0, 1].map(|dx| at(x + dx, y + dy)));
            let n = craft_texture::normal::normal_from_neighborhood(h, strength);
            out.push(craft_texture::normal::encode_normal(n, craft_texture::normal::NormalConvention::OpenGl));
        }
    }
    out
}

/// Which texels of a `side` square the surface's UV triangles cover (with the brush's padding).
/// `None` when that would take too much work (more than 64 texel visits per texel).
pub fn coverage(surface: &Surface) -> Option<Vec<bool>> {
    let side = surface.side() as i64;
    let mut out = vec![false; (side * side) as usize];
    let mut budget = (side * side).saturating_mul(64);
    for tri in &surface.tris {
        let t = tri.t;
        let lo = t[0].min(t[1]).min(t[2]) - Vec2::splat(1.0);
        let hi = t[0].max(t[1]).max(t[2]) + Vec2::splat(1.0);
        let (x0, y0) = ((lo.x - 0.5).ceil() as i64, (lo.y - 0.5).ceil() as i64);
        let (x1, y1) = (((hi.x - 0.5).floor() as i64).min(x0 + side + 1), ((hi.y - 0.5).floor() as i64).min(y0 + side + 1));
        if x1 < x0 || y1 < y0 {
            continue;
        }
        budget -= (x1 - x0 + 1) * (y1 - y0 + 1);
        if budget < 0 {
            return None;
        }
        let edges = Edges::new(&t);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let Some(b) = edges.weights(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)) else { continue };
                let outside = x < 0 || y < 0 || x >= side || y >= side;
                if !(outside && b.iter().any(|v| *v < 0.0))
                    && let Some(c) = out.get_mut((y.rem_euclid(side) * side + x.rem_euclid(side)) as usize)
                {
                    *c = true;
                }
            }
        }
    }
    Some(out)
}

/// Spread the covered texels' values `passes` texels into the uncovered ones around them (each
/// pass, an uncovered texel next to covered ones takes their mean), so filtering and smaller mip
/// levels near an island's edge do not mix in what lies outside it.
pub fn dilate(values: &mut [[f32; 3]], covered: &[bool], side: u32, passes: u32) {
    let s = side as usize;
    if values.len() != s * s || covered.len() != s * s {
        return;
    }
    let mut cov = covered.to_vec();
    for _ in 0..passes.min(64) {
        let mut grown: Vec<(usize, [f32; 3])> = Vec::new();
        for y in 0..s {
            for x in 0..s {
                let i = y * s + x;
                if cov.get(i).copied().unwrap_or(true) {
                    continue;
                }
                let mut sum = [0.0f32; 3];
                let mut n = 0.0f32;
                let neighbours = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
                for (nx, ny) in neighbours {
                    if nx >= s || ny >= s {
                        continue;
                    }
                    let j = ny * s + nx;
                    if cov.get(j).copied().unwrap_or(false)
                        && let Some(v) = values.get(j)
                    {
                        for k in 0..3 {
                            sum[k] += v[k];
                        }
                        n += 1.0;
                    }
                }
                if n > 0.0 {
                    grown.push((i, sum.map(|v| v / n)));
                }
            }
        }
        if grown.is_empty() {
            break;
        }
        for (i, v) in grown {
            if let (Some(dst), Some(c)) = (values.get_mut(i), cov.get_mut(i)) {
                *dst = v;
                *c = true;
            }
        }
    }
}

/// Linear values to RGBA bytes: colour as sRGB, data as it is.
pub fn to_rgba8(values: &[[f32; 3]], srgb: bool) -> Vec<u8> {
    let enc = |v: f32| if srgb { linear_to_srgb(v) } else { unit_to_u8(v) };
    values.iter().flat_map(|c| [enc(c[0]), enc(c[1]), enc(c[2]), 255]).collect()
}
