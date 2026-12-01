//! Importing a groom: the curves of a USD file (`.usda` or `.usdz`) become the guides of new
//! hair on a mesh object.
//!
//! Every curve is evaluated (cubic curves are sampled), placed by its prim's transform and the
//! stage's axes and units, moved into the mesh's space, and resampled by arc length to the same
//! number of points. Its first point is its root: the curve is rooted at the nearest point of the
//! mesh and moved there, and a curve whose root is farther than `max_distance` from the mesh is
//! left out (and counted in a warning). The widths of the curves, when the file has them, set the
//! hair's root and tip width.

use std::path::Path;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use modelcraft_formats::usd::curves::read_curves;
use modelcraft_hair::{Amount, GrowSpec, Guides, InterpSpec, Limits, Surface, SurfacePoint};
use modelcraft_scene::hair::HairData;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};
use modelcraft_sim::hash::SpatialHash;

use crate::command::Outcome;
use crate::document::{Document, EngineError, MAX_IMPORT_BYTES, invalid};

/// Points per imported guide when the command does not say.
pub const DEFAULT_POINTS: usize = 16;
/// Samples per cubic segment before resampling.
const SAMPLES_PER_SEGMENT: usize = 8;

/// The file at `path`, and a reader of the files beside it (relative paths inside its folder
/// only: no root, no `..`).
fn read_with_siblings(path: &str) -> Result<(Vec<u8>, impl FnMut(&str) -> Option<Vec<u8>>), EngineError> {
    let p = Path::new(path);
    let io = |e: std::io::Error| EngineError::Invalid(format!("{path}: {e}"));
    let meta = std::fs::metadata(p).map_err(io)?;
    if meta.len() > MAX_IMPORT_BYTES {
        return invalid(format!("{path} is too large"));
    }
    let bytes = std::fs::read(p).map_err(io)?;
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let resolve = move |name: &str| -> Option<Vec<u8>> {
        let rel = Path::new(name);
        if name.is_empty() || !rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            return None;
        }
        let q = dir.join(rel);
        (std::fs::metadata(&q).ok()?.len() <= MAX_IMPORT_BYTES).then(|| std::fs::read(q).ok()).flatten()
    };
    Ok((bytes, resolve))
}

