//! 2D booleans of closed splines: union, subtract and intersect in the plane of the first one.
//!
//! The closed curves of each spline are flattened, laid in the first spline's plane, filled and
//! given a thickness (a prism), and the prisms are combined with the exact mesh boolean. The top
//! of the result, read back as the loops around its upward faces, is the answer: a new spline of
//! straight edges (holes stay holes). Reusing the mesh boolean gives its exact decisions for
//! touching and overlapping outlines.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3};
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::boolean::{self, BoolOp};
use modelcraft_scene::splines::SplineSource;
use modelcraft_scene::{ObjectId, ObjectKind, Polyline, SceneError, Spline, Tessellation};
use modelcraft_spline::Segment;

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

/// Most splines one boolean combines.
pub const MAX_INPUTS: usize = 16;

/// Closed curves of a spline in world space.
fn world_lines(doc: &mut Document, id: ObjectId) -> Result<Vec<Polyline>, EngineError> {
    let name = doc.scene.get(id).map(|o| o.name.clone()).ok_or(SceneError::NoObject(id))?;
    let eval = doc.eval.spline(&doc.scene, id).ok_or_else(|| EngineError::Invalid(format!("{name} is not a spline")))?;
    if let Some(e) = &eval.error {
        return invalid(format!("{name}: {e}"));
    }
    let w = doc.scene.world_matrix(id);
    let lines: Vec<Polyline> = eval
        .lines
        .iter()
        .filter(|l| l.closed && l.points.len() >= 3)
        .map(|l| Polyline { points: l.points.iter().map(|p| w.transform_point3(*p)).collect(), closed: true })
        .collect();
    if lines.is_empty() {
        return invalid(format!("{name} has no closed curve to combine"));
    }
    Ok(lines)
}

/// Most edges the top of a result may have; the outline is found by comparing every edge with
/// every corner, so this bounds that work.
pub const MAX_TOP_EDGES: usize = 8192;

type Key = (i64, i64);

/// The outline loops of the faces of `m` that face +Z and lie on its top (z = `top`).
///
/// Found from geometry, not from the mesh's connectivity: a boolean may leave a seam between two
/// top faces whose corners do not match (a T-junction). Every top edge is split at the corners
/// that lie on it, pieces met in both directions are inner and cancel, and what is left is
/// chained into loops. Corners in the middle of a straight run are dropped.
fn top_loops(m: &PolyMesh, top: f32) -> Result<Vec<Vec<Vec3>>, EngineError> {
    let scale = m.positions().iter().fold(1.0f32, |a, p| a.max(p.x.abs()).max(p.y.abs()));
    let eps = 1e-5 * scale;
    let is_top = |f: u32| m.face_normal(f).z > 0.999 && (m.face_center(f).z - top).abs() < 1e-4 * top.abs().max(1.0);
    let key = |p: Vec2| -> Key { ((p.x / eps).round() as i64, (p.y / eps).round() as i64) };
    // Directed top edges and the distinct corners.
    let mut edges: Vec<(Vec2, Vec2)> = Vec::new();
    let mut corners: Vec<Vec2> = Vec::new();
    let mut seen: HashSet<Key> = HashSet::new();
    for f in 0..m.face_count() as u32 {
        if !is_top(f) {
            continue;
        }
        let pts: Vec<Vec2> = m.face_half_edges(f).map(|h| m.position(m.origin(h)).truncate()).collect();
        for (i, a) in pts.iter().enumerate() {
            let b = pts.get((i + 1) % pts.len()).copied().unwrap_or(*a);
            edges.push((*a, b));
            if seen.insert(key(*a)) {
                corners.push(*a);
            }
        }
        if edges.len() > MAX_TOP_EDGES {
            return invalid(format!("the result has more than {MAX_TOP_EDGES} edges on top"));
        }
    }
    // Split every edge at the corners on it, then cancel the pieces met both ways.
    let mut pieces: HashMap<(Key, Key), (Vec2, Vec2, i32)> = HashMap::new();
    for (a, b) in edges {
        let d = b - a;
        let len2 = d.length_squared();
        if len2 <= eps * eps {
            continue;
        }
        let mut cuts: Vec<(f32, Vec2)> = corners
            .iter()
            .filter_map(|c| {
                let t = (*c - a).dot(d) / len2;
                let off = (a + d * t).distance(*c);
                (t > 0.0 && t < 1.0 && off < eps && c.distance(a) > eps && c.distance(b) > eps).then_some((t, *c))
            })
            .collect();
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut prev = a;
        for p in cuts.into_iter().map(|c| c.1).chain(std::iter::once(b)) {
            let (kp, kq) = (key(prev), key(p));
            if kp != kq {
                match pieces.get_mut(&(kq, kp)) {
                    Some(e) if e.2 > 0 => e.2 -= 1,
                    _ => pieces.entry((kp, kq)).or_insert((prev, p, 0)).2 += 1,
                }
            }
            prev = p;
        }
    }
    // Chain what is left; every piece is used once, so the walk is bounded.
    let mut from: HashMap<Key, Vec<(Vec2, Vec2)>> = HashMap::new();
    let mut left = 0usize;
    for (a, b, n) in pieces.into_values() {
        for _ in 0..n.max(0) {
            from.entry(key(a)).or_default().push((a, b));
            left += 1;
        }
    }
    let mut out = Vec::new();
    while left > 0 {
        let Some(start) = from.iter().find(|(_, v)| !v.is_empty()).map(|(k, _)| *k) else { break };
        let mut lp: Vec<Vec2> = Vec::new();
        let mut at = start;
        let bound = left;
        for _ in 0..=bound {
            let Some((a, b)) = from.get_mut(&at).and_then(|v| v.pop()) else { break };
            left -= 1;
            lp.push(a);
            at = key(b);
            if at == start {
                break;
            }
        }
        // Drop corners in the middle of a straight run.
        let n = lp.len();
        let at_i = |i: usize| lp.get(i % n.max(1)).copied().unwrap_or(Vec2::ZERO);
        let kept: Vec<Vec3> = (0..n)
            .filter(|i| {
                let (p, c, q) = (at_i(i + n - 1), at_i(*i), at_i(i + 1));
                (c - p).perp_dot(q - c).abs() > eps * (q - p).length().max(eps)
            })
            .map(|i| at_i(i).extend(top))
            .collect();
        if kept.len() >= 3 {
            out.push(kept);
        }
    }
    Ok(out)
}

