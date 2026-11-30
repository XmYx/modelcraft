//! Baking a rigid-body simulation to keys: the `bake_simulation` operation of the `rig` command.
//!
//! A rigid body's cache holds its mesh's points at every frame. The motion is rigid, so three
//! points and the centre are enough to recover where the object stands at each frame: the
//! rotation that carries the rest frame (centre, farthest point, farthest point from that line)
//! onto the cached one, and the move of the centre. That world placement, back in the object's
//! parent space, becomes keys on its nine transform channels in the base layer, and the
//! simulation object is switched off (hidden) so the keys alone move it. Cloth and particles
//! deform or scatter, so they have no transform to key; their caches stay point caches.

use std::sync::Arc;

use glam::{Mat3, Mat4, Vec3};
use modelcraft_anim::Curve;
use modelcraft_scene::anim::{BASE_LAYER, TRANSFORM_PATHS, unwrap_angle};
use modelcraft_scene::{Evaluator, ObjectId, ObjectKind, Scene, SceneError, Transform};
use modelcraft_sim::{FrameCache, SimKind};

use crate::command::Outcome;
use crate::constraints::MAX_BAKE_FRAMES;
use crate::document::{Document, EngineError};
use crate::rig::invalid;

/// The rigid-body simulation object under `mesh` and its cache.
fn rigid_of(scene: &Scene, mesh: ObjectId) -> Result<(ObjectId, Arc<FrameCache>), EngineError> {
    let o = scene.get(mesh).ok_or(SceneError::NoObject(mesh))?;
    let mut other = false;
    for c in scene.objects().iter().filter(|c| c.parent == Some(mesh)) {
        if let ObjectKind::Sim { sim } = &c.kind {
            match (&sim.kind, &sim.cache) {
                (SimKind::Rigid(_), Some(cache)) if !cache.is_empty() => return Ok((c.id, cache.clone())),
                (SimKind::Rigid(_), _) => return invalid(format!("the rigid body of {} has not been baked yet", o.name)),
                _ => other = true,
            }
        }
    }
    if other {
        invalid(format!("{} is cloth or particles: those change shape, so they play from their point cache, not from keys", o.name))
    } else {
        invalid(format!("{} has no rigid-body simulation", o.name))
    }
}

/// Indices of two points that, with the centre, span the shape: the one farthest from the
/// centre, then the one farthest from the line through the centre and it. `None` when the
/// points lie on one line.
fn reference(points: &[Vec3], centre: Vec3) -> Option<(usize, usize)> {
    let far = |f: &dyn Fn(Vec3) -> f32| points.iter().enumerate().map(|(i, p)| (i, f(*p))).filter(|(_, d)| d.is_finite()).max_by(|a, b| a.1.total_cmp(&b.1));
    let (a, da) = far(&|p| p.distance_squared(centre))?;
    if da < 1e-12 {
        return None;
    }
    let axis = (*points.get(a)? - centre).normalize();
    let (b, db) = far(&|p| {
        let v = p - centre;
        (v - axis * v.dot(axis)).length_squared()
    })?;
    (db > 1e-12).then_some((a, b))
}

/// An orthonormal frame from the centre and two reference points.
fn frame(c: Vec3, a: Vec3, b: Vec3) -> Option<Mat3> {
    let e1 = (a - c).try_normalize()?;
    let v = b - c;
    let e2 = (v - e1 * v.dot(e1)).try_normalize()?;
    Some(Mat3::from_cols(e1, e2, e1.cross(e2)))
}

fn centre_of(points: &[Vec3]) -> Vec3 {
    if points.is_empty() { Vec3::ZERO } else { points.iter().copied().sum::<Vec3>() / points.len() as f32 }
}