/// `line` resampled to `n` points evenly spaced along it (`None` for a curve without length).
fn resample(line: &[Vec3], n: usize) -> Option<Vec<Vec3>> {
    if line.len() < 2 || n < 2 {
        return None;
    }
    let mut along = Vec::with_capacity(line.len());
    let mut total = 0.0f32;
    along.push(0.0);
    for w in line.windows(2) {
        total += w[0].distance(w[1]);
        along.push(total);
    }
    if !(total > 1e-9 && total.is_finite()) {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut seg = 0usize;
    for k in 0..n {
        let s = total * k as f32 / (n - 1) as f32;
        while seg + 2 < along.len() && along[seg + 1] < s {
            seg += 1;
        }
        let (a, b) = (along[seg], along[seg + 1]);
        let t = if b > a { ((s - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 };
        out.push(line[seg].lerp(line[seg + 1], t));
    }
    Some(out)
}

/// The triangles of `surface` near any point, for finding roots quickly.
struct Near {
    hash: SpatialHash,
    reach: f32,
}

impl Near {
    fn new(surface: &Surface, reach: f32) -> Near {
        let mut hash = SpatialHash::new(reach.max(1e-4) * 2.0);
        let p = surface.positions();
        for (i, t) in surface.triangles().iter().enumerate() {
            let c = t.map(|v| p.get(v as usize).copied().unwrap_or(Vec3::ZERO));
            hash.insert_box(i as u32, c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        }
        hash.finish();
        Near { hash, reach }
    }

    /// The point of the surface nearest `q`, if one is within reach.
    fn root(&self, surface: &Surface, q: Vec3) -> Option<SurfacePoint> {
        let mut candidates = Vec::new();
        self.hash.query(q, self.reach, |i| candidates.push(i));
        candidates.sort_unstable();
        candidates.dedup();
        let sp = surface.closest_point(q, Some(&candidates))?;
        (surface.position(&sp).distance(q) <= self.reach).then_some(sp)
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Run `hair import_curves`: new hair on `mesh` whose guides are the curves of the file at `path`.
pub(crate) fn import_curves(
    doc: &mut Document,
    mesh: ObjectId,
    path: &str,
    points: Option<usize>,
    max_distance: Option<f32>,
    name: Option<&str>,
    out: &mut Outcome,
) -> Result<(), EngineError> {
    if doc.scene.get(mesh).is_none() {
        return Err(SceneError::NoObject(mesh).into());
    }
    let lower = path.to_ascii_lowercase();
    if !(lower.ends_with(".usda") || lower.ends_with(".usd") || lower.ends_with(".usdz")) {
        return invalid(format!("{path}: hair curves are read from USD files (.usda, .usdz)"));
    }
    let evaluated = doc.eval.evaluate(&doc.scene, mesh).mesh;
    if evaluated.face_count() == 0 {
        return invalid("hair needs a mesh with faces to grow from");
    }
    let surface = Surface::from_mesh(&evaluated).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let limits = Limits::default();
    let n = points.unwrap_or(DEFAULT_POINTS).clamp(2, limits.max_points_per_strand);
    let (lo, hi) = evaluated.bounds();
    let diag = (hi - lo).length().max(1e-4);
    let reach = max_distance.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(diag * 0.05).min(diag * 10.0);

    let (bytes, mut resolve) = read_with_siblings(path)?;
    let stage = read_curves(&bytes, &mut resolve)?;
    // File space to the scene (Y up, metres), then into the mesh's own space.
    let axes = if stage.stage.z_up { Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2) } else { Mat4::IDENTITY };
    let unit = stage.stage.metres_per_unit.map(|m| m as f32).filter(|m| m.is_finite() && *m > 0.0).unwrap_or(1.0);
    let to_mesh = doc.scene.world_matrix(mesh).inverse() * Mat4::from_scale(Vec3::splat(unit)) * axes;
    if !to_mesh.is_finite() {
        return invalid("the mesh has a transform that cannot be undone");
    }
    let near = Near::new(&surface, reach);
    let (mut roots, mut pts) = (Vec::new(), Vec::new());
    let (mut far, mut flat, mut over, mut lengths) = (0usize, 0usize, 0usize, 0.0f64);
    let (mut root_w, mut tip_w, mut widths) = (0.0f64, 0.0f64, 0usize);
    for c in &stage.curves {
        let m = to_mesh * c.world;
        let scale = m.transform_vector3(Vec3::X).length();
        for i in 0..c.counts.len() {
            if roots.len() >= limits.max_guides {
                over += 1;
                continue;
            }
            let line: Vec<Vec3> = c.polyline(i, SAMPLES_PER_SEGMENT).iter().map(|p| m.transform_point3(*p)).collect();
            let Some(mut strand) = resample(&line, n) else {
                flat += 1;
                continue;
            };
            let Some(root) = near.root(&surface, strand[0]) else {
                far += 1;
                continue;
            };
            let shift = surface.position(&root) - strand[0];
            strand.iter_mut().for_each(|p| *p += shift);
            lengths += f64::from(strand.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>());
            if let Some([r, t]) = c.widths.get(i) {
                // Widths are in file units; the hair's are in the mesh's.
                root_w += f64::from(r * scale);
                tip_w += f64::from(t * scale);
                widths += 1;
            }
            roots.push(root);
            pts.extend(strand);
        }
    }
    if roots.is_empty() {
        return invalid(format!("{path}: no curve has its root within {reach} of the mesh"));
    }
    let count = roots.len();
    let guides = Guides::from_parts(roots, n, pts, &limits).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let length = (lengths / count as f64) as f32;
    let grow = GrowSpec { amount: Amount::Count(count), length, length_jitter: 0.0, points_per_strand: n, ..GrowSpec::default() };
    let mut interp = InterpSpec { amount: Amount::Count((count * 20).clamp(1000, 200_000)), ..InterpSpec::default() };
    if widths > 0 {
        interp.width.root = (root_w / widths as f64) as f32;
        interp.width.tip = (tip_w / widths as f64) as f32;
    } else {
        interp.width.root = length * 0.012;
        interp.width.tip = length * 0.003;
    }
    let data =
        HairData { grow, interp, guides, density: None, mask: None, dynamics: Default::default(), timing: Default::default(), seed: 1, baked: None, fur: None };
    let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("Groom");
    let name = doc.scene.unique_name(name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(stem));
    let id = doc.scene.add(name, ObjectKind::Hair { hair: Arc::new(data) }, Some(mesh))?;
    doc.scene.edit(id)?.material.base_color = [0.45, 0.30, 0.18, 1.0];
    out.created.push(id);
    out.warnings = stage.warnings;
    out.warnings.push(format!("{count} curve{} read as guides", plural(count)));
    if far > 0 {
        out.warnings.push(format!("{far} curve{} left out: the root is more than {reach} from the mesh", plural(far)));
    }
    if flat > 0 {
        out.warnings.push(format!("{flat} curve{} left out: no length", plural(flat)));
    }
    if over > 0 {
        out.warnings.push(format!("{over} curve{} left out: hair holds at most {} guides", plural(over), limits.max_guides));
    }
    Ok(())
}
