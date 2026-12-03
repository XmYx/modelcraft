//! The spline IK and IK option operations of the `rig` command: `add_spline_ik` lays a joint
//! chain along a spline ([`ConstraintKind::SplineIk`]); `set_ik` changes stretching, joint
//! limits, and a spline IK's start, stretch and twist.

use glam::Vec3;
use modelcraft_scene::constraint::{ConstraintKind, JointLimit};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

/// Bounds on one joint's turns, in degrees about its X, Y and Z axes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitSpec {
    pub joint: ObjectId,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

fn need_joint(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        None => Err(SceneError::NoObject(id).into()),
        Some(ObjectKind::Joint { .. }) => Ok(()),
        Some(_) => invalid("the chain's end must be a joint"),
    }
}

fn need_spline(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        None => Err(SceneError::NoObject(id).into()),
        Some(ObjectKind::Spline { .. }) => Ok(()),
        Some(_) => invalid("spline IK follows a spline object"),
    }
}

fn finite(v: Option<f32>, what: &str) -> Result<(), EngineError> {
    match v {
        Some(x) if !x.is_finite() => invalid(format!("the {what} is a number")),
        _ => Ok(()),
    }
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    let id = match cmd {
        RigCommand::AddSplineIk { end, spline, bones, start, stretch, twist, name } => {
            need_joint(doc, *end)?;
            need_spline(doc, *spline)?;
            finite(Some(*start), "start")?;
            finite(Some(*twist), "twist")?;
            let chain = doc.scene.ik_chain(*end, *bones);
            if chain.len() < 2 {
                return invalid("the end joint needs a parent joint to turn");
            }
            let root = chain.first().copied().unwrap_or(*end);
            if doc.scene.subtree(root).contains(spline) {
                return invalid("the spline cannot be part of the chain it moves");
            }
            let kind = ConstraintKind::SplineIk {
                spline: *spline,
                bones: (chain.len() - 1) as u32,
                start: start.clamp(0.0, 1.0),
                stretch: *stretch,
                twist: twist.clamp(-3600.0, 3600.0),
            };
            let label = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Spline IK");
            let id = doc.scene.constraints.add(label, *end, kind)?;
            let _ = doc.scene.edit(*end)?;
            id
        }
        RigCommand::SetIk { id, stretch, start, twist, limit, clear_limit } => {
            finite(*start, "start")?;
            finite(*twist, "twist")?;
            if let Some(l) = limit {
                need_joint(doc, l.joint)?;
                if l.min.iter().chain(&l.max).any(|v| !v.is_finite()) {
                    return invalid("limits are numbers of degrees");
                }
            }
            let c = doc.scene.constraints.get(*id).cloned().ok_or_else(|| EngineError::Invalid(format!("no constraint {id}")))?;
            let mut kind = c.kind.clone();
            match &mut kind {
                ConstraintKind::Ik { stretch: s, limits, bones, .. } => {
                    if start.is_some() || twist.is_some() {
                        return invalid("start and twist belong to spline IK");
                    }
                    *s = stretch.unwrap_or(*s);
                    let chain = doc.scene.ik_chain(c.target, *bones);
                    if let Some(l) = limit {
                        if !chain.iter().take(chain.len().saturating_sub(1)).any(|j| *j == l.joint) {
                            return invalid("a limit belongs to a joint the IK turns");
                        }
                        limits.retain(|x| x.joint != l.joint);
                        limits.push(JointLimit { joint: l.joint, min: Vec3::from_array(l.min), max: Vec3::from_array(l.max) }.sanitized());
                    }
                    if let Some(j) = clear_limit {
                        limits.retain(|x| x.joint != *j);
                    }
                }
                ConstraintKind::SplineIk { stretch: s, start: st, twist: tw, .. } => {
                    if limit.is_some() || clear_limit.is_some() {
                        return invalid("joint limits belong to IK with a goal");
                    }
                    *s = stretch.unwrap_or(*s);
                    *st = start.map_or(*st, |v| v.clamp(0.0, 1.0));
                    *tw = twist.map_or(*tw, |v| v.clamp(-3600.0, 3600.0));
                }
                _ => return invalid(format!("constraint {id} is not IK")),
            }
            if let Some(slot) = doc.scene.constraints.get_mut(*id) {
                slot.kind = kind;
            }
            let _ = doc.scene.edit(c.target)?;
            *id
        }
        _ => return invalid("not an IK option"),
    };
    doc.scene.solve_constraints();
    out.warnings.extend(doc.scene.constraints.problems().iter().filter(|p| p.constraint == id).map(|p| p.message.clone()));
    Ok(())
}
