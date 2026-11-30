//! Vertex colour painting: stamps along a stroke and fills. Colours live on the corners of the
//! faces ([`PolyMesh::corner_colors`]), so a stamp paints every corner at the vertices it reaches.
//!
//! A stroke is a list of points in the mesh's space; stamping them in order gives the same result
//! every time, which is what lets a stroke be one history step that replays exactly.

use std::collections::HashMap;

use glam::Vec3;
use modelcraft_mesh::{PolyMesh, WHITE};
use serde::{Deserialize, Serialize};

use crate::{OpError, OpResult, clean_selection};

/// Most stamps in one stroke.
pub const MAX_STAMPS: usize = 100_000;
/// Most corner updates one stroke may do (a bound on the work, not only on the input).
pub const MAX_UPDATES: usize = 50_000_000;
/// Most vertices one stroke may look at in the grid, in the brush's reach or not.
pub const MAX_LOOKS: usize = 200_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Blend towards the brush colour.
    #[default]
    Paint,
    /// Blend back towards white (an unpainted corner).
    Erase,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Brush {
    /// Reach of one stamp, in the mesh's units.
    pub radius: f32,
    /// How far a stamp at its centre moves a corner towards the colour, 0 to 1.
    pub strength: f32,
    /// RGBA, linear 0 to 1.
    pub color: [f32; 4],
    #[serde(default)]
    pub mode: Mode,
}

fn clean_color(c: [f32; 4]) -> Option<[f32; 4]> {
    c.iter().all(|x| x.is_finite()).then(|| c.map(|x| x.clamp(0.0, 1.0)))
}

/// Corners (as half-edge ids) of each vertex.
fn corners_by_vertex(m: &PolyMesh) -> Vec<Vec<u32>> {
    let mut out = vec![Vec::new(); m.vertex_count()];
    for h in 0..m.corner_count() as u32 {
        if let Some(l) = out.get_mut(m.origin(h) as usize) {
            l.push(h);
        }
    }
    out
}

/// The colours of every corner (white where the mesh has none yet).
fn start(m: &PolyMesh) -> Vec<[f32; 4]> {
    if m.has_colors() { m.corner_colors().to_vec() } else { vec![WHITE; m.corner_count()] }
}

fn with_colors(m: &PolyMesh, colors: &[[f32; 4]]) -> OpResult {
    let mut out = m.clone();
    out.set_colors(colors)?;
    Ok(out)
}

/// Stamp the brush at each point in turn. `falloff` maps the distance from the point as a share
/// of the radius (0 at the centre, 1 at the rim) to a weight (1 at the centre).
pub fn stroke(m: &PolyMesh, points: &[Vec3], brush: &Brush, falloff: &dyn Fn(f32) -> f32) -> OpResult {
    stroke_with_pressure(m, points, &[], brush, falloff)
}

