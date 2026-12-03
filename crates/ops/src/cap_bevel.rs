//! Bevelled caps for the solid-making generators (the spline Extrude generator and the Text
//! generator): the outline itself is offset into the solid ring by ring, each ring at the height
//! its profile gives, so every ring keeps the outline's point count, the bevel is a strip of quads
//! per edge, and the innermost ring is capped by the generator's own cap fill.
//!
//! The offset moves each point along its miter: the direction that moves both edges at the point
//! by exactly the inset (the bisector of the two edge normals, scaled by `1 / cos(half the turn)`),
//! capped at [`MAX_MITER`] for spikes. Outlines run counter-clockwise and holes clockwise, so the
//! solid always lies to the left of travel: an outline shrinks and a hole grows.
//!
//! **The limit.** An offset ring must not cross itself or another ring. The width is clamped twice:
//!
//! 1. Locally, to [`COLLAPSE_SHARE`] of the smallest inset at which an edge would shrink to nothing
//!    (its two miters meeting): a ring never folds over at a corner.
//! 2. Globally, every ring of the profile is tested for crossings between non-neighbouring edges
//!    (all outlines and holes of one solid together, so a hole and its outline cannot meet across a
//!    thin stroke), and for keeping its turning direction and which rings hold which (rings may
//!    pass right through each other without crossing at the widths tested); a ring that fails
//!    halves the width, at most [`MAX_TRIES`] times, after which the bevel is left out. The test uses a grid, and its work is counted against
//!    [`MAX_CHECK_WORK`]: an outline too detailed to test is not bevelled.
//!
//! [`fit_width`] returns the width used; the generators note when it is narrower than asked.
//! The geometry is rebuilt through `PolyMesh::build` by the callers, so the topology is checked
//! there in any case.

use glam::{DVec2, Vec2, Vec3};
use modelcraft_mesh::{EdgeTag, Polygon};
use serde::{Deserialize, Serialize};

/// Most rings in one bevel.
pub const MAX_SEGMENTS: u32 = 64;
/// Widest bevel, in scene units.
pub const MAX_WIDTH: f32 = 1.0e5;
/// The share of the inset at which an edge would vanish that a bevel may reach.
pub const COLLAPSE_SHARE: f64 = 0.8;
/// Longest miter, as a multiple of the inset (a spike moves no further than this).
pub const MAX_MITER: f64 = 16.0;
/// How many times the width is halved before the bevel is left out.
pub const MAX_TRIES: usize = 8;
/// The work (cell insertions and segment pair tests) one fit may use.
pub const MAX_CHECK_WORK: u64 = 40_000_000;
/// Corners that turn more than this keep their edges' own normals on a round bevel, matching the
/// viewport's automatic smoothing angle.
pub const SHARP_CORNER_DEG: f64 = 40.0;

/// The cross-section of a bevel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelShape {
    /// A straight cut at 45 degrees.
    #[default]
    Chamfer,
    /// A quarter circle, tangent to the side and to the cap.
    Round,
}

impl BevelShape {
    pub const ALL: [BevelShape; 2] = [BevelShape::Chamfer, BevelShape::Round];
}

/// Which caps are bevelled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BevelEnds {
    #[default]
    Both,
    /// The start cap only (the back of text).
    Start,
    /// The end cap only (the front of text).
    End,
}

impl BevelEnds {
    pub const ALL: [BevelEnds; 3] = [BevelEnds::Both, BevelEnds::Start, BevelEnds::End];
    pub fn start(self) -> bool {
        matches!(self, BevelEnds::Both | BevelEnds::Start)
    }
    pub fn end(self) -> bool {
        matches!(self, BevelEnds::Both | BevelEnds::End)
    }
}

/// The bevel of a generator's caps. A width of 0 (the default) is no bevel, and the generator
/// builds exactly what it built before bevels existed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapBevel {
    /// How far the bevel reaches into the cap and down the side, in scene units.
    pub width: f32,
    /// Rings across the bevel (a chamfer needs one; a round bevel is smoother with more).
    pub segments: u32,
    pub shape: BevelShape,
    pub ends: BevelEnds,
}

impl Default for CapBevel {
    fn default() -> Self {
        CapBevel { width: 0.0, segments: 3, shape: BevelShape::Chamfer, ends: BevelEnds::Both }
    }
}

