//! 2D booleans of closed splines: union, subtract and intersect in the plane of the first one.
//!
//! The closed curves of each spline are flattened, laid in the first spline's plane, filled and
//! given a thickness (a prism), and the prisms are combined with the exact mesh boolean. The top
//! of the result, read back as the loops around its upward faces, is the answer: a new spline of
//! straight edges (holes stay holes). Reusing the mesh boolean gives its exact decisions for
//! touching and overlapping outlines.

use std::collections::HashSet;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use modelcraft_mesh::{NONE, PolyMesh};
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

/// The loops around the faces of `m` that face +Z and lie on its top (z = `top`).
fn top_loops(m: &PolyMesh, top: f32) -> Vec<Vec<Vec3>> {
    let eps = 1e-4 * top.abs().max(1.0);
    let is_top = |f: u32| f != NONE && m.face_normal(f).z > 0.999 && (m.face_center(f).z - top).abs() < eps;
    let mut used: HashSet<u32> = HashSet::new();
    let mut out = Vec::new();
    for f in 0..m.face_count() as u32 {
        if !is_top(f) {
            continue;
        }
        for h in m.face_half_edges(f) {
            if is_top(m.face_of(m.twin(h))) || used.contains(&h) {
                continue;
            }
            // Walk the border of the top region: from the end of this half-edge, turn round its
            // end vertex through top faces until a border half-edge leaves it. Every half-edge is
            // used once, so the walk is bounded by the mesh size.
            let mut lp = Vec::new();
            let mut cur = h;
            for _ in 0..m.half_edge_count() {
                if !used.insert(cur) {
                    break;
                }
                lp.push(m.position(m.origin(cur)));
                let mut nxt = m.next(cur);
                for _ in 0..m.half_edge_count() {
                    if !is_top(m.face_of(m.twin(nxt))) {
                        break;
                    }
                    nxt = m.next(m.twin(nxt));
                }
                cur = nxt;
                if cur == h {
                    break;
                }
            }
            if lp.len() >= 3 {
                out.push(lp);
            }
        }
    }
    out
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
    let loops = top_loops(&acc, top);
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