/// [`stroke`] with the pen pressure (0 to 1) at each point scaling its strength; points past the
/// end of `pressure` (or all of them, when it is empty) stamp at full strength.
pub fn stroke_with_pressure(m: &PolyMesh, points: &[Vec3], pressure: &[f32], brush: &Brush, falloff: &dyn Fn(f32) -> f32) -> OpResult {
    let Some(color) = clean_color(brush.color) else { return Err(OpError::Invalid("the colour is not a number".into())) };
    if !(brush.radius.is_finite() && brush.radius > 1e-9) || !brush.strength.is_finite() {
        return Err(OpError::Invalid("the brush needs a positive radius and a strength".into()));
    }
    if points.len() > MAX_STAMPS {
        return Err(OpError::Invalid(format!("a stroke can have at most {MAX_STAMPS} stamps")));
    }
    let strength = brush.strength.clamp(0.0, 1.0);
    let target = if brush.mode == Mode::Erase { WHITE } else { color };
    let (r, n) = (brush.radius, m.vertex_count());
    if n == 0 || points.is_empty() || m.corner_count() == 0 {
        return Ok(m.clone());
    }
    // A grid of vertices, cells one radius wide.
    let key = |p: Vec3| ((p.x / r).floor().clamp(-1e9, 1e9) as i32, (p.y / r).floor().clamp(-1e9, 1e9) as i32, (p.z / r).floor().clamp(-1e9, 1e9) as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for v in 0..n as u32 {
        grid.entry(key(m.position(v))).or_default().push(v);
    }
    let by_vertex = corners_by_vertex(m);
    let mut colors = start(m);
    let (mut updates, mut looked) = (0usize, 0usize);
    for (i, p) in points.iter().enumerate().filter(|(_, p)| p.is_finite()) {
        let press = pressure.get(i).copied().filter(|x| x.is_finite()).map_or(1.0, |x| x.clamp(0.0, 1.0));
        let (cx, cy, cz) = key(*p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &v in grid.get(&(cx + dx, cy + dy, cz + dz)).into_iter().flatten() {
                        // Every vertex looked at counts, in reach or not: points crowded just
                        // outside the brush must still run out of budget.
                        looked += 1;
                        let d = m.position(v).distance(*p);
                        if d >= r {
                            continue;
                        }
                        let w = (strength * press * falloff(d / r)).clamp(0.0, 1.0);
                        if w <= 0.0 {
                            continue;
                        }
                        for &h in by_vertex.get(v as usize).into_iter().flatten() {
                            updates += 1;
                            if let Some(c) = colors.get_mut(h as usize) {
                                for (x, t) in c.iter_mut().zip(target) {
                                    *x += (t - *x) * w;
                                }
                            }
                        }
                    }
                }
            }
        }
        if updates > MAX_UPDATES {
            return Err(OpError::TooLarge(updates));
        }
        if looked > MAX_LOOKS {
            return Err(OpError::TooLarge(looked));
        }
    }
    with_colors(m, &colors)
}

/// Most corners a colour list may hold (16 MB of RGBA8).
pub const MAX_CORNER_COLORS: usize = 4_000_000;

/// Give every corner its own colour (RGBA8, sRGB colour and linear alpha, in corner order). The
/// list must have one entry per corner: a stale list (the mesh changed before this) is an error.
pub fn set_corner_colors(m: &PolyMesh, rgba: &[[u8; 4]]) -> OpResult {
    if rgba.len() != m.corner_count() {
        return Err(OpError::Invalid(format!("{} colours for {} corners: the mesh has changed since they were made", rgba.len(), m.corner_count())));
    }
    let colors: Vec<[f32; 4]> = rgba.iter().map(|c| [srgb(c[0]), srgb(c[1]), srgb(c[2]), f32::from(c[3]) / 255.0]).collect();
    with_colors(m, &colors)
}

fn srgb(b: u8) -> f32 {
    let c = f32::from(b) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb8(c: f32) -> u8 {
    let c = if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// The colour of every corner read from a picture through the mesh's UVs: `pixels` are
/// `width * height` linear RGBA values, rows from the top, sampled bilinearly (UVs tile).
/// Returns RGBA8 (sRGB colour) in corner order, for [`set_corner_colors`]. A mesh without UVs is
/// an error.
pub fn colors_from_picture(m: &PolyMesh, width: u32, height: u32, pixels: &[[f32; 4]]) -> Result<Vec<[u8; 4]>, OpError> {
    if !m.has_uvs() {
        return Err(OpError::Invalid("the mesh has no UVs to read the picture through".into()));
    }
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || pixels.len() != w.saturating_mul(h) {
        return Err(OpError::Invalid("the picture is empty or the wrong size".into()));
    }
    if m.corner_count() > MAX_CORNER_COLORS {
        return Err(OpError::TooLarge(m.corner_count()));
    }
    let at = |x: usize, y: usize| pixels.get(x.min(w - 1) + y.min(h - 1) * w).copied().unwrap_or([0.0; 4]);
    let out = (0..m.corner_count() as u32)
        .map(|c| {
            let uv = m.uv(c);
            // The same layout the map baker writes: u across, v up (row 0 at v = 1).
            // UVs inside the square stay (1 is the right edge, not the left again); others tile.
            let wrap = |t: f32| if (0.0..=1.0).contains(&t) { t } else { t.rem_euclid(1.0) };
            let (fx, fy) = (wrap(uv.x) * w as f32 - 0.5, (1.0 - wrap(uv.y)) * h as f32 - 0.5);
            let (fx, fy) = (if fx.is_finite() { fx.max(0.0) } else { 0.0 }, if fy.is_finite() { fy.max(0.0) } else { 0.0 });
            let (x0, y0) = (fx as usize, fy as usize);
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            let lerp = |a: [f32; 4], b: [f32; 4], t: f32| -> [f32; 4] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t) };
            let p = lerp(lerp(at(x0, y0), at(x0 + 1, y0), tx), lerp(at(x0, y0 + 1), at(x0 + 1, y0 + 1), tx), ty);
            [to_srgb8(p[0]), to_srgb8(p[1]), to_srgb8(p[2]), (p[3].clamp(0.0, 1.0) * 255.0 + 0.5) as u8]
        })
        .collect();
    Ok(out)
}

