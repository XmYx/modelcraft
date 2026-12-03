//! Quad remesh: rebuild a surface as quads whose edges follow its shape, its sharp creases, its
//! borders and the guide edges the user picks.
//!
//! The steps, each bounded:
//!
//! 1. **Samples.** The input is triangulated and its long edges are split until no edge is longer
//!    than a third of the target edge length, so there are several samples per output quad.
//!    Creases (edges bending more than the crease angle, or marked hard), borders and guide
//!    edges are carried through the splits as constraints.
//! 2. **Fields** ([`field`]): a smooth cross field of directions and a lattice of points that
//!    follows it, solved on a hierarchy of coarser graphs first.
//! 3. **Extraction** ([`extract`]): samples on the same lattice point become one vertex,
//!    neighbouring lattice points become edges, and the faces of that graph are traced.
//! 4. **Finish:** vertices are pulled back onto the input surface and relaxed, holes left by
//!    the extraction on a closed input are filled, and with X symmetry the half that was
//!    remeshed is mirrored and welded along X = 0.
//!
//! The result is quad-dominant: lattice singularities (where the cross field turns around a
//! point, eight on a sphere) give a few triangles and pentagons. [`QuadReport`] says how many.
//!
//! **Density** ([`Density`]): a value per input vertex (the sculpt mask, vertex colour lightness
//! or given weights, see [`DensitySpec`]) scales the edge length locally, between `1 / range`
//! and `range` times. The scale is carried through the splitting, smoothed over the samples so
//! it changes over a few faces, and every lattice comparison uses the scale of the two samples
//! it joins. With a face count the base edge length is chosen so the scaled faces add up to it.
//!
//! **Guide curves** ([`GuideCurve`]): polylines in the object's space (spline objects, taken
//! into it by the engine) are resampled, projected onto the surface (closest point, at most
//! [`GUIDE_REACH`] edge lengths away) and hold the samples nearest to them the way guide edges
//! do: a lattice line runs along the curve.
//!
//! **Progress** ([`quad_remesh_with`]): a callback hears the share done between the smoothing
//! sweeps and stops the run (with [`OpError::Cancelled`]) when it answers false.

mod extract;
mod field;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::bvh::TriBvh;
use crate::{MAX_RESULT_FACES, OpError, PolyMesh, Polygon};
use field::Con;

/// Most input triangles one remesh takes.
pub const MAX_INPUT_TRIANGLES: usize = 4_000_000;
/// Most faces one remesh may aim for (larger targets are clamped to it). The remesh runs in one
/// go and every face costs samples, time and memory; targets this large are already sampled
/// more coarsely so the samples fit their limit.
pub const MAX_TARGET_FACES: u32 = 50_000;
/// Fewest faces one remesh may aim for.
pub const MIN_TARGET_FACES: u32 = 6;
/// Most sample triangles after splitting long edges.
const MAX_SAMPLE_TRIANGLES: usize = 8_000_000;
/// Rounds of edge splitting.
const MAX_SPLIT_ROUNDS: usize = 24;
/// Samples per edge length.
const SAMPLES_PER_EDGE: f32 = 3.0;
/// Most squares of the sample length that fit the surface: [`sample_length`] samples more
/// coarsely beyond it, so the splitting stays well under [`MAX_SAMPLE_TRIANGLES`].
const SAMPLE_AREA_BUDGET: f64 = 250_000.0;
/// Times the sample length grows when the splitting still runs over its limit.
const COARSER_TRIES: usize = 3;
/// Relaxation sweeps of the result.
const RELAX_SWEEPS: usize = 3;
/// Largest density range: faces from a quarter to four times the base edge length.
pub const MAX_DENSITY_RANGE: f32 = 4.0;
/// Smoothing sweeps of the density scale over the samples (it changes over a few faces).
const SCALE_SWEEPS: usize = 16;
/// How far (in edge lengths) a guide curve may lie from the surface and still be followed.
pub const GUIDE_REACH: f32 = 2.0;
/// Most points all guide curves may have, as given.
pub const MAX_GUIDE_INPUT_POINTS: usize = 1_000_000;
/// Most points all guide curves are resampled to.
const MAX_GUIDE_POINTS: usize = 200_000;

fn default_crease() -> f32 {
    35.0
}

fn one() -> f32 {
    1.0
}

fn default_range() -> f32 {
    2.0
}

/// Edge length per region: one value per input vertex, 0..1. Where it is 1 the edges are
/// `range^-strength` times the base length (smaller faces), where it is 0 `range^strength` times
/// (larger faces); `invert` swaps the two.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Density {
    pub values: Vec<f32>,
    #[serde(default = "one")]
    pub strength: f32,
    #[serde(default)]
    pub invert: bool,
    /// Largest size factor, 1..[`MAX_DENSITY_RANGE`].
    #[serde(default = "default_range")]
    pub range: f32,
}

