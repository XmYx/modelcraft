//! Curves from USD: the `BasisCurves` prims of a composed stage (hair and fur grooms), with
//! their world transforms.
//!
//! Written from the public `UsdGeom` schema documentation of `BasisCurves`: `curveVertexCounts`,
//! `points`, `widths` (with `constant`, `uniform`, `vertex` or `varying` interpolation), `type`
//! (`linear` or `cubic`, which is the default), `basis` (`bezier`, the default, `bspline` or
//! `catmullRom`) and `wrap`. Cubic curves are kept as control points and evaluated by
//! [`UsdCurves::polyline`] with the standard cubic basis matrices. Prims marked invisible are
//! left out, as the mesh reader leaves them out. The reader is bounded like the mesh reader.

use glam::{DMat4, Mat4, Vec3};

use super::{Prim, Stage, Value, compose, local_matrix};
use crate::{FormatError, Result};
use craft_mesh as cm;

/// Most curves one file may hold, in all.
pub const MAX_CURVES: usize = 2_000_000;
/// Most points a polyline of one evaluated cubic curve may have.
pub const MAX_SAMPLES: usize = 4096;

/// How a curve's control points make its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Straight lines through the points.
    Linear,
    /// Cubic Bézier: segments of four points sharing their ends (steps of three).
    Bezier,
    /// Uniform cubic B-spline (steps of one; the curve does not pass through the points).
    Bspline,
    /// Catmull–Rom (steps of one; through every point but the first and the last).
    CatmullRom,
}

/// The curves of one `BasisCurves` prim.
#[derive(Clone, Debug, PartialEq)]
pub struct UsdCurves {
    /// The prim's path in the stage.
    pub path: String,
    /// The prim's world transform (the stage's axes and units are in [`CurveStage::stage`]).
    pub world: Mat4,
    pub basis: Basis,
    /// Control points per curve; they add up to `points.len()`.
    pub counts: Vec<u32>,
    pub points: Vec<Vec3>,
    /// The width at the root and at the tip of each curve (empty when the prim has none).
    pub widths: Vec<[f32; 2]>,
}

/// The curves of a stage.
pub struct CurveStage {
    pub curves: Vec<UsdCurves>,
    pub stage: Stage,
    pub warnings: Vec<String>,
}

fn bad<T>(m: impl Into<String>) -> Result<T> {
    Err(FormatError::Malformed(format!("USD: {}", m.into())))
}

/// Read the `BasisCurves` of a `.usda` layer or a `.usdz` package with everything it composes
/// (see [`super::read_with`]).
pub fn read_curves_with(bytes: &[u8], limits: &cm::Limits, resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<CurveStage> {
    if bytes.len() > limits.max_data_bytes {
        return Err(FormatError::Unsupported(format!("USD: file larger than {} bytes", limits.max_data_bytes)));
    }
    let (roots, stage, mut warnings) = if bytes.starts_with(b"PK\x03\x04") {
        compose::package_roots(bytes, limits)?
    } else {
        compose::composed_roots(bytes, super::ROOT_LAYER, limits, resolve)?
    };
    let mut out = Vec::new();
    let mut total = (0usize, 0usize);
    for r in roots.iter().filter(|r| r.defined) {
        walk(r, "", DMat4::IDENTITY, limits, &mut out, &mut total, &mut warnings)?;
    }
    if out.is_empty() {
        warnings.push("the file holds no curves".into());
    }
    Ok(CurveStage { curves: out, stage, warnings: warnings.into_iter().map(|w| format!("USD: {w}")).collect() })
}

/// [`read_curves_with`] with the default reading limits.
pub fn read_curves(bytes: &[u8], resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<CurveStage> {
    read_curves_with(bytes, &cm::Limits::default(), resolve)
}

fn invisible(p: &Prim) -> bool {
    matches!(p.value("visibility"), Some(Value::Text(s) | Value::Ident(s)) if s == "invisible")
}

fn token<'a>(p: &'a Prim, name: &str) -> Option<&'a str> {
    p.value(name).and_then(Value::text)
}

