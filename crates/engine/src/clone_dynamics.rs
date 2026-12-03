//! Dynamics on clones: the `simulate_clones` command runs a rigid-body simulation of a clone
//! generator's clones over the timeline's playback range and bakes where each one went into its
//! Dynamics clone modifier, which plays the motion back.
//!
//! Each clone is a box around the source's bounds, as the layout and the modifiers before the
//! Dynamics one place it at the start of the range. The clones fall under gravity, knock into
//! each other and land on a floor when the modifier has one. Bounded before any work: at most
//! [`modelcraft_sim::rigid::MAX_BODIES`] clones and [`MAX_MOTION_POSES`] poses (clones times
//! frames).

use std::sync::Arc;

use glam::{Mat3, Quat, Vec3};
use modelcraft_clone::modifier::{CloneMotion, MAX_MOTION_POSES, Mode};
use modelcraft_scene::{ObjectId, ObjectKind};
use modelcraft_sim::rigid::{BodyDesc, RigidSettings, RigidWorld, ShapeKind, WorldDesc};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

/// A bake nobody watches or cancels.
struct Quiet;
impl modelcraft_sim::Observer for Quiet {}

/// The rotation of a box from its eight corners (corner `k` has bit 0 for +X, bit 1 for +Y and
/// bit 2 for +Z), as a matrix with the box's X, Y and Z edges as columns.
fn frame_of(c: &[Vec3]) -> Option<Mat3> {
    let (o, x, y) = (*c.first()?, *c.get(1)?, *c.get(2)?);
    let ex = (x - o).normalize_or_zero();
    let ey = ((y - o) - ex * (y - o).dot(ex)).normalize_or_zero();
    if ex == Vec3::ZERO || ey == Vec3::ZERO {
        return None;
    }
    Some(Mat3::from_cols(ex, ey, ex.cross(ey)))
}

fn centre(c: &[Vec3]) -> Vec3 {
    c.iter().copied().sum::<Vec3>() / c.len().max(1) as f32
}

/// Bake the motion of the clones of the generator holding Dynamics modifier `id`.
pub fn simulate(doc: &mut Document, id: ObjectId, out: &mut Outcome) -> Result<(), EngineError> {
    let Some(o) = doc.scene.get(id) else { return invalid("there is no such object") };
    let ObjectKind::CloneModifier { modifier, .. } = &o.kind else { return invalid("select a Dynamics clone modifier to simulate") };
    let Mode::Dynamics { floor, bounce, friction, .. } = modifier.mode.clone() else {
        return invalid("only a Dynamics clone modifier simulates its clones");
    };
    let Some(g) = o.parent.filter(|p| matches!(doc.scene.get(*p).map(|o| &o.kind), Some(ObjectKind::Cloner { .. }))) else {
        return invalid("the Dynamics modifier must sit inside a clone generator");
    };
    let time = doc.scene.anim.time;
    let fps = if time.fps.is_finite() && time.fps > 0.0 { time.fps } else { 24.0 };
    let (start, end) = (time.start.min(time.end), time.start.max(time.end));
    // The clones where they start: this modifier taking no part, at the first frame.
    let mut rest = doc.scene.clone();
    if let Ok(m) = rest.edit(id)
        && let ObjectKind::CloneModifier { modifier, .. } = &mut m.kind
        && let Mode::Dynamics { baked, .. } = &mut modifier.mode
    {
        *baked = None;
    }
    rest.anim.frame = start;
    let mut eval = modelcraft_scene::Evaluator::new();
    let Some(inst) = eval.evaluate(&rest, g).instances else { return invalid("the clone generator has no clones to simulate") };
    let clones = inst.clones.instances.len();
    let frames = ((end - start).round().max(0.0) as usize).saturating_add(1);
    if clones == 0 {
        return invalid("the clone generator has no clones to simulate");
    }
    if clones > modelcraft_sim::rigid::MAX_BODIES {
        return invalid(format!("{clones} clones are more than the {} a simulation may hold", modelcraft_sim::rigid::MAX_BODIES));
    }
    if clones.saturating_mul(frames) > MAX_MOTION_POSES {
        return invalid(format!(
            "{clones} clones over {frames} frames are more than the {MAX_MOTION_POSES} poses a bake keeps: shorten the playback range or use fewer clones"
        ));
    }
    let (lo, hi) = inst.source.bounds();
    let half = ((hi - lo) * 0.5).max(Vec3::splat(5e-3));
    let mid = (lo + hi) * 0.5;
    let sign = |k: usize, bit: usize| if k & bit == 0 { -1.0 } else { 1.0 };
    let corners: Vec<Vec3> = (0..8).map(|k| mid + half * Vec3::new(sign(k, 1), sign(k, 2), sign(k, 4))).collect();
    let world = doc.scene.world_matrix(g);
    if !world.is_finite() {
        return invalid("the clone generator's place cannot be used (a zero or broken scale)");
    }
    let settings = RigidSettings { shape: ShapeKind::Hull, friction, bounciness: bounce, ..RigidSettings::default() };
    let mut rests: Vec<Vec<Vec3>> = Vec::with_capacity(clones);
    let mut bodies = Vec::with_capacity(clones);
    for (i, c) in inst.clones.instances.iter().enumerate() {
        let m = world * c.matrix;
        let pts: Vec<Vec3> = corners.iter().map(|p| m.transform_point3(*p)).collect();
        rests.push(pts.clone());
        bodies.push(BodyDesc { id: i as u64, points: pts, triangles: Vec::new(), settings: settings.clone(), motion: Vec::new() });
    }
    let desc = WorldDesc { gravity: Vec3::new(0.0, -9.81, 0.0), ground: floor, bodies };
    let mut sim = RigidWorld::new(desc).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let timing = modelcraft_sim::SimTiming { start_frame: start, end_frame: end, fps, substeps: 4 };
    let config = modelcraft_sim::BakeConfig { timing, ..modelcraft_sim::BakeConfig::default() };
    let cache = modelcraft_sim::bake(&mut sim, &config, &mut Quiet).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let ranges = sim.outputs();
    let mut poses = Vec::with_capacity(clones.saturating_mul(cache.frames()));
    for f in 0..cache.frames() {
        let Some(pts) = cache.frame(f) else { break };
        for (i, rest) in rests.iter().enumerate() {
            let now = ranges.iter().find(|(id, _)| *id == i as u64).and_then(|(_, r)| pts.get(r.clone()));
            let pose = match (now, frame_of(rest)) {
                (Some(now), Some(r0)) => frame_of(now).map(|r1| {
                    let q = Quat::from_mat3(&(r1 * r0.transpose())).normalize();
                    let t = centre(now) - q * centre(rest);
                    [q.x, q.y, q.z, q.w, t.x, t.y, t.z]
                }),
                _ => None,
            };
            poses.push(pose.filter(|p| p.iter().all(|v| v.is_finite())).unwrap_or([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]));
        }
    }
    let motion = CloneMotion { start: (start / fps) as f32, fps: fps as f32, clones: clones as u32, poses, world: world.to_cols_array() };
    if let ObjectKind::CloneModifier { modifier, .. } = &mut doc.scene.edit(id)?.kind
        && let Mode::Dynamics { baked, .. } = &mut modifier.mode
    {
        *baked = Some(Arc::new(motion));
    }
    out.warnings.extend(doc.eval.evaluate(&doc.scene, g).errors.iter().map(|e| e.message.clone()));
    Ok(())
}