impl Density {
    /// The edge length factor of every value (non-numbers count as 0; odd settings are clamped).
    pub fn factors(&self) -> Vec<f32> {
        let strength = if self.strength.is_finite() { self.strength.clamp(0.0, 1.0) } else { 1.0 };
        let range = if self.range.is_finite() { self.range.clamp(1.0, MAX_DENSITY_RANGE) } else { default_range() };
        self.values
            .iter()
            .map(|v| {
                let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
                let v = if self.invert { 1.0 - v } else { v };
                range.powf(strength * (1.0 - 2.0 * v))
            })
            .collect()
    }
}

/// Where a density comes from, as a command names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DensitySource {
    /// The sculpt mask: masked regions get smaller faces.
    Mask,
    /// The lightness of the vertex colours: light regions get smaller faces.
    VertexColor,
    /// `weights`, one per vertex.
    Weights,
}

/// A density as a command gives it: its source and settings ([`DensitySpec::resolve`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DensitySpec {
    pub source: DensitySource,
    /// One value per vertex of the evaluated mesh, 0..1 (with source `weights`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weights: Vec<f32>,
    #[serde(default = "one")]
    pub strength: f32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "default_range")]
    pub range: f32,
}

impl DensitySpec {
    /// The density on the vertices of `m`; `mask` is the sculpt mask on them, if there is one.
    pub fn resolve(&self, m: &PolyMesh, mask: Option<&[f32]>) -> Result<Density, OpError> {
        let n = m.vertex_count();
        let values = match self.source {
            DensitySource::Mask => match mask {
                Some(v) if v.len() == n => v.to_vec(),
                _ => return Err(invalid("the object has no sculpt mask to set the density: paint one first, or pick another source")),
            },
            DensitySource::VertexColor => {
                vertex_lightness(m).ok_or_else(|| invalid("the object has no vertex colours to set the density: paint them first, or pick another source"))?
            }
            DensitySource::Weights => {
                if self.weights.len() != n {
                    return Err(OpError::Invalid(format!("{} density weights for {n} vertices", self.weights.len())));
                }
                self.weights.clone()
            }
        };
        let values = values.into_iter().map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).collect();
        Ok(Density { values, strength: self.strength, invert: self.invert, range: self.range })
    }
}

/// The lightness (Rec. 709 luma of the linear colour) of every vertex: the mean over its corners.
pub fn vertex_lightness(m: &PolyMesh) -> Option<Vec<f32>> {
    if !m.has_colors() {
        return None;
    }
    let n = m.vertex_count();
    let (mut sum, mut count) = (vec![0.0f32; n], vec![0u32; n]);
    for f in 0..m.face_count() as u32 {
        for h in m.face_half_edges(f) {
            let v = m.origin(h) as usize;
            let c = m.color(h);
            if v < n {
                sum[v] += 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                count[v] += 1;
            }
        }
    }
    Some(sum.into_iter().zip(count).map(|(s, c)| if c == 0 { 0.0 } else { (s / c as f32).clamp(0.0, 1.0) }).collect())
}

/// A curve that edge loops of the result follow: points in the object's space.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GuideCurve {
    pub points: Vec<[f32; 3]>,
    #[serde(default)]
    pub closed: bool,
}

/// What a quad remesh aims for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuadRemeshOptions {
    /// Faces to aim for; 0 uses `edge_length` instead.
    #[serde(default)]
    pub target_faces: u32,
    /// Edge length to aim for, in object units (used when `target_faces` is 0).
    #[serde(default)]
    pub edge_length: f32,
    /// Edges bending more than this (degrees) are kept as edge loops; 180 turns it off.
    #[serde(default = "default_crease")]
    pub crease_angle: f32,
    /// Edges of the input that edge loops of the result follow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<u32>,
    /// Make the result mirror-symmetric across X = 0.
    #[serde(default)]
    pub symmetry_x: bool,
    /// Edge length per region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<Density>,
    /// Curves that edge loops of the result follow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guide_curves: Vec<GuideCurve>,
}

impl Default for QuadRemeshOptions {
    fn default() -> Self {
        QuadRemeshOptions {
            target_faces: 2000,
            edge_length: 0.0,
            crease_angle: default_crease(),
            guides: Vec::new(),
            symmetry_x: false,
            density: None,
            guide_curves: Vec::new(),
        }
    }
}

/// Reports the share done (0..1) to a progress callback and stops the run when it answers false.
pub(crate) struct Watch<'a> {
    report: &'a mut dyn FnMut(f32) -> bool,
    lo: f32,
    hi: f32,
}