/// Combine the closed curves of `ids` (the first, then each of the others in turn) into a new
/// spline object at the top level.
pub fn boolean(doc: &mut Document, ids: &[ObjectId], op: BoolOp, out: &mut Outcome) -> Result<(), EngineError> {
    if ids.len() < 2 || ids.len() > MAX_INPUTS {
        return invalid(format!("a spline boolean takes 2 to {MAX_INPUTS} splines"));
    }
    let mut all = Vec::with_capacity(ids.len());
    for id in ids {
        all.push(world_lines(doc, *id)?);
    }
    // The first spline's plane, and a frame in it.
    let Some(first) = all.first().and_then(|l| l.first()) else { return invalid("nothing to combine") };
    let normal = modelcraft_spline::offset::plane_normal(&first.points, true);
    let origin = first.points.first().copied().unwrap_or(Vec3::ZERO);
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    let to_plane = Mat4::from_cols(u.extend(0.0), v.extend(0.0), normal.extend(0.0), origin.extend(1.0));
    let from_world = to_plane.inverse();
    let mut extent = 0.0f32;
    let mut flat: Vec<Vec<Polyline>> = Vec::with_capacity(all.len());
    for lines in &all {
        let mut f = Vec::with_capacity(lines.len());
        for l in lines {
            let pts: Vec<Vec3> = l.points.iter().map(|p| from_world.transform_point3(*p)).collect();
            extent = pts.iter().fold(extent, |e, p| e.max(p.x.abs()).max(p.y.abs()));
            f.push(Polyline { points: pts, closed: true });
        }
        flat.push(f);
    }
    let tol = 1e-3 * extent.max(1e-3);
    if flat.iter().flatten().flat_map(|l| l.points.iter()).any(|p| p.z.abs() > tol) {
        return invalid("the splines must lie in one plane");
    }
    // Prisms: each spline's filled outline, given a thickness about its plane.
    let depth = extent.max(1e-3) * 0.5;
    let err = |e: modelcraft_ops::OpError| EngineError::Invalid(e.to_string());
    let mut prisms = Vec::with_capacity(flat.len());
    for lines in &flat {
        let lines: Vec<Polyline> =
            lines.iter().map(|l| Polyline { points: l.points.iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect(), closed: true }).collect();
        let sheet = modelcraft_ops::spline_gen::fill(&lines).map_err(err)?;
        prisms.push(modelcraft_ops::thicken::thicken(&sheet, depth, modelcraft_ops::thicken::Direction::Both).map_err(err)?);
    }
    let mut acc = prisms.first().cloned().ok_or_else(|| EngineError::Invalid("nothing to combine".into()))?;
    for b in prisms.iter().skip(1) {
        acc = boolean::combine_with(&acc, b, op, &boolean::Limits::interactive()).map_err(err)?.0;
    }
    let top = acc.positions().iter().map(|p| p.z).fold(f32::MIN, f32::max);
    let loops = top_loops(&acc, top)?;
    if loops.is_empty() {
        return invalid("the result is empty: the outlines do not overlap that way");
    }
    let segments: Vec<Segment> =
        loops.iter().map(|lp| Segment::polyline(&lp.iter().map(|p| to_plane.transform_point3(Vec3::new(p.x, p.y, 0.0))).collect::<Vec<_>>(), true)).collect();
    let spline = Spline { segments };
    spline.validate().map_err(|e| EngineError::Invalid(e.to_string()))?;
    let base = match op {
        BoolOp::Union => "Union",
        BoolOp::Subtract => "Difference",
        BoolOp::Intersect => "Intersection",
    };
    let name = doc.scene.unique_name(base);
    let id = doc.scene.add(name, ObjectKind::Spline { source: SplineSource::Curve { spline: Arc::new(spline) }, tess: Tessellation::default() }, None)?;
    out.created.push(id);
    Ok(())
}
