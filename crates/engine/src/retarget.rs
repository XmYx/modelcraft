//! Retargeting: the `retarget` operation of the `rig` command moves one skeleton the way
//! another moves.
//!
//! Joints are paired by name (ignoring case, namespaces before `:` and characters that are not
//! letters or digits) or by an explicit list. Both skeletons are taken to stand in the same rest
//! pose at `rest_frame` (for example both in a T pose). At every frame, each source joint's turn
//! away from its rest orientation, in world space, is given to its target joint on top of the
//! target's own rest orientation; target joints are solved parents first, so a target parent's
//! new orientation is what its children's turns are measured in. The top paired joint also takes
//! the source's movement, scaled by the ratio of the two roots' heights. The result is keyed on the
//! targets' rotation (and the top joint's position) in the base layer, one key per `step` frames,
//! with angles kept continuous. Each frame is read from the solved scene, so the source's layers
//! and constraints count.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Quat, Vec3};
use modelcraft_anim::Curve;
use modelcraft_scene::anim::{BASE_LAYER, unwrap_angle};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};

use crate::command::Outcome;
use crate::constraints::MAX_BAKE_FRAMES;
use crate::document::{Document, EngineError};
use crate::rig::invalid;

/// A joint name reduced for matching: the part after the last `:`, lower case, letters and digits.
pub fn match_key(name: &str) -> String {
    let base = name.rsplit(':').next().unwrap_or(name);
    base.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn joints_under(doc: &Document, root: ObjectId) -> Vec<ObjectId> {
    doc.scene.subtree(root).into_iter().filter(|id| matches!(doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Joint { .. }))).collect()
}

fn rotation_of(m: Mat4) -> Quat {
    let (_, r, _) = m.to_scale_rotation_translation();
    if r.is_finite() { r.normalize() } else { Quat::IDENTITY }
}