impl Watch<'_> {
    /// Start a stage covering `lo..hi` of the run.
    pub(crate) fn stage(&mut self, lo: f32, hi: f32) -> Result<(), OpError> {
        self.lo = lo;
        self.hi = hi;
        self.at(0.0)
    }
    /// `t` (0..1) of the current stage is done.
    pub(crate) fn at(&mut self, t: f32) -> Result<(), OpError> {
        let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
        if (self.report)(self.lo + (self.hi - self.lo) * t) { Ok(()) } else { Err(OpError::Cancelled) }
    }
}

/// What a quad remesh made.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuadReport {
    pub faces: usize,
    pub quads: usize,
    pub triangles: usize,
    /// Faces with five or more corners.
    pub others: usize,
    /// Share of the inner vertices with four edges (0..1).
    pub valence4: f32,
    /// The edge length the lattice used.
    pub edge_length: f32,
    /// Holes the extraction left on a closed input, filled afterwards.
    pub filled: usize,
}

impl QuadReport {
    /// Share of the faces that are quads, in percent.
    pub fn quad_percent(&self) -> f32 {
        if self.faces == 0 { 0.0 } else { self.quads as f32 * 100.0 / self.faces as f32 }
    }
}

fn invalid(s: &str) -> OpError {
    OpError::Invalid(s.into())
}

/// Rebuild `m` as quads. See the module documentation.
pub fn quad_remesh(m: &PolyMesh, opts: &QuadRemeshOptions) -> Result<(PolyMesh, QuadReport), OpError> {
    quad_remesh_with(m, opts, &mut |_| true)
}