/// Key the motion of the rigid bodies of `meshes` every `step` frames of their caches; the
/// simulation objects are switched off unless `keep`.
pub fn bake(doc: &mut Document, meshes: &[ObjectId], step: f64, keep: bool, out: &mut Outcome) -> Result<(), EngineError> {
    if meshes.is_empty() {
        return invalid("select the rigid bodies to bake");
    }
    if !step.is_finite() || step <= 0.0 {
        return invalid("a bake needs a positive step");
    }
    let mut jobs: Vec<(ObjectId, ObjectId, Arc<FrameCache>, usize)> = Vec::with_capacity(meshes.len());
    let mut total = 0usize;
    for mesh in meshes {
        if jobs.iter().any(|(m, ..)| m == mesh) {
            continue;
        }
        let (sim_id, cache) = rigid_of(&doc.scene, *mesh)?;
        let span = cache.end_frame() - cache.start;
        let frames = if span.is_finite() && span >= 0.0 { (span / step).floor() as usize + 1 } else { 1 };
        total = total.saturating_add(frames);
        if total > MAX_BAKE_FRAMES {
            return invalid(format!("a bake keys at most {MAX_BAKE_FRAMES} object frames"));
        }
        jobs.push((*mesh, sim_id, cache, frames));
    }
    // Rest shapes: the scene at each cache's first frame with every simulation switched off.
    let mut rest_scene = doc.scene.clone();
    let sims: Vec<ObjectId> = rest_scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Sim { .. })).map(|o| o.id).collect();
    for id in sims {
        rest_scene.edit(id)?.visible = false;
    }
    let mut ev = Evaluator::new();
    let mut keyed: Vec<(ObjectId, ObjectId, Vec<(f64, [f64; 9])>)> = Vec::with_capacity(jobs.len());
    let mut buf: Vec<Vec3> = Vec::new();
    let mut world: Vec<Vec3> = Vec::new();
    for (mesh, sim_id, cache, frames) in jobs {
        rest_scene.set_frame(cache.start);
        let rest_local = ev.evaluate(&rest_scene, mesh).mesh.positions().to_vec();
        if rest_local.len() != cache.points() {
            return invalid(format!(
                "the cache of object {} holds {} points and the mesh has {}: bake the simulation again",
                mesh.0,
                cache.points(),
                rest_local.len()
            ));
        }
        let m0 = rest_scene.world_matrix(mesh);
        if !m0.is_finite() || m0.determinant().abs() < 1e-12 {
            return invalid(format!("object {} has a transform that cannot be undone", mesh.0));
        }
        let rest: Vec<Vec3> = rest_local.iter().map(|p| m0.transform_point3(*p)).collect();
        let c0 = centre_of(&rest);
        let refs = reference(&rest, c0);
        let f0 = refs.and_then(|(a, b)| frame(c0, *rest.get(a)?, *rest.get(b)?));
        let parent = rest_scene.get(mesh).and_then(|o| o.parent);
        let mut rows: Vec<(f64, [f64; 9])> = Vec::with_capacity(frames);
        let mut last: Option<[f64; 9]> = None;
        for i in 0..frames {
            let f = cache.start + i as f64 * step;
            if !cache.sample(f, &mut buf) {
                break;
            }
            world.clear();
            world.extend(buf.iter().map(|p| m0.transform_point3(*p)));
            let c1 = centre_of(&world);
            // The rigid move from rest to this frame, in world space.
            let rotation = match (refs, f0) {
                (Some((a, b)), Some(f0)) => match (world.get(a), world.get(b)) {
                    (Some(pa), Some(pb)) => frame(c1, *pa, *pb).map_or(Mat3::IDENTITY, |f1| f1 * f0.transpose()),
                    _ => Mat3::IDENTITY,
                },
                _ => Mat3::IDENTITY,
            };
            let placed = Mat4::from_translation(c1) * Mat4::from_mat3(rotation) * Mat4::from_translation(-c0) * m0;
            let parent_world = parent.map_or(Mat4::IDENTITY, |p| rest_scene.world_matrix_at(p, f));
            let local = parent_world.inverse() * placed;
            if !local.is_finite() {
                return invalid(format!("object {} cannot be placed under its parent at frame {f}", mesh.0));
            }
            let (s, r, t) = local.to_scale_rotation_translation();
            let tr = Transform { translation: t, rotation: r, scale: s }.sanitized();
            let e = tr.euler_degrees();
            let mut v = [tr.translation.x, tr.translation.y, tr.translation.z, e.x, e.y, e.z, tr.scale.x, tr.scale.y, tr.scale.z].map(f64::from);
            if let Some(prev) = last {
                for a in 3..6 {
                    if let (Some(slot), Some(p)) = (v.get_mut(a), prev.get(a)) {
                        *slot = unwrap_angle(*slot, *p);
                    }
                }
            }
            last = Some(v);
            rows.push((f, v));
        }
        keyed.push((mesh, sim_id, rows));
    }
    for (mesh, sim_id, rows) in &keyed {
        for (ch, path) in TRANSFORM_PATHS.iter().enumerate() {
            let points: Vec<(f64, f64)> = rows.iter().filter_map(|(f, v)| Some((*f, *v.get(ch)?))).collect();
            *doc.scene.anim.curve_mut_in(*mesh, path, BASE_LAYER)? = Curve::from_points(&points);
        }
        if !keep {
            doc.scene.edit(*sim_id)?.visible = false;
        }
    }
    let now = doc.scene.anim.frame;
    doc.scene.set_frame(now);
    let frames: usize = keyed.iter().map(|(_, _, r)| r.len()).sum();
    out.warnings.push(if keep {
        format!("{frames} frames keyed; the simulations stay on")
    } else {
        format!("{} simulations switched off; {frames} frames keyed", keyed.len())
    });
    Ok(())
}
