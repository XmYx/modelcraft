//! Parts and arrangement commands. One command, `parts`, with the operation in `op`:
//! `{"cmd":"parts","op":"separate","id":3}`.
//!
//! Faces can be copied or moved out of a mesh into an object of their own, a mesh can be split
//! into one object per connected shell, several meshes can be combined into one object, and
//! objects can be aligned and spread out along an axis by their bounds. Each is one undo step.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use modelcraft_mesh::PolyMesh;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source, StepOp};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

/// Most objects one combine, align or distribute takes.
pub const MAX_OBJECTS: usize = 1_000;

/// Where aligned objects line up: their low sides, their centres or their high sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignTo {
    Min,
    #[default]
    Center,
    Max,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PartsCommand {
    /// Copy faces of a mesh object (indices into its build-history result) into a new object in
    /// the same place; with `remove`, they also leave the source (a Delete Faces step).
    ExtractFaces {
        id: ObjectId,
        faces: Vec<u32>,
        #[serde(default)]
        remove: bool,
    },
    /// Split a mesh object into one object per connected shell; the source goes.
    Separate { id: ObjectId },
    /// Join mesh objects into one object in the place of the first; the sources go.
    Combine { ids: Vec<ObjectId> },
    /// One mesh object per patch of an object's result (a fracture's pieces), each with its
    /// origin at its centre, in a new group in the object's place; the object is hidden.
    Pieces { id: ObjectId },
    /// Move objects along an axis (0 X, 1 Y, 2 Z) so their bounds line up with the first one's.
    Align {
        ids: Vec<ObjectId>,
        axis: u8,
        #[serde(default)]
        to: AlignTo,
    },
    /// Spread objects evenly along an axis between the two outermost (by their centres).
    Distribute { ids: Vec<ObjectId>, axis: u8 },
}

/// The `op` names of the `parts` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("extract_faces", "Copy faces into a new object; remove: true moves them out of the source: id, faces, remove?"),
    ("separate", "Split a mesh object into one object per connected shell (the source goes): id"),
    ("combine", "Join mesh objects into one in the place of the first (the sources go): ids"),
    ("pieces", "One object per patch of an object's result, such as a fracture's pieces, in a new group; the object is hidden: id"),
    ("align", "Line objects up with the first along an axis by their bounds: ids, axis (0 X, 1 Y, 2 Z), to (min, center, max)"),
    ("distribute", "Spread objects evenly between the outermost two along an axis: ids, axis"),
];

impl PartsCommand {
    pub fn label(&self) -> String {
        match self {
            PartsCommand::ExtractFaces { remove: true, .. } => "Detach faces".into(),
            PartsCommand::ExtractFaces { .. } => "Duplicate faces".into(),
            PartsCommand::Separate { .. } => "Separate shells".into(),
            PartsCommand::Combine { .. } => "Combine objects".into(),
            PartsCommand::Pieces { .. } => "Split into piece objects".into(),
            PartsCommand::Align { .. } => "Align objects".into(),
            PartsCommand::Distribute { .. } => "Distribute objects".into(),
        }
    }

    fn targets(&self) -> Vec<ObjectId> {
        match self {
            PartsCommand::ExtractFaces { id, remove: true, .. } | PartsCommand::Separate { id } => vec![*id],
            PartsCommand::ExtractFaces { .. } | PartsCommand::Pieces { .. } => Vec::new(),
            PartsCommand::Combine { ids } | PartsCommand::Align { ids, .. } | PartsCommand::Distribute { ids, .. } => ids.clone(),
        }
    }
}

/// The objects a command edits, for the lock check.
pub fn check_unlocked(doc: &Document, cmd: &PartsCommand) -> Result<(), EngineError> {
    for id in cmd.targets() {
        if doc.scene.is_locked(id) {
            let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
            return invalid(format!("{name} is locked; unlock it first"));
        }
    }
    Ok(())
}

/// A mesh object's build-history result, refusing other kinds.
fn mesh_of(doc: &mut Document, id: ObjectId) -> Result<Arc<PolyMesh>, EngineError> {
    match doc.scene.get(id) {
        Some(o) if matches!(o.kind, ObjectKind::Mesh { .. }) => {}
        Some(o) => return invalid(format!("{} is not a mesh object", o.name)),
        None => return Err(SceneError::NoObject(id).into()),
    }
    Ok(doc.eval.steps_output(&doc.scene, id, usize::MAX).mesh)
}

/// Most piece objects one split makes.
pub const MAX_PIECES: usize = 4_096;