fn walk(
    p: &Prim,
    at: &str,
    parent: DMat4,
    limits: &cm::Limits,
    out: &mut Vec<UsdCurves>,
    total: &mut (usize, usize),
    warnings: &mut Vec<String>,
) -> Result<()> {
    if invisible(p) {
        return Ok(());
    }
    let path = format!("{at}/{}", p.name);
    let world = parent * local_matrix(p, warnings);
    if p.kind == "BasisCurves"
        && let Some(c) = read_prim(p, &path, world, limits, total, warnings)?
    {
        out.push(c);
    }
    for c in p.children.iter().filter(|c| c.defined) {
        walk(c, &path, world, limits, out, total, warnings)?;
    }
    Ok(())
}

fn read_prim(p: &Prim, path: &str, world: DMat4, limits: &cm::Limits, total: &mut (usize, usize), warnings: &mut Vec<String>) -> Result<Option<UsdCurves>> {
    let Some(Value::Tuples { width: 3, data }) = p.value("points") else {
        warnings.push(format!("curves `{path}` have no points"));
        return Ok(None);
    };
    let Some(Value::Nums(counts)) = p.value("curveVertexCounts") else {
        warnings.push(format!("curves `{path}` have no curveVertexCounts"));
        return Ok(None);
    };
    let n = data.len() / 3;
    total.0 = total.0.saturating_add(counts.len());
    total.1 = total.1.saturating_add(n);
    if total.0 > MAX_CURVES || total.1 > limits.max_vertices {
        return Err(FormatError::Unsupported(format!("USD: more than {MAX_CURVES} curves or {} curve points", limits.max_vertices)));
    }
    let basis = match (token(p, "type").unwrap_or("cubic"), token(p, "basis").unwrap_or("bezier")) {
        ("linear", _) => Basis::Linear,
        (_, "bspline") => Basis::Bspline,
        (_, "catmullRom") => Basis::CatmullRom,
        (_, "bezier") => Basis::Bezier,
        (t, b) => return bad(format!("curves `{path}`: type {t} with basis {b} is not a curve this reader knows")),
    };
    if token(p, "wrap").is_some_and(|w| w == "periodic") {
        warnings.push(format!("curves `{path}` are closed loops; they are read as open curves"));
    }
    let least = if basis == Basis::Linear { 2 } else { 4 };
    let mut sum = 0usize;
    let mut ok = Vec::with_capacity(counts.len());
    for c in counts {
        if !(*c >= 0.0 && c.fract() == 0.0 && *c <= u32::MAX as f64) {
            return bad(format!("curves `{path}`: a curve has {c} points"));
        }
        let k = *c as usize;
        if basis == Basis::Bezier && k >= 4 && !(k - 1).is_multiple_of(3) {
            return bad(format!("curves `{path}`: a Bézier curve of {k} points is not 3n + 1 points"));
        }
        sum = sum.saturating_add(k);
        ok.push(k as u32);
    }
    if sum != n {
        return bad(format!("curves `{path}`: the curve counts add up to {sum} but there are {n} points"));
    }
    if ok.iter().any(|k| (*k as usize) < least) {
        return bad(format!("curves `{path}`: a curve has fewer than {least} points"));
    }
    let points: Vec<Vec3> = data.as_chunks::<3>().0.iter().map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32)).collect();
    if points.iter().any(|q| !q.is_finite()) {
        return bad(format!("curves `{path}`: a point is not a finite position"));
    }
    let widths = widths(p, &ok, path, warnings);
    Ok(Some(UsdCurves { path: path.to_string(), world: world.as_mat4(), basis, counts: ok, points, widths }))
}

