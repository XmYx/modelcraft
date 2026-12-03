//! Surface materials: materials painted on regions of one mesh. One command, `surface_material`,
//! with the operation in `op`: `{"cmd":"surface_material","op":"add","id":3,"name":"Rust"}`.
//!
//! An object keeps a list of surface materials ([`modelcraft_scene::SurfaceMaterial`]); every face
//! of its mesh has a slot, 0 for the object's own material and `k` for entry `k - 1` of the list.
//! The list changes through these commands; the faces' slots change through history steps
//! (`MaterialStroke` from the Material Brush, `FillMaterial` from fills), so painting undoes and
//! replays like any other edit. Deleting a surface material is one undo step that removes the
//! entry and adds a `RemoveMaterialSlot` step, which puts its faces back on slot 0 and moves the
//! slots above it down one.

use modelcraft_ops::surface::MAX_SLOT;
use modelcraft_scene::{Material, ObjectId, ObjectKind, SceneError, Step, StepOp, SurfaceMaterial};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

/// Longest surface-material name kept.
pub const MAX_NAME: usize = 256;

/// What a fill reaches from the faces it lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spread {
    /// The listed faces (every face when none is listed).
    #[default]
    Faces,
    /// The connected faces around each listed face that share its slot (a bucket fill).
    Region,
    /// Every face in the patch of each listed face.
    Patch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SurfaceMaterialCommand {
    /// Add a surface material at the end of the list (a copy of the object's own material when
    /// none is given).
    Add {
        id: ObjectId,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        material: Option<Material>,
    },
    /// Change the material of slot `slot` (1 and up; 0 is the object's material, `set_material`).
    Set {
        id: ObjectId,
        slot: u32,
        material: Material,
    },
    Rename {
        id: ObjectId,
        slot: u32,
        name: String,
    },
    /// Delete slot `slot`: its faces go back to the object's own material.
    Delete {
        id: ObjectId,
        slot: u32,
    },
    /// Paint `slot` on faces: the listed ones, or the regions or patches around them.
    Fill {
        id: ObjectId,
        slot: u32,
        #[serde(default)]
        faces: Vec<u32>,
        #[serde(default)]
        spread: Spread,
    },
}

/// The `op` names of the `surface_material` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("add", "Add a surface material to an object: id, name?, material?"),
    ("set", "Change a surface material: id, slot (1 and up), material"),
    ("rename", "Rename a surface material: id, slot, name"),
    ("delete", "Delete a surface material; its faces go back to the object's material: id, slot"),
    ("fill", "Paint a slot on faces: id, slot, faces (empty: all), spread (faces, region, patch)"),
];

impl SurfaceMaterialCommand {
    pub fn label(&self) -> String {
        match self {
            SurfaceMaterialCommand::Add { .. } => "Add surface material".into(),
            SurfaceMaterialCommand::Set { .. } => "Surface material".into(),
            SurfaceMaterialCommand::Rename { .. } => "Rename surface material".into(),
            SurfaceMaterialCommand::Delete { .. } => "Delete surface material".into(),
            SurfaceMaterialCommand::Fill { .. } => "Fill material".into(),
        }
    }

    pub fn target(&self) -> ObjectId {
        match self {
            SurfaceMaterialCommand::Add { id, .. }
            | SurfaceMaterialCommand::Set { id, .. }
            | SurfaceMaterialCommand::Rename { id, .. }
            | SurfaceMaterialCommand::Delete { id, .. }
            | SurfaceMaterialCommand::Fill { id, .. } => *id,
        }
    }
}

/// Refuse an edit of a locked object.
pub fn check_unlocked(doc: &Document, cmd: &SurfaceMaterialCommand) -> Result<(), EngineError> {
    let id = cmd.target();
    if doc.scene.is_locked(id) {
        let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
        return invalid(format!("{name} is locked; unlock it first"));
    }
    Ok(())
}

/// A material with its numbers in range (as `set_material` keeps them).
pub fn sanitized(material: &Material) -> Material {
    let mut m = material.clone();
    m.base_color = m.base_color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 });
    m.metallic = if m.metallic.is_finite() { m.metallic.clamp(0.0, 1.0) } else { 0.0 };
    m.roughness = if m.roughness.is_finite() { m.roughness.clamp(0.0, 1.0) } else { 0.5 };
    m.emission = m.emission.map(|c| if c.is_finite() { c.max(0.0) } else { 0.0 });
    m.emission_strength = if m.emission_strength.is_finite() { m.emission_strength.max(0.0) } else { 0.0 };
    m
}