/// [`quad_remesh`], telling `progress` the share done (0..1) between steps and smoothing sweeps;
/// when it answers false the run stops with [`OpError::Cancelled`]. The result does not depend
/// on the callback.
pub fn quad_remesh_with(m: &PolyMesh, opts: &QuadRemeshOptions, progress: &mut dyn FnMut(f32) -> bool) -> Result<(PolyMesh, QuadReport), OpError> {
    let mut watch = Watch { report: progress, lo: 0.0, hi: 0.05 };
    watch.at(0.0)?;
    if m.face_count() == 0 {
        return Err(invalid("there is nothing to remesh"));
    }
    let tri_count = m.triangle_count();
    if tri_count > MAX_INPUT_TRIANGLES {
        return Err(OpError::Invalid(format!("the object has {tri_count} triangles; quad remesh takes at most {MAX_INPUT_TRIANGLES}: decimate it first")));
    }
    if m.positions().iter().any(|p| !p.is_finite()) {
        return Err(invalid("the object has a point that is not a number"));
    }
    let crease = if opts.crease_angle.is_finite() { opts.crease_angle.clamp(0.0, 180.0) } else { default_crease() };
    // Edge length factors on the input's vertices.
    let factors = match &opts.density {
        None => None,
        Some(d) => {
            if d.values.len() != m.vertex_count() {
                return Err(OpError::Invalid(format!("{} density values for {} vertices", d.values.len(), m.vertex_count())));
            }
            Some(d.factors())
        }
    };
    let input_points: usize = opts.guide_curves.iter().map(|c| c.points.len()).fold(0usize, usize::saturating_add);
    if input_points > MAX_GUIDE_INPUT_POINTS {
        return Err(OpError::Invalid(format!("the guide curves have {input_points} points; quad remesh takes at most {MAX_GUIDE_INPUT_POINTS}")));
    }
    // Guide edges as segments, so they still match after the symmetry cut renumbers vertices.
    let mut guides: Vec<(Vec3, Vec3)> = Vec::new();
    let mut seen = HashSet::new();
    for e in &opts.guides {
        if (*e as usize) < m.edge_count() && seen.insert(*e) {
            let (a, b) = m.edge_vertices(*e);
            guides.push((m.position(a), m.position(b)));
        }
    }
    let closed = (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e));
    let src = if opts.symmetry_x {
        let (lo, hi) = m.bounds();
        if !(lo.x < 0.0 && hi.x > 0.0) {
            return Err(invalid("X symmetry needs an object that crosses the X = 0 plane"));
        }
        let mirrored: Vec<(Vec3, Vec3)> = guides.iter().map(|(a, b)| (*a * Vec3::new(-1.0, 1.0, 1.0), *b * Vec3::new(-1.0, 1.0, 1.0))).collect();
        guides.extend(mirrored);
        crate::trim::trim_plane(m, Vec3::ZERO, Vec3::NEG_X, false)?
    } else {
        m.clone()
    };
    let (tris, _) = src.triangulate();
    let pos = src.positions().to_vec();
    let area: f64 = tris.iter().map(|t| tri_area(&pos, t) as f64).sum();
    if !(area.is_finite() && area > 0.0) {
        return Err(invalid("the object has no area to remesh"));
    }
    // The factors on `src` (the symmetry cut renumbers vertices and makes new ones).
    let scale: Option<Vec<f32>> = factors.map(|f| if opts.symmetry_x { carry_factors(&src, m, &f) } else { f });
    // Area as faces of the base edge length count it: a face scaled by `f` covers `f²` of them.
    let weighted: f64 = match &scale {
        None => area,
        Some(f) => tris
            .iter()
            .map(|t| {
                let inv = t.iter().map(|v| f.get(*v as usize).map_or(1.0, |s| 1.0 / (s * s) as f64)).sum::<f64>() / 3.0;
                tri_area(&pos, t) as f64 * inv
            })
            .sum(),
    };
    let (smin, smax) = scale.as_ref().map_or((1.0f32, 1.0f32), |f| (f.iter().copied().fold(f32::INFINITY, f32::min), f.iter().copied().fold(0.0f32, f32::max)));
    let (smin, smax) = if smin.is_finite() && smin > 0.0 && smax.is_finite() && smax >= smin { (smin, smax) } else { (1.0, 1.0) };
    let half = if opts.symmetry_x { 2.0 } else { 1.0 };
    let h = if opts.target_faces > 0 {
        edge_for_target(weighted, opts.target_faces, half)
    } else {
        let h = opts.edge_length;
        if !(h.is_finite() && h > 0.0) {
            return Err(invalid("the edge length must be a positive number (or aim for a face count)"));
        }
        h
    };
    let expected = weighted / (h as f64 * h as f64) * half;
    if expected > MAX_TARGET_FACES as f64 * 1.5 || !(h.is_finite() && h > 0.0) {
        return Err(OpError::Invalid(format!("the edge length is too small for this object: it would make more than {MAX_TARGET_FACES} faces")));
    }
    if expected < MIN_TARGET_FACES as f64 * 0.5 {
        return Err(invalid("the edge length is too large for this object: aim for more faces"));
    }

    // 1. Samples and their constraints. A surface that still splits into too many samples is
    // sampled more coarsely rather than refused.
    let bvh = TriBvh::from_mesh(&src, glam::Mat4::IDENTITY);
    let curves = project_curves(&opts.guide_curves, opts.symmetry_x, &bvh, h, smin, smax);
    let constrained = constrained_edges(&src, crease, &guides);
    let vscale = scale.clone().unwrap_or_else(|| vec![1.0; pos.len()]);
    let mut len = sample_length(weighted, h);
    let mut tries = 0;
    let (spos, stris, scon, sscale) = loop {
        match split_long(pos.clone(), tris.clone(), constrained.clone(), vscale.clone(), len) {
            Ok(s) => break s,
            Err(SplitError::TooMany) if tries < COARSER_TRIES => {
                tries += 1;
                len *= 1.5;
            }
            Err(SplitError::TooMany) => {
                return Err(invalid("the object needs too many samples for this many faces: aim for fewer faces or decimate it first"));
            }
        }
    };
    let mut graph = sample_graph(spos, &stris, &scon, sscale);
    if scale.is_some() {
        smooth_scale(&mut graph, SCALE_SWEEPS);
    }
    if !curves.is_empty() {
        constrain_curves(&mut graph, &stris, &curves);
    }

    // 2. Fields.
    watch.stage(0.05, 0.1)?;
    let hier = field::Hierarchy::new(graph);
    watch.stage(0.1, 0.45)?;
    let o = field::orientation(&hier, &mut watch)?;
    watch.stage(0.45, 0.85)?;
    let p = field::position(&hier, &o, h, &mut watch)?;

    // 3. Extraction.
    watch.stage(0.85, 0.9)?;
    let Some(g0) = hier.levels.first() else { return Err(invalid("there is nothing to remesh")) };
    let net = extract::net(g0, &o, &p, h);
    watch.stage(0.9, 0.95)?;
    let (net, faces) = extract::faces(&net, h);
    if faces.len() < 3 {
        return Err(invalid("the remesh found no faces: aim for more faces"));
    }

    // 4. Finish.
    watch.stage(0.95, 1.0)?;
    let (mut verts, mut faces, rank, vscale) = compact(&net, faces);
    relax(&mut verts, &faces, &rank, &bvh);
    if opts.symmetry_x {
        (verts, faces) = mirror_x(verts, faces, &vscale, h);
    }
    if faces.len() > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(faces.len()));
    }
    let polys: Vec<Polygon> = faces.into_iter().map(Polygon::new).collect();
    let (mut out, _) = PolyMesh::build(verts, polys)?;
    let mut filled = 0;
    if closed && (0..out.edge_count() as u32).any(|e| out.is_boundary_edge(e)) {
        let (c, done) = crate::holes::close_holes(&out, 0)?;
        out = c;
        filled = done.filled;
    }
    let mut report = report_of(&out);
    report.edge_length = h;
    report.filled = filled;
    watch.at(1.0)?;
    Ok((out, report))
}

