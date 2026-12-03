//! The animation of an imported Alembic archive. The meshes and transforms come in at their first
//! sample through the importer; then the archive is read again with every sample
//! (`craft_abc::read`), and its objects are paired with the imported ones (both are walked
//! depth first in file order, one imported object per transform or mesh). Points that move become
//! a Cache simulation on their mesh, which the timeline plays; transforms that move become keys
//! at every sample.
//!
//! The pairing is checked (the same number of objects, and every vertex of an imported mesh at a
//! point of the file's first sample); anything that does not fit is left still, with a note. The animation is read only
//! when the import converts neither axes nor units (Alembic is Y up; a conversion would apply to
//! the first sample only).

use std::sync::Arc;

use craft_abc::{Limits, Node, Object};
use glam::{DMat4, Vec3};
use modelcraft_scene::anim::TRANSFORM_PATHS;
use modelcraft_scene::{ObjectId, ObjectKind, Transform};
use modelcraft_sim::{FrameCache, SimKind, SimObject};

use crate::document::Document;

/// Most keys one import sets (transforms times samples).
const MAX_KEYS: usize = 2_000_000;

/// Transforms and meshes in the order the importer makes objects for them.
fn flatten<'a>(objects: &'a [Object], out: &mut Vec<&'a Object>, depth: usize) {
    if depth > 256 {
        return;
    }
    for o in objects {
        match &o.node {
            Node::Xform(_) | Node::Mesh(_) => out.push(o),
            // Face sets belong to their mesh; the importer reads them as materials.
            Node::Other(schema) if schema.starts_with("AbcGeom_FaceSet") => continue,
            Node::Other(_) => {}
        }
        flatten(&o.children, out, depth + 1);
    }
}

fn moves(o: &Object) -> bool {
    match &o.node {
        Node::Xform(x) => x.matrices.len() > 1,
        Node::Mesh(m) => m.positions.len() > 1,
        Node::Other(_) => false,
    }
}

/// Give the objects `ids` (made by importing `bytes`, in the importer's order) the archive's
/// animation. `converted`: the import changed axes or units. Returns notes for the user.
pub(crate) fn apply(doc: &mut Document, bytes: &[u8], ids: &[ObjectId], converted: bool) -> Vec<String> {
    let archive = match craft_abc::read(bytes, &Limits::default()) {
        Ok(a) => a,
        Err(e) => return vec![format!("Alembic: the animation was not read ({e}); the objects are at their first sample")],
    };
    let mut entries = Vec::new();
    flatten(&archive.objects, &mut entries, 0);
    if !entries.iter().any(|o| moves(o)) {
        return Vec::new();
    }
    if converted {
        return vec![
            "Alembic: the animation was left out because the import converts axes or units; import with the file's own axes and unit to keep it".into(),
        ];
    }
    if entries.len() != ids.len() {
        return vec![format!("Alembic: the animation was left out: {} animated objects for {} imported ones", entries.len(), ids.len())];
    }
    let time = doc.scene.anim.time;
    let scene_fps = if time.fps.is_finite() && time.fps > 0.0 { time.fps } else { 24.0 };
    let frame_of = |sample: usize| (archive.start + sample as f64 / archive.fps) * scene_fps;
    let mut notes = Vec::new();
    let mut keys = 0usize;
    let mut last = time.end;
    for (o, &id) in entries.iter().zip(ids) {
        match &o.node {
            Node::Xform(x) if x.matrices.len() > 1 => {
                keys = keys.saturating_add(x.matrices.len() * TRANSFORM_PATHS.len());
                if keys > MAX_KEYS {
                    notes.push(format!("Alembic: {} keeps its first transform: the animation has more than {MAX_KEYS} keys", o.name));
                    continue;
                }
                for (k, m) in x.matrices.iter().enumerate() {
                    let m = DMat4::from_cols_array(m).as_mat4();
                    if !m.is_finite() {
                        continue;
                    }
                    let (scale, rotation, translation) = m.to_scale_rotation_translation();
                    let Ok(obj) = doc.scene.edit(id) else { break };
                    obj.transform = Transform { translation, rotation, scale };
                    let frame = frame_of(k);
                    for path in TRANSFORM_PATHS {
                        if let Err(e) = doc.scene.set_key(id, path, frame, None) {
                            notes.push(format!("Alembic: {}: {e}", o.name));
                            break;
                        }
                    }
                    last = last.max(frame);
                }
            }
            Node::Mesh(m) if m.positions.len() > 1 => match cache_for(doc, id, m, frame_of(0), scene_fps / archive.fps, scene_fps) {
                Ok(end) => last = last.max(end),
                Err(why) => notes.push(format!("Alembic: {} keeps its first shape: {why}", o.name)),
            },
            _ => {}
        }
    }
    // The playback range covers what came in.
    if last > doc.scene.anim.time.end && last.is_finite() {
        doc.scene.anim.time.end = last.ceil();
    }
    let now = doc.scene.anim.frame;
    doc.scene.set_frame(now);
    notes
}

/// A Cache simulation on the mesh object `id` playing `m`'s points; returns its last frame.
///
/// The importer welds coincident points and may number vertices differently from the file, so
/// each vertex of the mesh as it came in is matched to the file's point at the same place in the
/// first sample, and every frame is read through that match.
fn cache_for(doc: &mut Document, id: ObjectId, m: &craft_abc::Mesh, start: f64, step: f64, fps: f64) -> Result<f64, String> {
    let mesh = doc.eval.evaluate(&doc.scene, id).mesh;
    let first = m.positions.first().map(Vec::as_slice).unwrap_or_default();
    let key = |p: Vec3| [(p.x * 1e5).round() as i64, (p.y * 1e5).round() as i64, (p.z * 1e5).round() as i64];
    let mut at: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::with_capacity(first.len());
    for (i, p) in first.iter().enumerate() {
        at.entry(key(Vec3::from_array(*p))).or_insert(i);
    }
    let order: Vec<usize> =
        mesh.positions().iter().map(|p| at.get(&key(*p)).copied()).collect::<Option<_>>().ok_or("its points do not match the mesh as it came in")?;
    let points = order.len();
    let mut data: Vec<Vec3> = Vec::with_capacity(points.saturating_mul(m.positions.len()));
    for sample in &m.positions {
        if sample.len() != first.len() {
            return Err("its samples do not all have the same points".into());
        }
        data.extend(order.iter().map(|&i| sample.get(i).map_or(Vec3::ZERO, |p| Vec3::from_array(*p))));
    }
    let cache = FrameCache::from_positions(fps, start, step, points, data).map_err(|e| e.to_string())?;
    let mut sim = SimObject::new(SimKind::Cache);
    sim.timing.start_frame = cache.start;
    sim.timing.end_frame = cache.end_frame();
    sim.timing.fps = cache.fps;
    let end = cache.end_frame();
    sim.cache = Some(Arc::new(cache));
    let name = doc.scene.unique_name("Cache");
    doc.scene.add(name, ObjectKind::Sim { sim: Arc::new(sim) }, Some(id)).map_err(|e| e.to_string())?;
    Ok(end)
}