impl CapBevel {
    /// The width finite and in `0..=MAX_WIDTH` (anything else is no bevel), the segments in
    /// `1..=MAX_SEGMENTS`.
    pub fn sanitized(self) -> CapBevel {
        CapBevel {
            width: if self.width.is_finite() && self.width > 0.0 { self.width.min(MAX_WIDTH) } else { 0.0 },
            segments: self.segments.clamp(1, MAX_SEGMENTS),
            ..self
        }
    }
    /// Whether the bevel does anything.
    pub fn is_on(self) -> bool {
        let s = self.sanitized();
        s.width > 0.0
    }
}

/// One ring of a bevel's profile, from the side (first) to the cap (last).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileRing {
    /// How far into the cap, as a share of the width.
    pub inset: f64,
    /// How far up from the top of the side, as a share of the width.
    pub rise: f64,
    /// How far the surface normal has turned from the side's towards the cap's, in radians.
    pub angle: f64,
}

/// The rings of a bevel profile, `segments + 1` of them from the side to the cap.
pub fn profile(shape: BevelShape, segments: u32) -> Vec<ProfileRing> {
    let s = segments.clamp(1, MAX_SEGMENTS);
    (0..=s)
        .map(|j| {
            let t = f64::from(j) / f64::from(s);
            match shape {
                BevelShape::Chamfer => ProfileRing { inset: t, rise: t, angle: std::f64::consts::FRAC_PI_4 },
                BevelShape::Round => {
                    let a = t * std::f64::consts::FRAC_PI_2;
                    ProfileRing { inset: 1.0 - a.cos(), rise: a.sin(), angle: a }
                }
            }
        })
        .collect()
}

fn left(d: DVec2) -> DVec2 {
    DVec2::new(-d.y, d.x)
}

/// For a closed contour whose solid lies to the left of travel: how each point moves per unit of
/// inset, so that both edges at the point move by exactly the inset (capped at [`MAX_MITER`]).
pub fn miters(ring: &[DVec2]) -> Vec<DVec2> {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (p, a, b) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let n1 = left((a - p).normalize_or_zero());
            let n2 = left((b - a).normalize_or_zero());
            let denom = 1.0 + n1.dot(n2);
            let m = if denom > 1e-9 { (n1 + n2) / denom } else { (b - a).normalize_or_zero() * MAX_MITER };
            if m.is_finite() { m.clamp_length_max(MAX_MITER) } else { DVec2::ZERO }
        })
        .collect()
}

/// The contour moved into the solid by `inset`.
pub fn offset(ring: &[DVec2], miters: &[DVec2], inset: f64) -> Vec<DVec2> {
    ring.iter().enumerate().map(|(i, p)| *p + miters.get(i).copied().unwrap_or(DVec2::ZERO) * inset).collect()
}

/// The smallest inset at which an edge of the contour shrinks to nothing (infinite when none do).
pub fn collapse_limit(ring: &[DVec2], miters: &[DVec2]) -> f64 {
    let n = ring.len();
    let mut best = f64::INFINITY;
    for i in 0..n {
        let j = (i + 1) % n;
        let e = ring[j] - ring[i];
        let len = e.length();
        if len <= 0.0 {
            continue;
        }
        let rate = (miters.get(j).copied().unwrap_or_default() - miters.get(i).copied().unwrap_or_default()).dot(e / len);
        if rate < -1e-12 {
            best = best.min(len / -rate);
        }
    }
    best
}

fn orient(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    (b - a).perp_dot(c - a)
}