/// The factors of `m`'s vertices on `src` (made from `m` by the symmetry cut): by position, and
/// for the points the cut made, the mean of their neighbours.
fn carry_factors(src: &PolyMesh, m: &PolyMesh, f: &[f32]) -> Vec<f32> {
    let by_pos: HashMap<[u32; 3], f32> = m.positions().iter().zip(f).map(|(p, v)| (key(*p), *v)).collect();
    let known: Vec<Option<f32>> = src.positions().iter().map(|p| by_pos.get(&key(*p)).copied()).collect();
    (0..src.vertex_count())
        .map(|v| {
            known.get(v).copied().flatten().unwrap_or_else(|| {
                let (s, c) =
                    src.vertex_neighbors(v as u32).filter_map(|w| known.get(w as usize).copied().flatten()).fold((0.0f32, 0u32), |(s, c), x| (s + x, c + 1));
                if c > 0 { s / c as f32 } else { 1.0 }
            })
        })
        .collect()
}

/// Smooth the samples' scale (in log space) so it changes over a few faces, not at one edge.
fn smooth_scale(g: &mut field::Graph, sweeps: usize) {
    let mut l: Vec<f32> = g.scale.iter().map(|s| s.max(1e-6).ln()).collect();
    for _ in 0..sweeps {
        let prev = l.clone();
        for (i, li) in l.iter_mut().enumerate() {
            let nb = g.neighbors(i);
            if nb.is_empty() {
                continue;
            }
            let mean = nb.iter().map(|j| prev.get(*j as usize).copied().unwrap_or(0.0)).sum::<f32>() / nb.len() as f32;
            *li = 0.5 * prev[i] + 0.5 * mean;
        }
    }
    g.scale = l.into_iter().map(f32::exp).collect();
}

/// The guide curves resampled (a few points per sample spacing), projected onto the surface and
/// cut where they leave it: points with their curve direction. With X symmetry the curves are
/// mirrored too, and only the half on x ≥ 0 (the part remeshed) is kept.
fn project_curves(curves: &[GuideCurve], symmetry: bool, bvh: &TriBvh, h: f32, smin: f32, smax: f32) -> Vec<(Vec3, Vec3)> {
    let mut lines: Vec<Vec<Vec3>> = Vec::new();
    for c in curves {
        let mut pts: Vec<Vec3> = c.points.iter().map(|p| Vec3::from_array(*p)).filter(|p| p.is_finite()).collect();
        if c.closed
            && pts.len() > 2
            && let Some(first) = pts.first().copied()
        {
            pts.push(first);
        }
        if pts.len() >= 2 {
            if symmetry {
                lines.push(pts.iter().map(|p| *p * Vec3::new(-1.0, 1.0, 1.0)).collect());
            }
            lines.push(pts);
        }
    }
    let seg_len = |a: Vec3, b: Vec3| {
        let l = (b - a).length();
        if l.is_finite() { l } else { 0.0 }
    };
    let total: f32 = lines.iter().flat_map(|l| l.windows(2).map(|w| seg_len(w[0], w[1]))).sum();
    if !(total.is_finite() && total > 0.0) {
        return Vec::new();
    }
    let step = (h * smin / (2.0 * SAMPLES_PER_EDGE)).max(total / MAX_GUIDE_POINTS as f32);
    let reach = GUIDE_REACH * h * smax;
    let mut out: Vec<(Vec3, Vec3)> = Vec::new();
    let mut budget = MAX_GUIDE_POINTS;
    for line in &lines {
        // Runs of projected points, cut where the curve leaves the surface or the kept half.
        let mut runs: Vec<Vec<Vec3>> = vec![Vec::new()];
        let take = |q: Vec3, runs: &mut Vec<Vec<Vec3>>| {
            let hit = if symmetry && q.x < 0.0 { None } else { bvh.closest(q).filter(|hit| hit.distance <= reach) };
            match hit {
                Some(hit) => {
                    if let Some(run) = runs.last_mut() {
                        run.push(hit.point);
                    }
                }
                None => {
                    if runs.last().is_some_and(|r| !r.is_empty()) {
                        runs.push(Vec::new());
                    }
                }
            }
        };
        for w in line.windows(2) {
            let l = seg_len(w[0], w[1]);
            let n = ((l / step).ceil() as usize).clamp(1, budget.max(1));
            for k in 0..n {
                if budget == 0 {
                    break;
                }
                budget -= 1;
                take(w[0].lerp(w[1], k as f32 / n as f32), &mut runs);
            }
        }
        if let Some(last) = line.last().copied() {
            take(last, &mut runs);
        }
        for run in runs {
            if run.len() < 2 {
                continue;
            }
            for i in 0..run.len() {
                let (a, b) = (run[i.saturating_sub(1)], run[(i + 1).min(run.len() - 1)]);
                let d = (b - a).normalize_or_zero();
                if d != Vec3::ZERO {
                    out.push((run[i], d));
                }
            }
        }
    }
    out
}

