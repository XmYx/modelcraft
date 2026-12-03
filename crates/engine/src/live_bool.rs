//! Boolean parts: sculpted objects inside a boolean generator, each with a role of its own (adds,
//! cuts away, keeps the overlap). The generator shows the result live; sculpting a part re-runs it
//! when the stroke ends ([`Document::sync_boolean_part`]), and Make Real bakes the result into one
//! mesh while the parts stay, hidden, inside the generator.
//!
//! One command, `live_bool`, with the operation in `op`:
//! `{"cmd":"live_bool","op":"group","ids":[3,4]}`. Each is one undo step.

use glam::Mat4;
use modelcraft_ops::boolean::BoolOp;
use modelcraft_scene::generator::{Generator, MAX_BOOLEAN_INPUTS};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LiveBoolCommand {
    /// Give objects a boolean role (`union`, `subtract`, `intersect`), or clear it with `null`.
    SetRole { ids: Vec<ObjectId>, role: Option<BoolOp> },
    /// Put two or more closed objects of one group inside a new boolean generator, in the order
    /// given; a part without a role adds.
    Group { ids: Vec<ObjectId> },
    /// Take the parts out of boolean generator `id` (or of the one part `id` is in), where they
    /// are now, and remove the generator.
    Ungroup { id: ObjectId },
    /// A new mesh of what boolean generator `id` (or the one part `id` is in) shows; the
    /// generator and its parts are kept, hidden.
    MakeReal { id: ObjectId },
}

impl LiveBoolCommand {
    pub fn label(&self) -> String {
        match self {
            LiveBoolCommand::SetRole { role: Some(r), .. } => format!("Boolean role: {}", r.name()),
            LiveBoolCommand::SetRole { role: None, .. } => "Clear boolean role".into(),
            LiveBoolCommand::Group { .. } => "Make boolean parts".into(),
            LiveBoolCommand::Ungroup { .. } => "Release boolean parts".into(),
            LiveBoolCommand::MakeReal { .. } => "Make boolean real".into(),
        }
    }
}

/// The operations of `live_bool`, for `modelcraft-cli commands`.
pub const COMMANDS: &[(&str, &str)] = &[
    ("set_role", "ids, role (union, subtract, intersect or null): what each object does as a boolean part"),
    ("group", "ids (2 to 16 closed objects in one group): put them inside a new boolean generator that shows the result live"),
    ("ungroup", "id (the boolean or one of its parts): take the parts out and remove the generator"),
    ("make_real", "id (the boolean or one of its parts): a new mesh of the result; the generator and its parts are kept, hidden"),
];

/// The objects a command edits, for the lock check.
pub fn check_unlocked(doc: &Document, cmd: &LiveBoolCommand) -> Result<(), EngineError> {
    let ids: Vec<ObjectId> = match cmd {
        LiveBoolCommand::SetRole { ids, .. } | LiveBoolCommand::Group { ids } => ids.clone(),
        LiveBoolCommand::Ungroup { id } => vec![boolean_of(doc, *id).unwrap_or(*id)],
        LiveBoolCommand::MakeReal { .. } => Vec::new(),
    };
    for id in ids {
        if doc.scene.is_locked(id) {
            let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
            return invalid(format!("{name} is locked; unlock it first"));
        }
    }
    Ok(())
}

/// The boolean generator `id` is, or the one it is a part of.
pub fn boolean_of(doc: &Document, id: ObjectId) -> Option<ObjectId> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Generator { generator: Generator::Boolean { .. } }) => Some(id),
        _ => doc.scene.boolean_of(id),
    }
}

pub fn apply(doc: &mut Document, cmd: &LiveBoolCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        LiveBoolCommand::SetRole { ids, role } => {
            if ids.is_empty() {
                return invalid("select the parts to give a role");
            }
            if ids.len() > crate::procedural::MAX_INPUTS {
                return invalid(format!("at most {} objects at once", crate::procedural::MAX_INPUTS));
            }
            for id in ids {
                let o = doc.scene.get(*id).ok_or(SceneError::NoObject(*id))?;
                if !o.kind.makes_geometry() {
                    return invalid(format!("{} makes no mesh, so it cannot be a boolean part", o.name));
                }
            }
            for id in ids {
                doc.scene.edit(*id)?.bool_role = *role;
            }
        }
        LiveBoolCommand::Group { ids } => group(doc, ids, out)?,
        LiveBoolCommand::Ungroup { id } => ungroup(doc, *id)?,
        LiveBoolCommand::MakeReal { id } => make_real(doc, *id, out)?,
    }
    Ok(())
}