fn segments_meet(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let (lo1, hi1, lo2, hi2) = (a.min(b), a.max(b), c.min(d), c.max(d));
    if hi1.x < lo2.x || hi2.x < lo1.x || hi1.y < lo2.y || hi2.y < lo1.y {
        return false;
    }
    let (o1, o2, o3, o4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
    o1 * o2 <= 0.0 && o3 * o4 <= 0.0
}

/// Whether any two edges of the closed `rings` that are not neighbours meet; `None` when the test
/// would pass the work budget.
pub fn any_crossing(rings: &[Vec<DVec2>], work: &mut u64) -> Option<bool> {
    let segs: Vec<(usize, usize)> = rings.iter().enumerate().flat_map(|(r, ring)| (0..ring.len()).map(move |i| (r, i))).collect();
    let n = segs.len();
    if n < 2 {
        return Some(false);
    }
    let ends = |s: (usize, usize)| {
        let ring = &rings[s.0];
        (ring[s.1], ring[(s.1 + 1) % ring.len()])
    };
    let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
    for p in rings.iter().flatten() {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let side = ((n as f64).sqrt().ceil() as usize).clamp(1, 1024);
    let size = (hi - lo).max(DVec2::splat(1e-12)) / side as f64;
    let cell = |p: DVec2| {
        let c = ((p - lo) / size).floor();
        ((c.x.max(0.0) as usize).min(side - 1), (c.y.max(0.0) as usize).min(side - 1))
    };
    let mut grid: Vec<Vec<u32>> = vec![Vec::new(); side * side];
    for (k, s) in segs.iter().enumerate() {
        let (a, b) = ends(*s);
        let (c0, c1) = (cell(a.min(b)), cell(a.max(b)));
        let cells = ((c1.0 - c0.0 + 1) * (c1.1 - c0.1 + 1)) as u64;
        *work += cells;
        if *work > MAX_CHECK_WORK {
            return None;
        }
        for y in c0.1..=c1.1 {
            for x in c0.0..=c1.0 {
                grid[y * side + x].push(k as u32);
            }
        }
    }
    let neighbours = |a: (usize, usize), b: (usize, usize)| {
        let len = rings[a.0].len();
        a.0 == b.0 && ((a.1 + 1) % len == b.1 || (b.1 + 1) % len == a.1)
    };
    for bucket in &grid {
        for (x, i) in bucket.iter().enumerate() {
            for j in &bucket[x + 1..] {
                *work += 1;
                if *work > MAX_CHECK_WORK {
                    return None;
                }
                let (sa, sb) = (segs[*i as usize], segs[*j as usize]);
                if neighbours(sa, sb) {
                    continue;
                }
                let ((a, b), (c, d)) = (ends(sa), ends(sb));
                if segments_meet(a, b, c, d) {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

fn signed_area(ring: &[DVec2]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].perp_dot(ring[(i + 1) % n])).sum::<f64>() * 0.5
}

fn inside(p: DVec2, ring: &[DVec2]) -> bool {
    let n = ring.len();
    let mut c = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
    }
    c
}

/// What must not change when rings are offset (besides not crossing): each ring's turning
/// direction, and which rings hold the first point of which. Rings that pass right through each
/// other (a hole growing past the outline around a thin frame) never cross at a sampled width, but
/// they change this. `None` when it would pass the work budget.
fn shape_signature(rings: &[Vec<DVec2>], work: &mut u64) -> Option<Vec<bool>> {
    let n = rings.len();
    let boxes: Vec<(DVec2, DVec2)> =
        rings.iter().map(|r| r.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))).collect();
    let mut out: Vec<bool> = rings.iter().map(|r| signed_area(r) > 0.0).collect();
    for i in 0..n {
        let Some(p) = rings[i].first().copied() else { continue };
        for j in 0..n {
            if i == j {
                continue;
            }
            *work += 1;
            let (lo, hi) = boxes[j];
            let held = p.cmpge(lo).all() && p.cmple(hi).all() && {
                *work += rings[j].len() as u64;
                inside(p, &rings[j])
            };
            if *work > MAX_CHECK_WORK {
                return None;
            }
            out.push(held);
        }
    }
    Some(out)
}

/// The widest bevel, up to `want`, whose rings (the `profile` applied to every contour of one
/// solid) neither fold at a corner, cross, turn round nor pass through each other: see the module
/// notes. 0 when none fits.
pub fn fit_width(contours: &[Vec<DVec2>], miters: &[Vec<DVec2>], want: f64, profile: &[ProfileRing]) -> f64 {
    if !(want.is_finite() && want > 0.0) {
        return 0.0;
    }
    let limit = contours.iter().zip(miters).map(|(c, m)| collapse_limit(c, m)).fold(f64::INFINITY, f64::min) * COLLAPSE_SHARE;
    let mut w = want.min(limit);
    if !(w.is_finite() && w > 0.0) {
        return 0.0;
    }
    let mut work = 0u64;
    // An outline that already touches itself cannot be told apart from one the bevel broke; the
    // local limit is all that can be checked then.
    match any_crossing(contours, &mut work) {
        None => return 0.0,
        Some(true) => return w,
        Some(false) => {}
    }
    let Some(original) = shape_signature(contours, &mut work) else { return 0.0 };
    let insets: Vec<f64> = profile.iter().map(|r| r.inset).filter(|i| *i > 0.0).collect();
    for _ in 0..MAX_TRIES {
        let mut ok = true;
        for share in &insets {
            let rings: Vec<Vec<DVec2>> = contours.iter().zip(miters).map(|(c, m)| offset(c, m, w * share)).collect();
            let crossing = any_crossing(&rings, &mut work);
            let same = if crossing == Some(false) { shape_signature(&rings, &mut work).map(|s| s == original) } else { Some(false) };
            match (crossing, same) {
                (None, _) | (_, None) => return 0.0,
                (Some(false), Some(true)) => {}
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return w;
        }
        w *= 0.5;
    }
    0.0
}

/// One ring of a solid's side, listed from the start cap to the end cap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// How far the outline is moved into the solid.
    pub inset: f64,
    /// Where it sits along the axis, from the contour's own plane.
    pub height: f32,
    /// The V texture coordinate of the ring.
    pub v: f32,
    /// A custom shading normal for the ring: turned by this angle (radians) from the side's
    /// outward direction towards the axis (negative: towards the start cap). `None` shades
    /// automatically.
    pub normal: Option<f64>,
    /// The ring's edges are hard (shading breaks across them).
    pub hard: bool,
}

/// The levels of a bevelled side: the start bevel (cap first), the plain side in `steps` steps,
/// the end bevel (cap last). `length` is the full extent along the axis; `start` and `end` are
/// the bevel widths at each end (0: none); V runs along the profile's length.
pub fn levels(length: f32, steps: u32, start: f64, end: f64, shape: BevelShape, segments: u32) -> Vec<Level> {
    let prof = profile(shape, segments);
    let last = prof.len().saturating_sub(1);
    let round = shape == BevelShape::Round;
    let mut out: Vec<Level> = Vec::new();
    let lev = |inset: f64, height: f64, normal: Option<f64>, hard: bool| Level { inset, height: height as f32, v: 0.0, normal, hard };
    let len = f64::from(length);
    if start > 0.0 {
        for (j, r) in prof.iter().enumerate().rev() {
            let h = start * (1.0 - r.rise);
            out.push(lev(start * r.inset, h, round.then_some(-r.angle), !round && (j == 0 || j == last)));
        }
    }
    let (h0, h1) = (start, len - end);
    let steps = steps.max(1);
    for k in 0..=steps {
        if (k == 0 && start > 0.0) || (k == steps && end > 0.0) {
            continue;
        }
        out.push(lev(0.0, h0 + (h1 - h0) * f64::from(k) / f64::from(steps), None, false));
    }
    if end > 0.0 {
        for (j, r) in prof.iter().enumerate() {
            out.push(lev(end * r.inset, len - end + end * r.rise, round.then_some(r.angle), !round && (j == 0 || j == last)));
        }
    }
    // V along the profile: the length of the path the rings make, as a share of the whole.
    let mut cum = vec![0.0f64; out.len()];
    for k in 1..out.len() {
        let (a, b) = (out[k - 1], out[k]);
        cum[k] = cum[k - 1] + (b.inset - a.inset).hypot(f64::from(b.height) - f64::from(a.height));
    }
    let total = cum.last().copied().unwrap_or(0.0).max(1e-12);
    for (l, c) in out.iter_mut().zip(cum) {
        l.v = (c / total) as f32;
    }
    out
}

/// One contour of a side: its points in 3D (on the start plane), the same points in the plane's
/// own 2D frame, and U at each point plus one more for the closing edge.
pub struct Contour<'a> {
    pub base: &'a [Vec3],
    pub flat: &'a [DVec2],
    pub closed: bool,
    pub u: &'a [f32],
}

/// The 3D frame of the contours' plane: `u` and `v` carry the 2D coordinates, `axis` the height.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub u: Vec3,
    pub v: Vec3,
    pub axis: Vec3,
}