/// Hold the samples nearest to the projected guide curve points: a lattice line runs through the
/// curve point along the curve. Samples already on a crease, border or guide edge keep theirs.
fn constrain_curves(g: &mut field::Graph, tris: &[[u32; 3]], pts: &[(Vec3, Vec3)]) {
    let corner = |i: u32| g.x.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    let bvh = TriBvh::build(tris.iter().map(|t| t.map(corner)).collect());
    // Per sample: the nearest curve point and its direction.
    let mut best: HashMap<u32, (f32, Vec3, Vec3)> = HashMap::new();
    for (q, d) in pts {
        let Some(hit) = bvh.closest(*q) else { continue };
        let Some(t) = tris.get(hit.tri as usize) else { continue };
        let Some(v) = t.iter().copied().min_by(|a, b| (corner(*a) - *q).length_squared().total_cmp(&(corner(*b) - *q).length_squared()).then(a.cmp(b))) else {
            continue;
        };
        let dist = (corner(v) - *q).length_squared();
        let e = best.entry(v).or_insert((f32::MAX, *q, *d));
        if dist < e.0 {
            *e = (dist, *q, *d);
        }
    }
    let mut list: Vec<_> = best.into_iter().collect();
    list.sort_unstable_by_key(|(v, _)| *v);
    for (v, (_, point, dir)) in list {
        if let Some(c) = g.con.get_mut(v as usize)
            && c.rank() == 0
        {
            *c = Con::Line { dir, point };
        }
    }
}

/// The edge length that gives `target` faces (clamped to the limits) on a surface of `area`,
/// `half` being 2 when only half of it is remeshed.
fn edge_for_target(area: f64, target: u32, half: f64) -> f32 {
    let target = target.clamp(MIN_TARGET_FACES, MAX_TARGET_FACES) as f64 / half;
    (area / target).sqrt() as f32
}

/// The sample length for edges of `h` on a surface of `area`: a third of `h`, or longer when
/// that would put more than [`SAMPLE_AREA_BUDGET`] samples on the surface.
fn sample_length(area: f64, h: f32) -> f32 {
    let fine = h / SAMPLES_PER_EDGE;
    let coarse = (area / SAMPLE_AREA_BUDGET).sqrt() as f32;
    if coarse.is_finite() { fine.max(coarse) } else { fine }
}

/// Why [`split_long`] stopped.
#[derive(Debug, PartialEq)]
enum SplitError {
    /// The samples would pass [`MAX_SAMPLE_TRIANGLES`].
    TooMany,
}

fn tri_area(pos: &[Vec3], t: &[u32; 3]) -> f32 {
    let p = |i: u32| pos.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
}