fn group(doc: &mut Document, ids: &[ObjectId], out: &mut Outcome) -> Result<(), EngineError> {
    if ids.len() < 2 {
        return invalid("select two or more objects to make boolean parts");
    }
    if ids.len() > MAX_BOOLEAN_INPUTS {
        return invalid(format!("a boolean combines at most {MAX_BOOLEAN_INPUTS} parts"));
    }
    let parent = doc.scene.get(ids[0]).ok_or(SceneError::NoObject(ids[0]))?.parent;
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return invalid("an object is listed twice");
        }
        let o = doc.scene.get(*id).ok_or(SceneError::NoObject(*id))?;
        let name = o.name.clone();
        if !o.kind.makes_geometry() {
            return invalid(format!("{name} makes no mesh, so it cannot be a boolean part"));
        }
        if o.parent != parent {
            return invalid("the parts must be in the same group: move them next to each other first");
        }
        if doc.scene.boolean_of(*id).is_some() {
            return invalid(format!("{name} is a boolean part already"));
        }
        let m = doc.eval.evaluate(&doc.scene, *id).mesh;
        if m.face_count() == 0 {
            return invalid(format!("{name} has no faces"));
        }
        if (0..m.edge_count() as u32).any(|e| m.is_boundary_edge(e)) {
            return invalid(format!("{name} is not a closed surface: a boolean part needs one (close its holes first)"));
        }
    }
    let name = doc.scene.unique_name("Boolean Parts");
    let gen_id = doc.scene.add(name, ObjectKind::Generator { generator: Generator::Boolean { op: BoolOp::Union } }, parent)?;
    for id in ids {
        doc.scene.reparent(*id, Some(gen_id))?;
        let o = doc.scene.edit(*id)?;
        if o.bool_role.is_none() {
            o.bool_role = Some(BoolOp::Union);
        }
    }
    out.warnings.extend(doc.eval.evaluate(&doc.scene, gen_id).errors.iter().map(|e| e.message.clone()));
    out.created.push(gen_id);
    Ok(())
}

fn ungroup(doc: &mut Document, id: ObjectId) -> Result<(), EngineError> {
    let gen_id = boolean_of(doc, id).ok_or_else(|| EngineError::Invalid("select a boolean or one of its parts".into()))?;
    let g = doc.scene.get(gen_id).ok_or(SceneError::NoObject(gen_id))?;
    let (parent, frame) = (g.parent, g.local_matrix());
    for c in doc.scene.children(gen_id) {
        doc.scene.reparent(c, parent)?;
        // Where the generator stood is now part of each child's own placement.
        if frame != Mat4::IDENTITY {
            let o = doc.scene.edit(c)?;
            let (scale, rotation, translation) = (frame * o.transform.matrix()).to_scale_rotation_translation();
            if scale.is_finite() && rotation.is_finite() && translation.is_finite() {
                o.transform = modelcraft_scene::Transform { translation, rotation, scale }.sanitized();
            }
        }
    }
    if doc.sculpt.as_ref().is_some_and(|s| s.id == gen_id) {
        doc.sculpt = None;
    }
    doc.scene.remove(gen_id);
    Ok(())
}

fn make_real(doc: &mut Document, id: ObjectId, out: &mut Outcome) -> Result<(), EngineError> {
    let gen_id = boolean_of(doc, id).ok_or_else(|| EngineError::Invalid("select a boolean or one of its parts".into()))?;
    let e = doc.eval.evaluate(&doc.scene, gen_id);
    let g = doc.scene.get(gen_id).ok_or(SceneError::NoObject(gen_id))?;
    let name = g.name.clone();
    if let Some(err) = e.errors.first() {
        return invalid(format!("{name} cannot be made real while it has an error: {}", err.message));
    }
    if e.mesh.face_count() == 0 {
        return invalid(format!("{name} shows no mesh to make real"));
    }
    let (parent, transform, pivot) = (g.parent, g.transform, g.pivot);
    // The result takes the look of the first part (the generator's own material is the default one).
    let material = doc.scene.children(gen_id).into_iter().find_map(|c| doc.scene.get(c).map(|o| o.material.clone())).unwrap_or_else(|| g.material.clone());
    let result_name = doc.scene.unique_name(&format!("{name} Result"));
    let made = doc.scene.add(result_name, ObjectKind::Mesh { source: Source::Mesh { mesh: e.mesh.clone() }, steps: Vec::new() }, parent)?;
    {
        let o = doc.scene.edit(made)?;
        o.transform = transform;
        o.pivot = pivot;
        o.material = material;
    }
    doc.scene.edit(gen_id)?.visible = false;
    // A session on one of the parts ends: the parts are hidden now.
    if doc.sculpt.as_ref().is_some_and(|s| doc.scene.subtree(gen_id).contains(&s.id)) {
        doc.sculpt = None;
    }
    out.created.push(made);
    Ok(())
}

impl Document {
    /// Write the sculpt session back into the scene when its object is a boolean part and no
    /// stroke is running, so the boolean re-runs with the new shape. While a stroke runs the scene
    /// keeps the last result and only the part itself changes.
    pub fn sync_boolean_part(&mut self) {
        let due = self.sculpt.as_ref().is_some_and(|s| s.unsynced && !s.mesh.in_stroke() && self.scene.boolean_of(s.id).is_some());
        if due {
            self.sync_sculpt();
        }
    }
}