impl Frame {
    fn dir(&self, d: DVec2) -> Vec3 {
        self.u * d.x as f32 + self.v * d.y as f32
    }
}

/// The outward direction at each corner of each edge of a closed contour (solid on the left): the
/// edge's own normal where the corner is sharp, the mean of both edges' where it is smooth.
/// `out[i] = (normal at point i, normal at point i + 1)` for edge `i`.
fn outward(flat: &[DVec2]) -> Vec<(DVec2, DVec2)> {
    let n = flat.len();
    let edge: Vec<DVec2> = (0..n).map(|i| -left((flat[(i + 1) % n] - flat[i]).normalize_or_zero())).collect();
    let cos = SHARP_CORNER_DEG.to_radians().cos();
    let at = |i: usize, e: usize| {
        let (a, b) = (edge[(i + n - 1) % n], edge[i % n]);
        if a.dot(b) >= cos { (a + b).normalize_or(edge[e]) } else { edge[e] }
    };
    (0..n).map(|i| (at(i, i), at((i + 1) % n, i))).collect()
}

/// Add the side of a solid: for each contour, a ring of vertices per level and a quad per edge
/// between neighbouring levels, with UVs, hard edges and custom normals as the levels ask.
/// Returns the first vertex of each contour: point `i` of level `k` is `first + k * len + i`.
pub fn side(contours: &[Contour], levels: &[Level], frame: Frame, positions: &mut Vec<Vec3>, polys: &mut Vec<Polygon>) -> Vec<u32> {
    let mut first = Vec::with_capacity(contours.len());
    for c in contours {
        let n = c.base.len().min(c.flat.len());
        let m = if c.closed { miters(c.flat) } else { vec![DVec2::ZERO; n] };
        first.push(positions.len() as u32);
        for l in levels {
            for i in 0..n {
                let o = frame.dir(m.get(i).copied().unwrap_or_default() * l.inset);
                positions.push(c.base[i] + o + frame.axis * l.height);
            }
        }
        let base = *first.last().unwrap_or(&0);
        let edges = if c.closed { n } else { n.saturating_sub(1) };
        let out = if c.closed && levels.iter().any(|l| l.normal.is_some()) { outward(c.flat) } else { Vec::new() };
        let id = |k: usize, i: usize| base + (k * n + i % n.max(1)) as u32;
        let normal = |l: &Level, d: DVec2| l.normal.map_or(Vec3::ZERO, |a| (frame.dir(d) * a.cos() as f32 + frame.axis * a.sin() as f32).normalize_or_zero());
        for i in 0..edges {
            let (u0, u1) = (c.u.get(i).copied().unwrap_or(0.0), c.u.get(i + 1).copied().unwrap_or(1.0));
            for k in 0..levels.len().saturating_sub(1) {
                let (a, b) = (&levels[k], &levels[k + 1]);
                let mut p = Polygon::with_uvs(
                    vec![id(k, i), id(k, i + 1), id(k + 1, i + 1), id(k + 1, i)],
                    vec![Vec2::new(u0, a.v), Vec2::new(u1, a.v), Vec2::new(u1, b.v), Vec2::new(u0, b.v)],
                );
                if a.hard || b.hard {
                    let hard = EdgeTag { crease: 0.0, hard: true };
                    let plain = EdgeTag::default();
                    p.edges = Some(vec![if a.hard { hard } else { plain }, plain, if b.hard { hard } else { plain }, plain]);
                }
                if (a.normal.is_some() || b.normal.is_some())
                    && let Some((d0, d1)) = out.get(i)
                {
                    p.normals = Some(vec![normal(a, *d0), normal(a, *d1), normal(b, *d1), normal(b, *d0)]);
                }
                polys.push(p);
            }
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(s: f64) -> Vec<DVec2> {
        vec![DVec2::new(0.0, 0.0), DVec2::new(s, 0.0), DVec2::new(s, s), DVec2::new(0.0, s)]
    }

    #[test]
    fn a_square_insets_along_its_diagonals_and_collapses_at_its_centre() {
        let sq = square(1.0);
        let m = miters(&sq);
        assert!((m[0] - DVec2::new(1.0, 1.0)).length() < 1e-12, "{:?}", m[0]);
        let o = offset(&sq, &m, 0.1);
        assert!((o[0] - DVec2::new(0.1, 0.1)).length() < 1e-12 && (o[2] - DVec2::new(0.9, 0.9)).length() < 1e-12);
        assert!((collapse_limit(&sq, &m) - 0.5).abs() < 1e-12);
        // A hole (clockwise) grows.
        let hole: Vec<DVec2> = sq.iter().rev().copied().collect();
        let mh = miters(&hole);
        assert!(offset(&hole, &mh, 0.1).iter().any(|p| (*p - DVec2::new(-0.1, -0.1)).length() < 1e-12));
        assert_eq!(collapse_limit(&hole, &mh), f64::INFINITY);
    }

    #[test]
    fn the_width_is_clamped_by_corners_and_by_a_thin_wall_between_outline_and_hole() {
        let p = profile(BevelShape::Chamfer, 1);
        let sq = square(1.0);
        assert!((fit_width(std::slice::from_ref(&sq), &[miters(&sq)], 10.0, &p) - 0.4).abs() < 1e-12, "80 % of the collapse");
        assert!((fit_width(std::slice::from_ref(&sq), &[miters(&sq)], 0.1, &p) - 0.1).abs() < 1e-12);
        // A frame 0.1 wide: outline and hole may each move less than 0.05 before they meet.
        let outer = square(1.0);
        let hole: Vec<DVec2> = vec![DVec2::new(0.1, 0.1), DVec2::new(0.1, 0.9), DVec2::new(0.9, 0.9), DVec2::new(0.9, 0.1)];
        let rings = vec![outer.clone(), hole.clone()];
        let ms = vec![miters(&outer), miters(&hole)];
        let w = fit_width(&rings, &ms, 0.3, &p);
        assert!(w > 0.0 && w < 0.05, "{w}");
    }

    #[test]
    fn hostile_contours_and_numbers_give_no_bevel_or_a_finite_one() {
        let p = profile(BevelShape::Round, 64);
        assert_eq!(p.len(), 65);
        assert_eq!(profile(BevelShape::Round, u32::MAX).len(), MAX_SEGMENTS as usize + 1);
        let sq = square(1.0);
        for want in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            assert_eq!(fit_width(std::slice::from_ref(&sq), &[miters(&sq)], want, &p), 0.0);
        }
        // A spike (a point that doubles back) and repeated points give finite miters.
        let spike = vec![DVec2::ZERO, DVec2::new(1.0, 0.0), DVec2::new(2.0, 0.0), DVec2::new(1.0, 0.0), DVec2::new(1.0, 1.0)];
        assert!(miters(&spike).iter().all(|m| m.is_finite() && m.length() <= MAX_MITER + 1e-9));
        let w = fit_width(std::slice::from_ref(&spike), &[miters(&spike)], 1.0, &p);
        assert!(w.is_finite() && w >= 0.0);
        let s = CapBevel { width: f32::NAN, segments: 0, ..CapBevel::default() }.sanitized();
        assert_eq!((s.width, s.segments), (0.0, 1));
        let s = CapBevel { width: f32::INFINITY, segments: u32::MAX, ..CapBevel::default() }.sanitized();
        assert_eq!((s.width, s.segments), (0.0, MAX_SEGMENTS));
        assert_eq!(CapBevel { width: 1e30, ..CapBevel::default() }.sanitized().width, MAX_WIDTH);
    }

    #[test]
    fn levels_run_from_cap_to_cap_with_v_along_the_profile() {
        let l = levels(1.0, 2, 0.1, 0.1, BevelShape::Chamfer, 2);
        // 3 start rings, 1 middle wall ring, 3 end rings.
        assert_eq!(l.len(), 7);
        assert_eq!((l[0].inset, l[0].height), (0.1, 0.0));
        assert!((l[2].height - 0.1).abs() < 1e-6 && l[2].inset == 0.0 && l[2].hard);
        assert!((l[3].height - 0.5).abs() < 1e-6);
        assert!((l[6].height - 1.0).abs() < 1e-6 && (l[6].inset - 0.1).abs() < 1e-12);
        assert!(l[0].hard && l[6].hard && !l[1].hard && !l[3].hard);
        assert_eq!((l[0].v, l[6].v), (0.0, 1.0));
        assert!(l.windows(2).all(|w| w[0].v <= w[1].v));
        let r = levels(1.0, 1, 0.0, 0.2, BevelShape::Round, 4);
        assert_eq!(r.len(), 1 + 5);
        assert!(r.iter().all(|l| !l.hard));
        assert_eq!(r[0].normal, None);
        assert!((r[5].normal.unwrap_or(0.0) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }
}