/// Position key for matching guide segments by their end points.
fn key(p: Vec3) -> [u32; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// The edges of `m` (as sorted vertex pairs) that are borders, creases, hard or guides.
fn constrained_edges(m: &PolyMesh, crease: f32, guides: &[(Vec3, Vec3)]) -> HashSet<(u32, u32)> {
    let guide_keys: HashSet<([u32; 3], [u32; 3])> = guides.iter().flat_map(|(a, b)| [(key(*a), key(*b)), (key(*b), key(*a))]).collect();
    let cos = crease.to_radians().cos();
    let normals: Vec<Vec3> = (0..m.face_count() as u32).map(|f| m.face_normal(f)).collect();
    let mut out = HashSet::new();
    for e in 0..m.edge_count() as u32 {
        let (a, b) = m.edge_vertices(e);
        let mut hold = m.is_boundary_edge(e) || m.edge_hard(e) || guide_keys.contains(&(key(m.position(a)), key(m.position(b))));
        if !hold && crease < 180.0 {
            let h = m.edge_half_edge(e);
            let (f, g) = (m.face_of(h), m.face_of(m.twin(h)));
            if let (Some(nf), Some(ng)) = (normals.get(f as usize), normals.get(g as usize)) {
                hold = nf.dot(*ng) < cos;
            }
        }
        if hold {
            out.insert((a.min(b), a.max(b)));
        }
    }
    out
}

/// Split every edge longer than `len` at its middle until none is left (each triangle is split
/// by a template for its 1, 2 or 3 long edges, so neighbours stay joined). Constrained edges
/// pass their constraint to both halves.
/// `scale` (one per point) scales `len` locally: an edge splits when it is longer than `len`
/// times the smaller scale of its ends, and a new point takes the mean scale of the two.
#[allow(clippy::type_complexity)]
fn split_long(
    mut pos: Vec<Vec3>,
    mut tris: Vec<[u32; 3]>,
    mut con: HashSet<(u32, u32)>,
    mut scale: Vec<f32>,
    len: f32,
) -> Result<(Vec<Vec3>, Vec<[u32; 3]>, HashSet<(u32, u32)>, Vec<f32>), SplitError> {
    let len2 = len * len;
    let sorted = |a: u32, b: u32| (a.min(b), a.max(b));
    let p = |pos: &[Vec3], i: u32| pos.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    let s = |scale: &[f32], i: u32| scale.get(i as usize).copied().unwrap_or(1.0);
    scale.resize(pos.len(), 1.0);
    for _ in 0..MAX_SPLIT_ROUNDS {
        let mut mid: HashMap<(u32, u32), u32> = HashMap::new();
        for t in &tris {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let e = sorted(a, b);
                let sab = s(&scale, a).min(s(&scale, b));
                if !mid.contains_key(&e) && (p(&pos, a) - p(&pos, b)).length_squared() > len2 * sab * sab {
                    mid.insert(e, pos.len() as u32);
                    pos.push((p(&pos, a) + p(&pos, b)) * 0.5);
                    scale.push((s(&scale, a) + s(&scale, b)) * 0.5);
                }
            }
        }
        if mid.is_empty() {
            return Ok((pos, tris, con, scale));
        }
        if pos.len() > MAX_SAMPLE_TRIANGLES / 2 || tris.len() > MAX_SAMPLE_TRIANGLES / 4 {
            return Err(SplitError::TooMany);
        }
        // Split constraints, in a fixed order.
        let mut split: Vec<((u32, u32), u32)> = mid.iter().map(|(e, m)| (*e, *m)).collect();
        split.sort_unstable();
        for ((a, b), m) in split {
            if con.remove(&(a, b)) {
                con.insert(sorted(a, m));
                con.insert(sorted(m, b));
            }
        }
        let mut next = Vec::with_capacity(tris.len() * 2);
        for t in &tris {
            let m = [0, 1, 2].map(|k| mid.get(&sorted(t[k], t[(k + 1) % 3])).copied());
            match m.iter().filter(|x| x.is_some()).count() {
                0 => next.push(*t),
                3 => {
                    let [Some(ab), Some(bc), Some(ca)] = m else { continue };
                    let [a, b, c] = *t;
                    next.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
                }
                1 => {
                    // Rotate so the long edge is the first.
                    let k = (0..3).find(|k| m[*k].is_some()).unwrap_or(0);
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let Some(ab) = m[k] else { continue };
                    next.extend([[a, ab, c], [ab, b, c]]);
                }
                _ => {
                    // Two long edges: rotate so the short one is the last (c → a).
                    let k = (0..3).find(|k| m[(*k + 2) % 3].is_none()).unwrap_or(0);
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let (Some(ab), Some(bc)) = (m[k], m[(k + 1) % 3]) else { continue };
                    next.extend([[ab, b, bc], [a, ab, bc], [a, bc, c]]);
                }
            }
        }
        tris = next;
    }
    Ok((pos, tris, con, scale))
}

/// The sample graph: normals and areas from the triangles, constraints from the constrained
/// edges at each vertex.
fn sample_graph(pos: Vec<Vec3>, tris: &[[u32; 3]], con_edges: &HashSet<(u32, u32)>, scale: Vec<f32>) -> field::Graph {
    let n = pos.len();
    let mut normal = vec![Vec3::ZERO; n];
    let mut area = vec![0.0f32; n];
    let mut edges = Vec::with_capacity(tris.len() * 3);
    for t in tris {
        let c = (pos[t[1] as usize] - pos[t[0] as usize]).cross(pos[t[2] as usize] - pos[t[0] as usize]);
        for k in 0..3 {
            normal[t[k] as usize] += c;
            area[t[k] as usize] += c.length() / 6.0;
            edges.push((t[k], t[(k + 1) % 3]));
        }
    }
    let normal: Vec<Vec3> = normal.into_iter().map(|v| v.normalize_or(Vec3::Z)).collect();
    // Directions of the constrained edges at each vertex.
    let mut dirs: Vec<Vec<Vec3>> = vec![Vec::new(); n];
    let mut sorted: Vec<&(u32, u32)> = con_edges.iter().collect();
    sorted.sort_unstable();
    for (a, b) in sorted {
        let (a, b) = (*a as usize, *b as usize);
        if a >= n || b >= n {
            continue;
        }
        let d = (pos[b] - pos[a]).normalize_or_zero();
        if d != Vec3::ZERO {
            dirs[a].push(d);
            dirs[b].push(-d);
        }
    }
    let con = (0..n)
        .map(|v| {
            let point = pos[v];
            match dirs[v][..] {
                [] => Con::Free,
                [d] => Con::Line { dir: d, point },
                // Two edges going on in a near-straight line: a line along their mean.
                [d, e] if d.dot(e) < -0.85 => Con::Line { dir: (d - e).normalize_or(d), point },
                [d, ..] => Con::Corner { dir: d, point },
            }
        })
        .collect();
    field::Graph::new(pos, normal, area, con, scale, &edges)
}