/// The faces of `m` grouped by patch, each as its own mesh centred on the origin, with where its
/// centre was. At most [`MAX_PIECES`] patches (checked before anything is copied).
fn pieces_by_patch(m: &PolyMesh) -> Result<Vec<(PolyMesh, Vec3)>, EngineError> {
    let polys = m.to_polygons();
    let mut patches: Vec<u32> = polys.iter().map(|p| p.patch).collect();
    patches.sort_unstable();
    patches.dedup();
    if patches.len() > MAX_PIECES {
        return invalid(format!("the result has {} pieces, more than the {MAX_PIECES} that can become objects", patches.len()));
    }
    let pos = m.positions();
    let mut out = Vec::with_capacity(patches.len());
    for patch in patches {
        let mut map: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        let mut positions: Vec<Vec3> = Vec::new();
        let mut faces = Vec::new();
        for p in polys.iter().filter(|p| p.patch == patch) {
            let mut q = p.clone();
            for v in &mut q.verts {
                let next = positions.len() as u32;
                let at = *map.entry(*v).or_insert_with(|| {
                    positions.push(pos.get(*v as usize).copied().unwrap_or(Vec3::ZERO));
                    next
                });
                *v = at;
            }
            q.patch = 0;
            faces.push(q);
        }
        if positions.is_empty() {
            continue;
        }
        let centre = positions.iter().copied().sum::<Vec3>() / positions.len() as f32;
        for p in &mut positions {
            *p -= centre;
        }
        let (mesh, _) = PolyMesh::build(positions, faces).map_err(|e| EngineError::Invalid(e.to_string()))?;
        out.push((mesh, centre));
    }
    Ok(out)
}

/// A new mesh object beside `like` (same parent, transform, pivot and material).
fn add_like(doc: &mut Document, like: ObjectId, name: &str, mesh: PolyMesh) -> Result<ObjectId, EngineError> {
    let o = doc.scene.get(like).cloned().ok_or(SceneError::NoObject(like))?;
    let unique = doc.scene.unique_name(name);
    let id = doc.scene.add(unique, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, o.parent)?;
    let n = doc.scene.edit(id)?;
    n.transform = o.transform;
    n.pivot = o.pivot;
    n.material = o.material;
    n.surface_materials = o.surface_materials;
    Ok(id)
}

fn no_children(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    if !doc.scene.children(id).is_empty() {
        let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
        return invalid(format!("{name} has objects inside it; move them out first"));
    }
    Ok(())
}

fn unique_ids(ids: &[ObjectId], min: usize) -> Result<(), EngineError> {
    if ids.len() < min {
        return invalid(format!("this needs at least {min} objects"));
    }
    if ids.len() > MAX_OBJECTS {
        return invalid(format!("this takes at most {MAX_OBJECTS} objects"));
    }
    if ids.iter().enumerate().any(|(i, id)| ids.get(..i).is_some_and(|before| before.contains(id))) {
        return invalid("an object is listed twice");
    }
    Ok(())
}

/// World-space bounds of an object's final mesh.
fn world_bounds(doc: &mut Document, id: ObjectId) -> Option<(Vec3, Vec3)> {
    let m = doc.eval.evaluate(&doc.scene, id).mesh;
    if m.vertex_count() == 0 {
        return None;
    }
    let w = doc.scene.world_matrix(id);
    let (lo, hi) = m.bounds();
    let mut out = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for i in 0..8 {
        let c = Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
        let p = w.transform_point3(c);
        out = (out.0.min(p), out.1.max(p));
    }
    Some(out)
}

/// Move an object by `delta` in world space (its translation is in its parent's space).
fn shift(doc: &mut Document, id: ObjectId, delta: Vec3) -> Result<(), EngineError> {
    let parent = doc.scene.get(id).and_then(|o| o.parent);
    let to_parent = parent.map_or(Mat4::IDENTITY, |p| doc.scene.world_matrix(p).inverse());
    let d = to_parent.transform_vector3(delta);
    if !d.is_finite() {
        return invalid("the object's parent cannot be inverted (a zero scale)");
    }
    doc.scene.edit(id)?.transform.translation += d;
    Ok(())
}

