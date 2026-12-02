//! Motion capture: the `import_motion` operation of the `rig` command reads a BVH file into
//! joints with keyed curves ([`modelcraft_anim::bvh`]).
//!
//! Each BVH joint becomes a joint object under its parent (the root under `parent`, or at the top
//! level), placed at its offset times `scale`, with an extra joint at each `End Site` so the last
//! bone has a length. Every frame keys the rotation of every joint (XYZ Euler degrees, kept
//! continuous) and the position of joints with position channels, in the base layer, at scene
//! frames `start + i · frame time · fps`, with straight-line interpolation.

use std::path::Path;

use glam::{Quat, Vec3};
use modelcraft_anim::bvh::{Motion, euler_xyz_near};
use modelcraft_anim::{Curve, Interp, Key};
use modelcraft_scene::anim::BASE_LAYER;
use modelcraft_scene::rig::JOINT_RADIUS;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Transform};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::invalid;

/// Largest BVH file read.
pub const MAX_BVH_BYTES: u64 = 512 << 20;
/// Most keys one import sets.
pub const MAX_IMPORT_KEYS: usize = 4_000_000;

const PATHS: [&str; 6] = ["rotate.x", "rotate.y", "rotate.z", "translate.x", "translate.y", "translate.z"];

pub fn import(doc: &mut Document, path: &str, scale: f32, start: Option<f64>, parent: Option<ObjectId>, out: &mut Outcome) -> Result<(), EngineError> {
    let p = Path::new(path);
    let size = std::fs::metadata(p).map_err(|e| EngineError::Invalid(format!("{path}: {e}")))?.len();
    if size > MAX_BVH_BYTES {
        return invalid(format!("{path} is larger than {} MiB", MAX_BVH_BYTES >> 20));
    }
    let bytes = std::fs::read(p).map_err(|e| EngineError::Invalid(format!("{path}: {e}")))?;
    let motion = Motion::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| EngineError::Invalid(format!("{path}: {e}")))?;
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("Motion");
    apply_motion(doc, &motion, stem, scale, start, parent, out)
}

/// Make the joints and keys of `motion`.
pub fn apply_motion(
    doc: &mut Document,
    motion: &Motion,
    stem: &str,
    scale: f32,
    start: Option<f64>,
    parent: Option<ObjectId>,
    out: &mut Outcome,
) -> Result<(), EngineError> {
    if !scale.is_finite() || scale <= 0.0 {
        return invalid("the scale must be above zero");
    }
    if let Some(p) = parent
        && doc.scene.get(p).is_none()
    {
        return Err(SceneError::NoObject(p).into());
    }
    let frames = motion.frames.len();
    let keyed: usize = motion.joints.iter().map(|j| if j.channels.iter().any(|c| c.is_position()) { 6 } else { 3 }).sum();
    if frames.saturating_mul(keyed) > MAX_IMPORT_KEYS {
        return invalid(format!("the motion would set {} keys; at most {MAX_IMPORT_KEYS}", frames.saturating_mul(keyed)));
    }
    let start = start.unwrap_or(doc.scene.anim.time.start);
    if !start.is_finite() {
        return invalid("the start frame is a number");
    }
    let step = motion.frame_time * doc.scene.anim.time.fps;
    let columns = motion.columns();
    // Joints, parents first (BVH lists a parent before its children), posed as in frame 0.
    let mut ids: Vec<ObjectId> = Vec::with_capacity(motion.joints.len());
    let mut tips: Vec<ObjectId> = Vec::new();
    for (i, j) in motion.joints.iter().enumerate() {
        let under = match j.parent {
            Some(pi) => ids.get(pi).copied(),
            None => parent,
        };
        let name = doc.scene.unique_name(if j.name.trim().is_empty() { stem } else { j.name.as_str() });
        let id = doc.scene.add(name.clone(), ObjectKind::Joint { radius: JOINT_RADIUS }, under)?;
        let (pos, rot) = if frames > 0 { motion.local(i, 0, &columns) } else { (j.offset, Quat::IDENTITY) };
        doc.scene.edit(id)?.transform = Transform { translation: pos * scale, rotation: rot, scale: Vec3::ONE }.sanitized();
        if let Some(end) = j.end {
            let tip = doc.scene.unique_name(&format!("{name} end"));
            let e = doc.scene.add(tip, ObjectKind::Joint { radius: JOINT_RADIUS }, Some(id))?;
            doc.scene.edit(e)?.transform.translation = end * scale;
            tips.push(e);
        }
        ids.push(id);
    }
    out.created.extend(ids.iter().copied());
    out.created.extend(tips);
    if frames == 0 {
        out.warnings.push("the file has no frames: only the skeleton was made".into());
        return Ok(());
    }
    for (i, j) in motion.joints.iter().enumerate() {
        let Some(id) = ids.get(i).copied() else { continue };
        let moves = j.channels.iter().any(|c| c.is_position());
        let mut curves: Vec<Vec<Key>> = vec![Vec::with_capacity(frames); if moves { 6 } else { 3 }];
        let mut last: Option<[f32; 3]> = None;
        for f in 0..frames {
            let t = start + f as f64 * step;
            let (pos, rot) = motion.local(i, f, &columns);
            let e = euler_xyz_near(rot, last);
            last = Some(e);
            let p = pos * scale;
            for (c, v) in curves.iter_mut().zip([e[0], e[1], e[2], p.x, p.y, p.z]) {
                c.push(Key::new(t, f64::from(v)).with_interp(Interp::Linear));
            }
        }
        for (keys, path) in curves.into_iter().zip(PATHS) {
            let mut curve = Curve { keys, ..Curve::default() };
            curve.sanitize();
            *doc.scene.anim.curve_mut_in(id, path, BASE_LAYER)? = curve;
        }
    }
    let now = doc.scene.anim.frame;
    doc.scene.set_frame(now);
    let end = start + frames.saturating_sub(1) as f64 * step;
    out.warnings.push(format!("{} joints, {frames} frames keyed from frame {start} to {end:.1}", motion.joints.len()));
    Ok(())
}
