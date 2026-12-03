//! Corrective shapes: the `posed_copy`, `add_corrective` and `set_corrective` operations of the
//! `rig` command.
//!
//! A corrective shape fixes how a skinned mesh looks in one pose (an elbow that collapses when
//! bent, say). Copy Posed Mesh makes a plain mesh with the skinned mesh's current, deformed
//! points, ready to sculpt. Add Corrective Shape takes that sculpted copy and turns the
//! difference into a blend-shape target of the skinned mesh, driven by a joint's pose.
//!
//! Blend shapes run before the skin, so the difference, seen after skinning, is carried back
//! through the skin: each point's offset is multiplied by the inverse of its blended skin
//! matrix (the weighted sum of its joints' matrices, the linear-blend form), so that once
//! skinned again in this pose it lands where it was sculpted. Deformers between the blend shapes
//! and the skin (a lattice, a bend) are not undone; with dual-quaternion skinning the linear form
//! is an approximation that is exact for rigid parts.

use std::sync::Arc;

use glam::{Mat3, Mat4};
use modelcraft_scene::point_deform::{Frame, MAX_NAME, MAX_TARGETS, PointDeformer, PoseDriver, Target};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

/// Offsets smaller than this are not stored.
const TOLERANCE: f32 = 1e-6;

fn need_mesh(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Mesh { .. }) => Ok(()),
        Some(_) => invalid(format!("object {} is not a mesh", id.0)),
        None => Err(SceneError::NoObject(id).into()),
    }
}

fn need_joint(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Joint { .. }) => Ok(()),
        Some(_) => invalid("a corrective shape is driven by a joint"),
        None => Err(SceneError::NoObject(id).into()),
    }
}

/// The blend-shape deformer of a mesh: its first such child.
fn shapes_of(doc: &Document, mesh: ObjectId) -> Option<ObjectId> {
    doc.scene
        .objects()
        .iter()
        .find(|o| o.parent == Some(mesh) && matches!(o.kind, ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { .. } }))
        .map(|o| o.id)
}

fn targets_mut(doc: &mut Document, mesh: ObjectId) -> Result<&mut Vec<Target>, EngineError> {
    let id = shapes_of(doc, mesh).ok_or_else(|| EngineError::Invalid(format!("object {} has no blend shapes", mesh.0)))?;
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets } } => Ok(targets),
        _ => invalid("not a blend-shape deformer"),
    }
}