fn clean_name(name: &str) -> Result<String, EngineError> {
    let n: String = name.trim().chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if n.is_empty() {
        return invalid("a name cannot be empty");
    }
    Ok(n)
}

/// The entry of slot `slot` (1 and up).
fn entry(doc: &mut Document, id: ObjectId, slot: u32) -> Result<&mut SurfaceMaterial, EngineError> {
    let o = doc.scene.edit(id)?;
    let n = o.surface_materials.len();
    match slot.checked_sub(1).and_then(|i| o.surface_materials.get_mut(i as usize)) {
        Some(e) => Ok(e),
        None => invalid(format!("surface material {slot} does not exist (the object has {n}; slot 0 is its own material)")),
    }
}

fn push_step(doc: &mut Document, id: ObjectId, op: StepOp) -> Result<(), EngineError> {
    let sid = doc.scene.fresh_id();
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::Mesh { steps, .. } => {
            steps.push(Step { id: sid, enabled: true, op });
            Ok(())
        }
        _ => invalid("materials are painted on mesh objects"),
    }
}

pub fn apply(doc: &mut Document, cmd: &SurfaceMaterialCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        SurfaceMaterialCommand::Add { id, name, material } => {
            let o = doc.scene.get(*id).ok_or(SceneError::NoObject(*id))?;
            if !matches!(o.kind, ObjectKind::Mesh { .. }) {
                return invalid(format!("{} is not a mesh object; materials are painted on meshes", o.name));
            }
            if o.surface_materials.len() >= MAX_SLOT as usize {
                return invalid(format!("an object has at most {MAX_SLOT} surface materials"));
            }
            let material = sanitized(material.as_ref().unwrap_or(&o.material));
            let name = match name {
                Some(n) => clean_name(n)?,
                None => format!("Material {}", o.surface_materials.len() + 1),
            };
            doc.scene.edit(*id)?.surface_materials.push(SurfaceMaterial { name, material });
        }
        SurfaceMaterialCommand::Set { id, slot, material } => entry(doc, *id, *slot)?.material = sanitized(material),
        SurfaceMaterialCommand::Rename { id, slot, name } => {
            let name = clean_name(name)?;
            entry(doc, *id, *slot)?.name = name;
        }
        SurfaceMaterialCommand::Delete { id, slot } => {
            entry(doc, *id, *slot)?;
            if !matches!(doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })) {
                return invalid("materials are painted on mesh objects");
            }
            doc.scene.edit(*id)?.surface_materials.remove((*slot - 1) as usize);
            push_step(doc, *id, StepOp::RemoveMaterialSlot { slot: *slot })?;
        }
        SurfaceMaterialCommand::Fill { id, slot, faces, spread } => {
            let o = doc.scene.get(*id).ok_or(SceneError::NoObject(*id))?;
            if *slot as usize > o.surface_materials.len() {
                return invalid(format!("surface material {slot} does not exist (the object has {})", o.surface_materials.len()));
            }
            if !matches!(o.kind, ObjectKind::Mesh { .. }) {
                return invalid("materials are painted on mesh objects");
            }
            let mesh = doc.eval.steps_output(&doc.scene, *id, usize::MAX).mesh;
            let nf = mesh.face_count();
            if faces.len() > nf.max(1) * 2 {
                return invalid("the face list is longer than the mesh");
            }
            if let Some(f) = faces.iter().find(|f| **f as usize >= nf) {
                return invalid(format!("face {f} does not exist (the mesh has {nf})"));
            }
            let mut list: Vec<u32> = match spread {
                Spread::Faces => faces.clone(),
                Spread::Region | Spread::Patch if faces.is_empty() => return invalid("pick a face to fill from"),
                Spread::Region => faces.iter().flat_map(|f| modelcraft_ops::surface::region(&mesh, *f)).collect(),
                Spread::Patch => faces.iter().flat_map(|f| modelcraft_ops::surface::patch_faces(&mesh, *f)).collect(),
            };
            list.sort_unstable();
            list.dedup();
            push_step(doc, *id, StepOp::FillMaterial { faces: list, slot: *slot })?;
            let e = doc.eval.evaluate(&doc.scene, *id);
            out.warnings.extend(e.errors.iter().chain(&e.warnings).map(|e| e.message.clone()));
        }
    }
    Ok(())
}