pub fn apply(doc: &mut Document, cmd: &PartsCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let err = |e: modelcraft_ops::OpError| EngineError::Invalid(e.to_string());
    match cmd {
        PartsCommand::ExtractFaces { id, faces, remove } => {
            let m = mesh_of(doc, *id)?;
            modelcraft_ops::edit::check_selection(faces, m.face_count(), "face").map_err(err)?;
            let part = modelcraft_ops::parts::extract_faces(&m, faces).map_err(err)?;
            let name = doc.scene.get(*id).map(|o| format!("{} Part", o.name)).unwrap_or_default();
            let new = add_like(doc, *id, &name, part)?;
            if *remove {
                let sid = doc.scene.fresh_id();
                if let ObjectKind::Mesh { steps, .. } = &mut doc.scene.edit(*id)?.kind {
                    steps.push(modelcraft_scene::Step { id: sid, enabled: true, op: StepOp::DeleteFaces { faces: faces.clone() } });
                }
            }
            out.created.push(new);
        }
        PartsCommand::Separate { id } => {
            no_children(doc, *id)?;
            let m = mesh_of(doc, *id)?;
            let shells = modelcraft_ops::parts::shells(&m).map_err(err)?;
            if shells.len() < 2 {
                return invalid("the mesh is one piece; there is nothing to separate");
            }
            let name = doc.scene.get(*id).map(|o| o.name.clone()).unwrap_or_default();
            for faces in &shells {
                let part = modelcraft_ops::parts::extract_faces(&m, faces).map_err(err)?;
                let new = add_like(doc, *id, &name, part)?;
                out.created.push(new);
            }
            doc.scene.remove(*id);
        }
        PartsCommand::Pieces { id } => {
            let Some(o) = doc.scene.get(*id).cloned() else { return Err(SceneError::NoObject(*id).into()) };
            if !o.kind.makes_geometry() {
                return invalid(format!("{} makes no geometry to split", o.name));
            }
            let m = doc.eval.evaluate(&doc.scene, *id).mesh;
            let pieces = pieces_by_patch(&m)?;
            if pieces.len() < 2 {
                return invalid("the result is one piece; there is nothing to split");
            }
            let name = doc.scene.unique_name(&format!("{} pieces", o.name));
            let group = doc.scene.add(name, ObjectKind::Group, o.parent)?;
            {
                let g = doc.scene.edit(group)?;
                g.transform = o.transform;
                g.pivot = o.pivot;
            }
            out.created.push(group);
            for (n, (mesh, centre)) in pieces.into_iter().enumerate() {
                let piece = doc.scene.unique_name(&format!("{} piece {}", o.name, n + 1));
                let pid = doc.scene.add(piece, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, Some(group))?;
                let p = doc.scene.edit(pid)?;
                p.transform.translation = centre;
                p.material = o.material.clone();
                out.created.push(pid);
            }
            doc.scene.edit(*id)?.visible = false;
        }
        PartsCommand::Combine { ids } => {
            unique_ids(ids, 2)?;
            let Some(&first) = ids.first() else { return invalid("nothing to combine") };
            let mut meshes = Vec::with_capacity(ids.len());
            for id in ids {
                no_children(doc, *id)?;
                meshes.push((mesh_of(doc, *id)?, doc.scene.world_matrix(*id)));
            }
            let to_first = doc.scene.world_matrix(first).inverse();
            if !to_first.is_finite() {
                return invalid("the first object cannot be inverted (a zero scale)");
            }
            let parts: Vec<(&PolyMesh, Mat4)> = meshes.iter().map(|(m, w)| (m.as_ref(), to_first * *w)).collect();
            let joined = modelcraft_ops::connect::connect(&parts, 0.0).map_err(err)?;
            let name = doc.scene.get(first).map(|o| o.name.clone()).unwrap_or_default();
            let new = add_like(doc, first, &name, joined)?;
            for id in ids {
                doc.scene.remove(*id);
            }
            out.created.push(new);
        }
        PartsCommand::Align { ids, axis, to } => {
            unique_ids(ids, 2)?;
            let a = usize::from((*axis).min(2));
            let key = |b: (Vec3, Vec3)| match to {
                AlignTo::Min => b.0[a],
                AlignTo::Center => (b.0[a] + b.1[a]) * 0.5,
                AlignTo::Max => b.1[a],
            };
            let Some(&first) = ids.first() else { return invalid("nothing to align") };
            let target = world_bounds(doc, first).map(key).ok_or_else(|| EngineError::Invalid("the first object has no geometry to align to".into()))?;
            for id in ids.iter().skip(1) {
                let Some(b) = world_bounds(doc, *id) else { continue };
                let mut d = Vec3::ZERO;
                d[a] = target - key(b);
                shift(doc, *id, d)?;
            }
        }
        PartsCommand::Distribute { ids, axis } => {
            unique_ids(ids, 3)?;
            let a = usize::from((*axis).min(2));
            let mut at: Vec<(f32, ObjectId)> = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(b) = world_bounds(doc, *id) {
                    at.push(((b.0[a] + b.1[a]) * 0.5, *id));
                }
            }
            if at.len() < 3 {
                return invalid("this needs at least 3 objects with geometry");
            }
            at.sort_by(|x, y| x.0.total_cmp(&y.0));
            let (Some(lo), Some(hi)) = (at.first().map(|x| x.0), at.last().map(|x| x.0)) else { return Ok(()) };
            let step = (hi - lo) / (at.len() - 1) as f32;
            for (i, (c, id)) in at.iter().enumerate() {
                let mut d = Vec3::ZERO;
                d[a] = lo + step * i as f32 - c;
                if d != Vec3::ZERO {
                    shift(doc, *id, d)?;
                }
            }
        }
    }
    Ok(())
}