/// Pairs (source, target) of the joints of two skeletons, by name or through `map`
/// (`[source name, target name]`). A name that two target joints share pairs with neither.
pub fn pairs(doc: &Document, from: ObjectId, to: ObjectId, map: &[[String; 2]]) -> Vec<(ObjectId, ObjectId)> {
    let name = |id: ObjectId| doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
    let mut by_key: HashMap<String, Option<ObjectId>> = HashMap::new();
    for t in joints_under(doc, to) {
        by_key.entry(match_key(&name(t))).and_modify(|v| *v = None).or_insert(Some(t));
    }
    let explicit: HashMap<String, String> = map.iter().map(|[a, b]| (match_key(a), match_key(b))).collect();
    let mut used = HashSet::new();
    let mut out = Vec::new();
    for s in joints_under(doc, from) {
        let key = match_key(&name(s));
        let want = explicit.get(&key).cloned().unwrap_or(key);
        if let Some(Some(t)) = by_key.get(&want)
            && used.insert(*t)
        {
            out.push((s, *t));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn retarget(
    doc: &mut Document,
    from: ObjectId,
    to: ObjectId,
    map: &[[String; 2]],
    start: Option<f64>,
    end: Option<f64>,
    step: f64,
    rest_frame: Option<f64>,
    translate: bool,
    out: &mut Outcome,
) -> Result<(), EngineError> {
    for id in [from, to] {
        if doc.scene.get(id).is_none() {
            return Err(SceneError::NoObject(id).into());
        }
    }
    if from == to || doc.scene.subtree(from).contains(&to) || doc.scene.subtree(to).contains(&from) {
        return invalid("the two skeletons must be separate");
    }
    let time = doc.scene.anim.time;
    let (start, end) = (start.unwrap_or(time.start), end.unwrap_or(time.end));
    let now = doc.scene.anim.frame;
    let rest = rest_frame.unwrap_or(now);
    if ![start, end, step, rest].iter().all(|v| v.is_finite()) || end < start || step <= 0.0 {
        return invalid("a retarget needs start <= end, a positive step and a rest frame");
    }
    let mut targets = pairs(doc, from, to, map);
    if targets.is_empty() {
        return invalid("no joint names match between the two skeletons: give a map of names");
    }
    let frames = ((end - start) / step).floor() as usize + 1;
    if frames.saturating_mul(targets.len()) > MAX_BAKE_FRAMES {
        return invalid(format!("a retarget keys at most {MAX_BAKE_FRAMES} joint frames"));
    }
    // Targets parents first, so a child is solved after its parent.
    let order = doc.scene.subtree(to);
    targets.sort_by_key(|(_, t)| order.iter().position(|x| x == t).unwrap_or(usize::MAX));
    let top = targets.first().copied();
    let world_rot = |doc: &Document, id: ObjectId| rotation_of(doc.scene.world_matrix(id));
    let world_pos = |doc: &Document, id: ObjectId| doc.scene.world_matrix(id).transform_point3(Vec3::ZERO);
    // The rest pose.
    doc.scene.set_frame(rest);
    let src_rest: HashMap<ObjectId, Quat> = targets.iter().map(|(s, _)| (*s, world_rot(doc, *s))).collect();
    let dst_rest: HashMap<ObjectId, Quat> = targets.iter().map(|(_, t)| (*t, world_rot(doc, *t))).collect();
    let (ratio, src_root_rest, dst_root_rest) = match top {
        Some((s, t)) => {
            let (ps, pt) = (world_pos(doc, s), world_pos(doc, t));
            let ratio = if ps.y.abs() > 1e-4 && pt.y.abs() > 1e-4 { (pt.y / ps.y).abs() } else { 1.0 };
            (ratio, ps, pt)
        }
        None => (1.0, Vec3::ZERO, Vec3::ZERO),
    };
    // Sample every frame.
    let mut rows: Vec<(f64, Vec<[f64; 6]>)> = Vec::with_capacity(frames);
    let mut last: Vec<Option<[f64; 6]>> = vec![None; targets.len()];
    for i in 0..frames {
        let f = start + i as f64 * step;
        doc.scene.set_frame(f);
        let mut solved: HashMap<ObjectId, Quat> = HashMap::with_capacity(targets.len());
        let mut row = Vec::with_capacity(targets.len());
        for (n, (s, t)) in targets.iter().enumerate() {
            let turn = world_rot(doc, *s) * src_rest.get(s).copied().unwrap_or(Quat::IDENTITY).inverse();
            let world = (turn * dst_rest.get(t).copied().unwrap_or(Quat::IDENTITY)).normalize();
            solved.insert(*t, world);
            // The parent's orientation this frame: as solved when it is a target, as it stands otherwise.
            let parent = doc.scene.get(*t).and_then(|o| o.parent);
            let parent_rot = parent.map_or(Quat::IDENTITY, |p| solved.get(&p).copied().unwrap_or_else(|| world_rot(doc, p)));
            let mut tr = doc.scene.get(*t).map(|o| o.transform).unwrap_or_default();
            tr.rotation = (parent_rot.inverse() * world).normalize();
            if translate && Some((*s, *t)) == top {
                let moved = dst_root_rest + (world_pos(doc, *s) - src_root_rest) * ratio;
                let pm = parent.map_or(Mat4::IDENTITY, |p| doc.scene.world_matrix(p));
                let local = pm.inverse().transform_point3(moved);
                if local.is_finite() {
                    tr.translation = local;
                }
            }
            let tr = tr.sanitized();
            let e = tr.euler_degrees();
            let mut v = [e.x, e.y, e.z, tr.translation.x, tr.translation.y, tr.translation.z].map(f64::from);
            if let Some(Some(prev)) = last.get(n) {
                for a in 0..3 {
                    if let (Some(slot), Some(p)) = (v.get_mut(a), prev.get(a)) {
                        *slot = unwrap_angle(*slot, *p);
                    }
                }
            }
            if let Some(slot) = last.get_mut(n) {
                *slot = Some(v);
            }
            row.push(v);
        }
        rows.push((f, row));
    }
    let paths = ["rotate.x", "rotate.y", "rotate.z", "translate.x", "translate.y", "translate.z"];
    for (n, (s, t)) in targets.iter().enumerate() {
        let channels = if translate && Some((*s, *t)) == top { 6 } else { 3 };
        for (ch, path) in paths.iter().enumerate().take(channels) {
            let points: Vec<(f64, f64)> = rows.iter().filter_map(|(f, row)| Some((*f, *row.get(n)?.get(ch)?))).collect();
            *doc.scene.anim.curve_mut_in(*t, path, BASE_LAYER)? = Curve::from_points(&points);
        }
    }
    doc.scene.set_frame(now);
    out.warnings.push(format!("{} joints paired, {frames} frames keyed", targets.len()));
    Ok(())
}
