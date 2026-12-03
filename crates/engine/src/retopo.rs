//! Retopology commands: draw a new low-poly mesh on top of a reference object. One command,
//! `retopo`, with the operation in `op`: `{"cmd":"retopo","op":"face","reference":2,"corners":[…]}`.
//!
//! The reference is any object with a mesh (a sculpt included), taken as it shows (its final
//! mesh, in world space). Every new or moved point goes onto its surface, lifted a little along
//! the surface normal ([`modelcraft_ops::retopo`]). What a command draws is stored as plain
//! history steps on the retopology mesh (`add_faces`, `place_points`), so each command is one
//! undo step and the history replays without the reference.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::retopo::{self, Corner, Surface};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source, Step, StepOp};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

fn five() -> u32 {
    5
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RetopoCommand {
    /// One face of three or four corners: vertices `{"at":"vertex","v":3}` of the retopology mesh
    /// `id` or points `{"at":"point","p":[x,y,z]}` in world space, which go onto the reference.
    /// Without `id`, a new mesh object is made of the face.
    Face {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<ObjectId>,
        reference: ObjectId,
        corners: Vec<Corner>,
        #[serde(default)]
        symmetry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f32>,
    },
    /// A quad on each border edge, pulled outwards along the surface by `distance` (the edges'
    /// mean length when left out), or moved toward the world point `to`; a run of edges makes a
    /// strip.
    Extend {
        id: ObjectId,
        reference: ObjectId,
        edges: Vec<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        distance: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<Vec3>,
        #[serde(default)]
        symmetry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f32>,
    },
    /// Even out the points `verts` (all when empty) while keeping them on the surface; border
    /// points stay.
    Relax {
        id: ObjectId,
        reference: ObjectId,
        #[serde(default)]
        verts: Vec<u32>,
        #[serde(default = "five")]
        iterations: u32,
        #[serde(default)]
        symmetry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f32>,
    },
    /// Move the points `verts` (all when empty) back onto the surface.
    Project {
        id: ObjectId,
        reference: ObjectId,
        #[serde(default)]
        verts: Vec<u32>,
        #[serde(default)]
        symmetry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f32>,
    },
}

/// The `op` names of the `retopo` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "face",
        "Draw a face of 3 or 4 corners on the reference ({at: vertex, v} of mesh id, or {at: point, p} in world space; no id: a new mesh): id?, reference, corners, symmetry?, offset?",
    ),
    (
        "extend",
        "Pull border edges of the retopology mesh out along the reference into quads (a run makes a strip): id, reference, edges, distance?, to?, symmetry?, offset?",
    ),
    ("relax", "Even out points (all when empty) keeping them on the reference; borders stay: id, reference, verts?, iterations?, symmetry?, offset?"),
    ("project", "Move points (all when empty) back onto the reference: id, reference, verts?, symmetry?, offset?"),
];

impl RetopoCommand {
    pub fn label(&self) -> String {
        match self {
            RetopoCommand::Face { .. } => "Draw retopology face".into(),
            RetopoCommand::Extend { edges, .. } if edges.len() > 1 => "Extend retopology strip".into(),
            RetopoCommand::Extend { .. } => "Extend retopology edge".into(),
            RetopoCommand::Relax { .. } => "Relax on surface".into(),
            RetopoCommand::Project { .. } => "Project onto surface".into(),
        }
    }

    /// The retopology mesh the command edits, if it names one.
    pub fn target(&self) -> Option<ObjectId> {
        match self {
            RetopoCommand::Face { id, .. } => *id,
            RetopoCommand::Extend { id, .. } | RetopoCommand::Relax { id, .. } | RetopoCommand::Project { id, .. } => Some(*id),
        }
    }

    fn reference(&self) -> ObjectId {
        match self {
            RetopoCommand::Face { reference, .. }
            | RetopoCommand::Extend { reference, .. }
            | RetopoCommand::Relax { reference, .. }
            | RetopoCommand::Project { reference, .. } => *reference,
        }
    }

    fn offset(&self) -> Option<f32> {
        match self {
            RetopoCommand::Face { offset, .. }
            | RetopoCommand::Extend { offset, .. }
            | RetopoCommand::Relax { offset, .. }
            | RetopoCommand::Project { offset, .. } => *offset,
        }
    }
}

/// Refuse an edit of a locked retopology mesh.
pub fn check_unlocked(doc: &Document, cmd: &RetopoCommand) -> Result<(), EngineError> {
    if let Some(id) = cmd.target()
        && doc.scene.is_locked(id)
    {
        let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
        return invalid(format!("{name} is locked; unlock it first"));
    }
    Ok(())
}

/// The retopology mesh's current mesh (its build-history result), refusing other kinds.
fn target_mesh(doc: &mut Document, id: ObjectId) -> Result<Arc<PolyMesh>, EngineError> {
    match doc.scene.get(id) {
        Some(o) if matches!(o.kind, ObjectKind::Mesh { .. }) => {}
        Some(o) => return invalid(format!("{} is not a mesh object", o.name)),
        None => return Err(SceneError::NoObject(id).into()),
    }
    Ok(doc.eval.steps_output(&doc.scene, id, usize::MAX).mesh)
}