/// The root and tip width of every curve, from the prim's widths and their interpolation.
fn widths(p: &Prim, counts: &[u32], path: &str, warnings: &mut Vec<String>) -> Vec<[f32; 2]> {
    let Some(attr) = p.attr("widths") else { return Vec::new() };
    let Some(values) = attr.value.as_ref().and_then(Value::nums) else { return Vec::new() };
    let interp = attr.meta.iter().find(|(k, _)| k == "interpolation").and_then(|(_, v)| v.text()).unwrap_or("vertex");
    let w = |v: f64| if v.is_finite() { (v as f32).clamp(0.0, 1e6) } else { 0.0 };
    let points: usize = counts.iter().map(|c| *c as usize).sum();
    let ignored = |warnings: &mut Vec<String>| {
        warnings.push(format!("curves `{path}`: their widths do not match the curves and are ignored"));
        Vec::new()
    };
    match interp {
        "constant" if !values.is_empty() => vec![[w(values[0]); 2]; counts.len()],
        "uniform" if values.len() == counts.len() => values.iter().map(|v| [w(*v); 2]).collect(),
        "vertex" | "varying" if values.len() == points => {
            let mut at = 0usize;
            let mut out = Vec::with_capacity(counts.len());
            for c in counts {
                let k = *c as usize;
                out.push([w(values[at]), w(values[at + k - 1])]);
                at += k;
            }
            out
        }
        "varying" => {
            // One value per segment end of every cubic curve: each curve's first and last.
            let mut at = 0usize;
            let mut out = Vec::with_capacity(counts.len());
            for c in counts {
                let k = (*c as usize).saturating_sub(2).max(2);
                match (values.get(at), values.get(at + k - 1)) {
                    (Some(a), Some(b)) => out.push([w(*a), w(*b)]),
                    _ => return ignored(warnings),
                }
                at += k;
            }
            out
        }
        _ => ignored(warnings),
    }
}

impl UsdCurves {
    /// The control points of curve `i`.
    pub fn curve(&self, i: usize) -> &[Vec3] {
        let start: usize = self.counts.iter().take(i).map(|c| *c as usize).sum();
        let len = self.counts.get(i).map_or(0, |c| *c as usize);
        self.points.get(start..start + len).unwrap_or(&[])
    }

    /// Curve `i` as a polyline: its points for a linear curve, otherwise its cubic segments
    /// sampled `per_segment` times each (at most [`MAX_SAMPLES`] points in all).
    pub fn polyline(&self, i: usize, per_segment: usize) -> Vec<Vec3> {
        let cv = self.curve(i);
        let per = per_segment.clamp(1, 64);
        // Rows: the weights of the four control points for t³, t², t and 1.
        let (m, step): ([[f32; 4]; 4], usize) = match self.basis {
            Basis::Linear => return cv.to_vec(),
            Basis::Bezier => ([[-1.0, 3.0, -3.0, 1.0], [3.0, -6.0, 3.0, 0.0], [-3.0, 3.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]], 3),
            Basis::Bspline => {
                let s = 1.0 / 6.0;
                ([[-s, 3.0 * s, -3.0 * s, s], [3.0 * s, -6.0 * s, 3.0 * s, 0.0], [-3.0 * s, 0.0, 3.0 * s, 0.0], [s, 4.0 * s, s, 0.0]], 1)
            }
            Basis::CatmullRom => ([[-0.5, 1.5, -1.5, 0.5], [1.0, -2.5, 2.0, -0.5], [-0.5, 0.0, 0.5, 0.0], [0.0, 1.0, 0.0, 0.0]], 1),
        };
        if cv.len() < 4 {
            return cv.to_vec();
        }
        let segments = (cv.len() - 4) / step + 1;
        let mut out = Vec::with_capacity((segments * per + 1).min(MAX_SAMPLES));
        for s in 0..segments {
            let q = &cv[s * step..s * step + 4];
            let first = if s == 0 { 0 } else { 1 };
            for k in first..=per {
                if out.len() >= MAX_SAMPLES {
                    return out;
                }
                let t = k as f32 / per as f32;
                let tv = [t * t * t, t * t, t, 1.0];
                let mut p = Vec3::ZERO;
                for (j, cp) in q.iter().enumerate() {
                    let weight: f32 = (0..4).map(|r| tv[r] * m[r][j]).sum();
                    p += *cp * weight;
                }
                out.push(p);
            }
        }
        out
    }
}