/// Per point, the inverse of its blended skin matrix (identity where there is no skin or the
/// blend cannot be inverted). Uses the first skin of the mesh.
fn unskin(doc: &Document, mesh: ObjectId, points: usize) -> Vec<Mat3> {
    let Some((_, skin)) = doc.scene.skins_of(mesh).into_iter().next() else { return vec![Mat3::IDENTITY; points] };
    if skin.weights.points() != points {
        return vec![Mat3::IDENTITY; points];
    }
    let to_mesh = doc.scene.world_matrix(mesh).inverse();
    let matrices: Vec<Mat3> = skin
        .joints
        .iter()
        .zip(&skin.inverse_bind)
        .map(|(j, ib)| if doc.scene.get(*j).is_some() { to_mesh * doc.scene.world_matrix(*j) * *ib } else { Mat4::IDENTITY })
        .map(|m| if m.is_finite() { Mat3::from_mat4(m) } else { Mat3::IDENTITY })
        .collect();
    (0..points)
        .map(|v| {
            let mut sum = Mat3::ZERO;
            let mut total = 0.0;
            for (j, w) in skin.weights.of(v) {
                if let Some(m) = matrices.get(j as usize) {
                    sum += *m * w;
                    total += w;
                }
            }
            if total <= 1e-6 {
                return Mat3::IDENTITY;
            }
            let inv = sum.inverse();
            if sum.determinant().abs() > 1e-9 && inv.is_finite() { inv } else { Mat3::IDENTITY }
        })
        .collect()
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::PosedCopy { mesh, name } => {
            need_mesh(doc, *mesh)?;
            let posed = doc.eval.evaluate(&doc.scene, *mesh).mesh;
            if posed.face_count() == 0 {
                return invalid("the mesh has nothing to copy");
            }
            let o = doc.scene.get(*mesh).ok_or(SceneError::NoObject(*mesh))?;
            let (parent, transform, pivot) = (o.parent, o.transform, o.pivot);
            let base = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| format!("{} corrective", o.name));
            let label = doc.scene.unique_name(&base);
            let id = doc.scene.add(label, ObjectKind::Mesh { source: Source::Mesh { mesh: posed }, steps: Vec::new() }, parent)?;
            let copy = doc.scene.edit(id)?;
            copy.transform = transform;
            copy.pivot = pivot;
            out.created.push(id);
        }
        RigCommand::AddCorrective { mesh, from, joint, cone, name } => {
            need_mesh(doc, *mesh)?;
            need_joint(doc, *joint)?;
            if mesh == from {
                return invalid("a corrective shape comes from another mesh with the same points");
            }
            need_mesh(doc, *from)?;
            if !cone.is_finite() {
                return invalid("the cone is a number of degrees");
            }
            let posed = doc.eval.evaluate(&doc.scene, *mesh).mesh.positions().to_vec();
            let wanted = doc.eval.evaluate(&doc.scene, *from).mesh.positions().to_vec();
            if posed.len() != wanted.len() {
                return invalid(format!("the shape has {} points but the mesh has {}: a corrective needs the same points", wanted.len(), posed.len()));
            }
            // The sculpted copy's points in the skinned mesh's space.
            let to_mesh = doc.scene.world_matrix(*mesh).inverse() * doc.scene.world_matrix(*from);
            if !to_mesh.is_finite() {
                return invalid("the mesh has no size");
            }
            let back = unskin(doc, *mesh, posed.len());
            let mut indices = Vec::new();
            let mut deltas = Vec::new();
            for (i, ((p, w), m)) in posed.iter().zip(&wanted).zip(&back).enumerate() {
                let d = *m * (to_mesh.transform_point3(*w) - *p);
                if d.is_finite() && d.length() > TOLERANCE {
                    indices.push(i as u32);
                    deltas.push(d);
                }
            }
            if indices.is_empty() {
                return invalid("the shape is the same as the posed mesh: sculpt the copy first");
            }
            let moved = indices.len();
            let pose = doc.scene.get(*joint).map(|o| o.transform.rotation).unwrap_or_default();
            let driver = PoseDriver { joint: *joint, pose, cone: *cone }.sanitized();
            if shapes_of(doc, *mesh).is_none() {
                // Shapes belong before skins and lattices: first in the stack.
                let id = doc.scene.add(
                    doc.scene.unique_name("Blend shapes"),
                    ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets: Vec::new() } },
                    Some(*mesh),
                )?;
                doc.scene.move_in_stack(id, i32::MIN)?;
                out.created.push(id);
            }
            let joint_name = doc.scene.get(*joint).map(|o| o.name.clone()).unwrap_or_default();
            let fallback = format!("{joint_name} corrective");
            let label: String = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&fallback).chars().take(MAX_NAME).collect();
            let targets = targets_mut(doc, *mesh)?;
            if targets.len() >= MAX_TARGETS {
                return invalid(format!("a mesh holds at most {MAX_TARGETS} blend shapes"));
            }
            let frame = Frame { at: 1.0, indices: Arc::new(indices), deltas: Arc::new(deltas) };
            targets.push(Target { name: label, weight: 0.0, frames: vec![frame], driver: Some(driver) });
            out.warnings.push(format!("{moved} points move in the corrective shape"));
        }
        RigCommand::SetCorrective { mesh, target, cone, pose_now, clear } => {
            need_mesh(doc, *mesh)?;
            if cone.is_some_and(|c| !c.is_finite()) {
                return invalid("the cone is a number of degrees");
            }
            let current = |doc: &Document, j: ObjectId| doc.scene.get(j).map(|o| o.transform.rotation);
            let joint = {
                let targets = targets_mut(doc, *mesh)?;
                let t = targets.get(*target).ok_or_else(|| EngineError::Invalid(format!("no blend shape {target}")))?;
                t.driver.map(|d| d.joint).ok_or_else(|| EngineError::Invalid(format!("blend shape {target} is not driven by a pose")))?
            };
            let rotation = current(doc, joint);
            let targets = targets_mut(doc, *mesh)?;
            let Some(t) = targets.get_mut(*target) else { return invalid(format!("no blend shape {target}")) };
            if *clear {
                t.driver = None;
                t.weight = 0.0;
            } else if let Some(d) = t.driver.as_mut() {
                if let Some(c) = cone {
                    d.cone = *c;
                }
                if *pose_now {
                    d.pose = rotation.ok_or_else(|| EngineError::Invalid("the driving joint is gone".into()))?;
                }
                *d = d.sanitized();
            }
        }
        _ => return invalid("not a corrective operation"),
    }
    Ok(())
}