/// The reference's surface in the space of `id` (world space for a new mesh).
fn surface(doc: &mut Document, id: Option<ObjectId>, reference: ObjectId, offset: Option<f32>) -> Result<Surface, EngineError> {
    if id == Some(reference) {
        return invalid("the retopology mesh cannot be its own reference");
    }
    if doc.scene.get(reference).is_none() {
        return Err(SceneError::NoObject(reference).into());
    }
    // The sculpt session's latest strokes belong in the reference.
    doc.sync_sculpt();
    let m = doc.eval.evaluate(&doc.scene, reference).mesh;
    let to = match id {
        Some(id) => doc.scene.world_matrix(id).inverse() * doc.scene.world_matrix(reference),
        None => doc.scene.world_matrix(reference),
    };
    Surface::new(&m, to, offset).map_err(|e| EngineError::Invalid(e.to_string()))
}

/// World points into the space of `id`.
fn to_local(doc: &Document, id: Option<ObjectId>) -> Result<glam::Mat4, EngineError> {
    let m = id.map_or(glam::Mat4::IDENTITY, |id| doc.scene.world_matrix(id).inverse());
    if !m.is_finite() {
        return invalid("the retopology mesh cannot be inverted (a zero scale)");
    }
    Ok(m)
}

fn push_step(doc: &mut Document, id: ObjectId, op: StepOp, out: &mut Outcome) -> Result<(), EngineError> {
    let sid = doc.scene.fresh_id();
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::Mesh { steps, .. } => steps.push(Step { id: sid, enabled: true, op }),
        _ => return invalid("not a mesh object"),
    }
    let e = doc.eval.evaluate(&doc.scene, id);
    // The faces were checked against the mesh, so a step error here is a real failure.
    if let Some(err) = e.errors.first() {
        let msg = err.message.clone();
        if let ObjectKind::Mesh { steps, .. } = &mut doc.scene.edit(id)?.kind {
            steps.pop();
        }
        doc.eval.evaluate(&doc.scene, id);
        return invalid(msg);
    }
    out.warnings.extend(e.warnings.iter().map(|w| w.message.clone()));
    Ok(())
}

pub fn apply(doc: &mut Document, cmd: &RetopoCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let err = |e: modelcraft_ops::OpError| EngineError::Invalid(e.to_string());
    let s = surface(doc, cmd.target(), cmd.reference(), cmd.offset())?;
    match cmd {
        RetopoCommand::Face { id, corners, symmetry, .. } => {
            let local = to_local(doc, *id)?;
            let corners: Vec<Corner> = corners
                .iter()
                .map(|c| match *c {
                    Corner::Point { p } => Corner::Point { p: local.transform_point3(p) },
                    v => v,
                })
                .collect();
            match id {
                Some(id) => {
                    let m = target_mesh(doc, *id)?;
                    let faces = retopo::face(&m, &corners, &s, *symmetry).map_err(err)?;
                    push_step(doc, *id, StepOp::AddFaces { faces }, out)?;
                }
                None => {
                    if corners.iter().any(|c| matches!(c, Corner::Vertex { .. })) {
                        return invalid("a new retopology mesh has no vertices yet: give points");
                    }
                    let empty = PolyMesh::default();
                    let faces = retopo::face(&empty, &corners, &s, *symmetry).map_err(err)?;
                    let mesh = retopo::add_faces(&empty, &faces).map_err(err)?;
                    let base = doc.scene.get(cmd.reference()).map(|o| format!("{} Retopology", o.name)).unwrap_or_else(|| "Retopology".into());
                    let name = doc.scene.unique_name(&base);
                    let new = doc.scene.add(name, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, None)?;
                    out.created.push(new);
                }
            }
        }
        RetopoCommand::Extend { id, edges, distance, to, symmetry, .. } => {
            let m = target_mesh(doc, *id)?;
            let to = match to {
                Some(t) => Some(to_local(doc, Some(*id))?.transform_point3(*t)),
                None => None,
            };
            let faces = retopo::extend(&m, edges, &s, *distance, to, *symmetry).map_err(err)?;
            push_step(doc, *id, StepOp::AddFaces { faces }, out)?;
        }
        RetopoCommand::Relax { id, verts, iterations, symmetry, .. } => {
            let m = target_mesh(doc, *id)?;
            let pos = retopo::relax(&m, verts, &s, *iterations, *symmetry).map_err(err)?;
            place(doc, *id, &m, pos, out)?;
        }
        RetopoCommand::Project { id, verts, symmetry, .. } => {
            let m = target_mesh(doc, *id)?;
            let pos = retopo::project(&m, verts, &s, *symmetry).map_err(err)?;
            place(doc, *id, &m, pos, out)?;
        }
    }
    Ok(())
}

/// Store the points that moved as one `place_points` step; nothing moving is an error.
fn place(doc: &mut Document, id: ObjectId, m: &PolyMesh, pos: Vec<Vec3>, out: &mut Outcome) -> Result<(), EngineError> {
    let (verts, positions): (Vec<u32>, Vec<Vec3>) =
        pos.iter().enumerate().filter(|(v, p)| m.positions().get(*v).is_some_and(|q| q.distance(**p) > 1e-7)).map(|(v, p)| (v as u32, *p)).unzip();
    if verts.is_empty() {
        return invalid("nothing moved: the points already sit on the surface");
    }
    push_step(doc, id, StepOp::PlacePoints { verts, positions }, out)
}