/// The corner colours as RGBA8 hex (eight digits a corner), the way a history step stores them.
pub fn encode_rgba(rgba: &[[u8; 4]]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(rgba.len() * 8);
    for c in rgba {
        let _ = write!(s, "{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3]);
    }
    s
}

/// [`encode_rgba`] back; None for text that is not eight hex digits a corner or holds more than
/// [`MAX_CORNER_COLORS`].
pub fn decode_rgba(text: &str) -> Option<Vec<[u8; 4]>> {
    let b = text.as_bytes();
    if !b.len().is_multiple_of(8) || b.len() / 8 > MAX_CORNER_COLORS {
        return None;
    }
    let hex = |c: u8| -> Option<u8> { (c as char).to_digit(16).map(|d| d as u8) };
    b.as_chunks::<8>()
        .0
        .iter()
        .map(|q| {
            let mut out = [0u8; 4];
            for (i, o) in out.iter_mut().enumerate() {
                *o = hex(*q.get(i * 2)?)? << 4 | hex(*q.get(i * 2 + 1)?)?;
            }
            Some(out)
        })
        .collect()
}

/// Set the colour of every corner at the listed vertices (all of them when the list is empty).
pub fn fill(m: &PolyMesh, verts: &[u32], color: [f32; 4]) -> OpResult {
    let Some(color) = clean_color(color) else { return Err(OpError::Invalid("the colour is not a number".into())) };
    let mut colors = start(m);
    if verts.is_empty() {
        colors.iter_mut().for_each(|c| *c = color);
    } else {
        let sel = clean_selection(verts, m.vertex_count());
        let by_vertex = corners_by_vertex(m);
        for v in sel {
            for &h in by_vertex.get(v as usize).into_iter().flatten() {
                if let Some(c) = colors.get_mut(h as usize) {
                    *c = color;
                }
            }
        }
    }
    with_colors(m, &colors)
}

/// The average colour at each vertex (white for a mesh without colours), for formats and
/// displays that keep one colour per vertex.
pub fn vertex_colors(m: &PolyMesh) -> Vec<[f32; 4]> {
    let mut sum = vec![[0.0f32; 4]; m.vertex_count()];
    let mut count = vec![0u32; m.vertex_count()];
    for h in 0..m.corner_count() as u32 {
        let (v, c) = (m.origin(h) as usize, m.color(h));
        if let (Some(s), Some(n)) = (sum.get_mut(v), count.get_mut(v)) {
            for (a, b) in s.iter_mut().zip(c) {
                *a += b;
            }
            *n += 1;
        }
    }
    sum.iter().zip(&count).map(|(s, n)| if *n == 0 { WHITE } else { s.map(|x| x / *n as f32) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn grid() -> PolyMesh {
        Primitive::Plane { width: 4.0, depth: 4.0, segments: 4 }.build().unwrap()
    }
    fn red(radius: f32, strength: f32) -> Brush {
        Brush { radius, strength, color: [1.0, 0.0, 0.0, 1.0], mode: Mode::Paint }
    }
    fn flat(_: f32) -> f32 {
        1.0
    }
    fn linear(x: f32) -> f32 {
        1.0 - x
    }

    #[test]
    fn a_stamp_colours_the_corners_it_reaches_by_the_falloff() {
        let g = grid();
        let centre = (0..g.vertex_count() as u32).find(|v| g.position(*v).length() < 1e-5).unwrap();
        let m = stroke(&g, &[Vec3::ZERO], &red(1.5, 1.0), &linear).unwrap();
        m.validate().unwrap();
        assert!(m.has_colors());
        for h in 0..m.corner_count() as u32 {
            let d = m.position(m.origin(h)).length();
            let want = if d < 1.5 { 1.0 - d / 1.5 } else { 0.0 };
            let c = m.color(h);
            // Paint towards red: green and blue drop by the weight, red stays 1.
            assert!((c[0] - 1.0).abs() < 1e-6);
            assert!((c[1] - (1.0 - want)).abs() < 1e-5, "corner at {d}: {c:?} wanted weight {want}");
        }
        let h = m.vertex_out(centre).find(|h| m.face_of(*h) != modelcraft_mesh::NONE).unwrap();
        assert_eq!(m.color(h), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn strokes_replay_exactly_and_stamps_accumulate() {
        let g = grid();
        let pts: Vec<Vec3> = (0..8).map(|i| Vec3::new(-2.0 + i as f32 * 0.5, 0.0, 0.0)).collect();
        let a = stroke(&g, &pts, &red(1.0, 0.4), &linear).unwrap();
        let b = stroke(&g, &pts, &red(1.0, 0.4), &linear).unwrap();
        assert_eq!(a, b);
        // Two half strokes equal one whole stroke, so a stroke in several steps is the same.
        let first = stroke(&g, &pts[..4], &red(1.0, 0.4), &linear).unwrap();
        let both = stroke(&first, &pts[4..], &red(1.0, 0.4), &linear).unwrap();
        assert!(a.corner_colors().iter().zip(both.corner_colors()).all(|(x, y)| x.iter().zip(y).all(|(p, q)| (p - q).abs() < 1e-6)));
        // A second pass paints further towards the colour.
        let again = stroke(&a, &pts, &red(1.0, 0.4), &linear).unwrap();
        let sum = |m: &PolyMesh| m.corner_colors().iter().map(|c| c[1]).sum::<f32>();
        assert!(sum(&again) < sum(&a));
    }

    #[test]
    fn erase_goes_back_to_white() {
        let g = grid();
        let painted = stroke(&g, &[Vec3::ZERO], &red(1.0, 1.0), &flat).unwrap();
        let erased = stroke(&painted, &[Vec3::ZERO], &Brush { mode: Mode::Erase, ..red(1.0, 1.0) }, &flat).unwrap();
        assert!(erased.corner_colors().iter().all(|c| *c == WHITE));
    }

    #[test]
    fn fills_set_vertices_or_everything() {
        let g = grid();
        let all = fill(&g, &[], [0.0, 1.0, 0.0, 1.0]).unwrap();
        assert!(all.corner_colors().iter().all(|c| *c == [0.0, 1.0, 0.0, 1.0]));
        let one = fill(&g, &[7], [0.0, 0.0, 1.0, 1.0]).unwrap();
        let blue = (0..one.corner_count() as u32).filter(|h| one.color(*h) == [0.0, 0.0, 1.0, 1.0]).count();
        assert_eq!(blue, one.vertex_faces(7).count());
        assert_eq!(fill(&g, &[999], [0.0; 4]).unwrap().corner_colors().iter().filter(|c| **c != WHITE).count(), 0);
        assert!(fill(&g, &[], [f32::NAN, 0.0, 0.0, 1.0]).is_err());
        // Out-of-range values clamp.
        assert!(fill(&g, &[], [2.0, -1.0, 0.5, 1.0]).unwrap().corner_colors().iter().all(|c| *c == [1.0, 0.0, 0.5, 1.0]));
    }

    #[test]
    fn hostile_brushes_are_errors_not_panics() {
        let g = grid();
        for b in [red(0.0, 1.0), red(-1.0, 1.0), red(f32::NAN, 1.0), red(1.0, f32::NAN), Brush { color: [f32::NAN; 4], ..red(1.0, 1.0) }] {
            assert!(stroke(&g, &[Vec3::ZERO], &b, &flat).is_err());
        }
        let many = vec![Vec3::ZERO; MAX_STAMPS + 1];
        assert!(stroke(&g, &many, &red(1.0, 1.0), &flat).is_err());
        // Non-finite points are skipped.
        assert!(stroke(&g, &[Vec3::NAN], &red(1.0, 1.0), &flat).unwrap().corner_colors().iter().all(|c| *c == WHITE));
    }

    #[test]
    fn vertices_crowded_just_outside_the_brush_still_use_up_the_budget() {
        // 40 000 vertices packed into one grid cell, every stamp in the next cell along and out
        // of reach: nothing is painted, but each stamp looks at every vertex. Without counting
        // those looks, MAX_STAMPS stamps would be 4e9 distance checks; the budget stops it at
        // MAX_LOOKS.
        let dense = Primitive::Plane { width: 0.001, depth: 0.001, segments: 199 }.build().unwrap();
        assert_eq!(dense.vertex_count(), 40_000);
        let stamps = vec![Vec3::new(1.5, 0.0, 0.0); MAX_STAMPS];
        let r = stroke(&dense, &stamps, &red(1.0, 1.0), &flat);
        assert!(matches!(r, Err(OpError::TooLarge(n)) if n > MAX_LOOKS), "{:?}", r.map(|m| m.vertex_count()));
    }

    #[test]
    fn colours_survive_the_edits_that_keep_faces_and_get_white_on_new_ones() {
        let g = grid();
        let painted = fill(&g, &[], [1.0, 0.0, 0.0, 1.0]).unwrap();
        // Extrude one face: the old corners keep red, the new wall faces are white.
        let m = crate::edit::extrude_faces(&painted, &[0], 0.5).unwrap();
        assert!(m.has_colors());
        m.validate().unwrap();
        let red_corners = m.corner_colors().iter().filter(|c| **c == [1.0, 0.0, 0.0, 1.0]).count();
        let white = m.corner_colors().iter().filter(|c| **c == WHITE).count();
        assert!(red_corners >= painted.corner_count() && white == 16, "{red_corners} {white}");
        // Through a polygon list and back.
        let again = PolyMesh::build(painted.positions().to_vec(), painted.to_polygons()).unwrap().0;
        assert_eq!(again.corner_colors(), painted.corner_colors());
        // Per-vertex average of a uniform mesh.
        assert!(vertex_colors(&painted).iter().all(|c| *c == [1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn decimate_keeps_the_colours_it_had() {
        let ball = Primitive::Sphere { radius: 1.0, segments: 24, rings: 16 }.build().unwrap();
        let painted = stroke(&ball, &[Vec3::Y], &red(1.2, 1.0), &linear).unwrap();
        let known: Vec<[f32; 4]> = painted.corner_colors().to_vec();
        let out = crate::decimate::decimate(&painted, 0.3).unwrap();
        assert!(out.has_colors());
        out.validate().unwrap();
        assert!(out.triangle_count() < painted.triangle_count());
        // Every colour on the result is an input colour or one between two (a best-fit place
        // on a collapsed edge takes the colour there): within the input's range per channel.
        let range = |k: usize| known.iter().fold((f32::MAX, f32::MIN), |(lo, hi), c| (lo.min(c[k]), hi.max(c[k])));
        assert!(out.corner_colors().iter().all(|c| (0..4).all(|k| {
            let (lo, hi) = range(k);
            c[k] >= lo - 1e-6 && c[k] <= hi + 1e-6
        })));
        // The top is still red, the bottom still white.
        let at = |m: &PolyMesh, y: f32| (0..m.corner_count() as u32).filter(|h| (m.position(m.origin(*h)).y - y).abs() < 0.05).map(|h| m.color(h)).next();
        assert!(at(&out, 1.0).is_none_or(|c| c[1] < 0.5));
        assert!(at(&out, -1.0).is_none_or(|c| c == WHITE));
    }

    #[test]
    fn a_polygon_list_with_some_colours_gets_white_for_the_rest() {
        use modelcraft_mesh::Polygon;
        let pos = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)];
        let mut a = Polygon::new(vec![0, 1, 2]);
        a.colors = Some(vec![[1.0, 0.0, 0.0, 1.0]; 3]);
        let b = Polygon::new(vec![1, 3, 2]);
        let m = PolyMesh::build(pos, vec![a, b]).unwrap().0;
        m.validate().unwrap();
        assert_eq!(m.corner_colors().iter().filter(|c| **c == WHITE).count(), 3);
        assert_eq!(m.corner_colors().iter().filter(|c| **c == [1.0, 0.0, 0.0, 1.0]).count(), 3);
        // Through JSON (the project file) and back.
        let json = serde_json::to_string(&m).unwrap();
        let back: PolyMesh = serde_json::from_str(&json).unwrap();
        assert_eq!(back.corner_colors(), m.corner_colors());
        // A mesh with no colours writes none.
        let plain = Primitive::Plane { width: 1.0, depth: 1.0, segments: 1 }.build().unwrap();
        assert!(!serde_json::to_string(&plain).unwrap().contains("colors"));
    }

    #[test]
    fn colours_come_from_a_picture_through_the_uvs_and_round_trip_as_text() {
        let g = crate::primitives::Primitive::Plane { width: 2.0, depth: 2.0, segments: 4 }.build().unwrap();
        assert!(g.has_uvs());
        // Left half red, right half blue (linear).
        let (w, h) = (16u32, 16u32);
        let pixels: Vec<[f32; 4]> = (0..w * h).map(|i| if i % w < w / 2 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] }).collect();
        let rgba = colors_from_picture(&g, w, h, &pixels).unwrap();
        assert_eq!(rgba.len(), g.corner_count());
        for (c, col) in rgba.iter().enumerate() {
            let u = g.uv(c as u32).x;
            if u < 0.4 {
                assert_eq!(*col, [255, 0, 0, 255], "corner {c} at u {u}");
            } else if u > 0.6 {
                assert_eq!(*col, [0, 0, 255, 255], "corner {c} at u {u}");
            }
        }
        let text = encode_rgba(&rgba);
        assert_eq!(decode_rgba(&text).unwrap(), rgba);
        assert!(decode_rgba("12345").is_none() && decode_rgba("zz000000").is_none());
        let painted = set_corner_colors(&g, &rgba).unwrap();
        assert!(painted.has_colors());
        assert!((painted.corner_colors()[0][3] - 1.0).abs() < 1e-6);
        // A stale list is refused; a mesh without UVs and a bad picture are errors.
        assert!(set_corner_colors(&g, &rgba[1..]).is_err());
        assert!(colors_from_picture(&g, 0, 0, &[]).is_err());
        let mut no_uv = g.clone();
        no_uv.clear_uvs();
        assert!(colors_from_picture(&no_uv, w, h, &pixels).is_err());
    }

    #[test]
    fn pressure_scales_each_stamp_and_missing_or_bad_values_count_as_full() {
        let g = crate::primitives::Primitive::Plane { width: 2.0, depth: 2.0, segments: 8 }.build().unwrap();
        let red_at = |m: &PolyMesh| m.corner_colors().iter().map(|c| 1.0 - c[1]).fold(0.0f32, f32::max);
        let full = stroke_with_pressure(&g, &[Vec3::ZERO], &[], &red(1.0, 1.0), &|_| 1.0).unwrap();
        let light = stroke_with_pressure(&g, &[Vec3::ZERO], &[0.25], &red(1.0, 1.0), &|_| 1.0).unwrap();
        let none = stroke_with_pressure(&g, &[Vec3::ZERO], &[0.0], &red(1.0, 1.0), &|_| 1.0).unwrap();
        assert!((red_at(&full) - 1.0).abs() < 1e-5);
        assert!((red_at(&light) - 0.25).abs() < 1e-5, "{}", red_at(&light));
        assert!(red_at(&none) < 1e-6);
        let nan = stroke_with_pressure(&g, &[Vec3::ZERO], &[f32::NAN], &red(1.0, 1.0), &|_| 1.0).unwrap();
        assert_eq!(nan, full, "a pressure that is not a number counts as full");
        assert_eq!(stroke(&g, &[Vec3::ZERO], &red(1.0, 1.0), &|_| 1.0).unwrap(), full);
    }
}