/// Keep only the vertices the faces use, renumbered; returns positions, faces, constraint ranks
/// and density scales.
#[allow(clippy::type_complexity)]
fn compact(net: &extract::Net, faces: Vec<Vec<u32>>) -> (Vec<Vec3>, Vec<Vec<u32>>, Vec<u8>, Vec<f32>) {
    let mut id = vec![u32::MAX; net.pos.len()];
    let (mut pos, mut rank, mut scale) = (Vec::new(), Vec::new(), Vec::new());
    let faces = faces
        .into_iter()
        .map(|f| {
            f.into_iter()
                .map(|v| {
                    let s = &mut id[v as usize];
                    if *s == u32::MAX {
                        *s = pos.len() as u32;
                        pos.push(net.pos[v as usize]);
                        rank.push(net.rank[v as usize]);
                        scale.push(net.scale.get(v as usize).copied().unwrap_or(1.0));
                    }
                    *s
                })
                .collect()
        })
        .collect();
    (pos, faces, rank, scale)
}

/// Pull the vertices onto the surface, then even them out: a free vertex moves to the middle of
/// its neighbours and back onto the surface. Constrained vertices stay on their creases.
fn relax(pos: &mut [Vec3], faces: &[Vec<u32>], rank: &[u8], bvh: &TriBvh) {
    let n = pos.len();
    let mut nb: Vec<Vec<u32>> = vec![Vec::new(); n];
    for f in faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            nb[*v as usize].push(w);
            nb[w as usize].push(*v);
        }
    }
    for l in &mut nb {
        l.sort_unstable();
        l.dedup();
    }
    let onto = |p: Vec3| bvh.closest(p).map_or(p, |hit| hit.point);
    for p in pos.iter_mut() {
        *p = onto(*p);
    }
    for _ in 0..RELAX_SWEEPS {
        for v in 0..n {
            if rank[v] > 0 || nb[v].is_empty() {
                continue;
            }
            let c = nb[v].iter().map(|w| pos[*w as usize]).sum::<Vec3>() / nb[v].len() as f32;
            pos[v] = onto(pos[v] * 0.5 + c * 0.5);
        }
    }
}

/// Mirror a half result (on x ≥ 0) across X = 0, sharing the border vertices on the plane.
fn mirror_x(mut pos: Vec<Vec3>, faces: Vec<Vec<u32>>, scale: &[f32], h: f32) -> (Vec<Vec3>, Vec<Vec<u32>>) {
    // Border edges: used by one face only.
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for f in &faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            *count.entry((*v.min(&w), *v.max(&w))).or_default() += 1;
        }
    }
    let mut seam = vec![false; pos.len()];
    for f in &faces {
        for (i, v) in f.iter().enumerate() {
            let w = f[(i + 1) % f.len()];
            if count.get(&(*v.min(&w), *v.max(&w))) == Some(&1) {
                for u in [*v, w] {
                    if pos[u as usize].x.abs() < 0.3 * h * scale.get(u as usize).copied().unwrap_or(1.0) {
                        seam[u as usize] = true;
                    }
                }
            }
        }
    }
    let n = pos.len();
    let mut twin = vec![0u32; n];
    for v in 0..n {
        if seam[v] {
            pos[v].x = 0.0;
            twin[v] = v as u32;
        } else {
            pos[v].x = pos[v].x.max(0.0);
            twin[v] = pos.len() as u32;
            let q = pos[v];
            pos.push(Vec3::new(-q.x, q.y, q.z));
        }
    }
    let mut out = faces.clone();
    out.extend(faces.into_iter().map(|f| f.into_iter().rev().map(|v| twin[v as usize]).collect()));
    (pos, out)
}

/// Count the faces by corners and the inner vertices with four edges.
pub fn report_of(m: &PolyMesh) -> QuadReport {
    let mut r = QuadReport { faces: m.face_count(), ..QuadReport::default() };
    for f in 0..m.face_count() as u32 {
        match m.face_len(f) {
            3 => r.triangles += 1,
            4 => r.quads += 1,
            _ => r.others += 1,
        }
    }
    let (mut inner, mut four) = (0usize, 0usize);
    for v in 0..m.vertex_count() as u32 {
        if m.is_boundary_vertex(v) {
            continue;
        }
        inner += 1;
        if m.vertex_neighbors(v).count() == 4 {
            four += 1;
        }
    }
    r.valence4 = if inner == 0 { 0.0 } else { four as f32 / inner as f32 };
    r
}
