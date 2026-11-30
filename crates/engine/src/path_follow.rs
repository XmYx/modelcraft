//! Following a spline: the `follow_spline` and `set_path` operations of the `rig` command, which
//! make and change path constraints ([`modelcraft_scene::constraint::ConstraintKind::Path`]).

use glam::Vec3;
use modelcraft_anim::Interp;
use modelcraft_scene::constraint::{ConstraintKind, position_path};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, axis_index, invalid};

fn need_spline(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        None => Err(SceneError::NoObject(id).into()),
        Some(ObjectKind::Spline { .. }) => Ok(()),
        Some(_) => invalid("the object to follow must be a spline"),
    }
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::FollowSpline { target, spline, position, follow, aim, up, loops, animate, start, end, name } => {
            if doc.scene.get(*target).is_none() {
                return Err(SceneError::NoObject(*target).into());
            }
            need_spline(doc, *spline)?;
            if target == spline || doc.scene.subtree(*target).contains(spline) {
                return invalid("an object cannot follow a spline it carries");
            }
            let (aim, up) = (axis_index(aim)?, axis_index(up)?);
            if aim == up {
                return invalid("the aim and up axes must differ");
            }
            if !position.is_finite() {
                return invalid("the position is a number");
            }
            let range = if *animate {
                let time = doc.scene.anim.time;
                let (a, b) = (start.unwrap_or(time.start), end.unwrap_or(time.end));
                if !a.is_finite() || !b.is_finite() || b <= a {
                    return invalid("animating along the spline needs start < end");
                }
                Some((a, b))
            } else {
                None
            };
            let kind =
                ConstraintKind::Path { spline: *spline, position: *position, follow: *follow, aim: aim as u8, up: up as u8, up_vector: Vec3::Y, loops: *loops };
            let label = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| "Follow spline".to_string());
            let id = doc.scene.constraints.add(&label, *target, kind)?;
            let _ = doc.scene.edit(*target)?;
            if let Some((a, b)) = range {
                let path = position_path(id);
                doc.scene.set_key(*target, &path, a, Some(0.0))?;
                doc.scene.set_key(*target, &path, b, Some(1.0))?;
                let curve = doc.scene.anim.curve_mut(*target, &path)?;
                for k in &mut curve.keys {
                    k.interp = Interp::Linear;
                }
                curve.retangent();
                let now = doc.scene.anim.frame;
                doc.scene.set_frame(now);
            }
            doc.scene.solve_constraints();
            out.warnings.extend(doc.scene.constraints.problems().iter().filter(|p| p.constraint == id).map(|p| p.message.clone()));
        }
        RigCommand::SetPath { id, follow, loops, aim, up, spline } => {
            if let Some(s) = spline {
                need_spline(doc, *s)?;
            }
            let aim = aim.as_deref().map(axis_index).transpose()?;
            let up = up.as_deref().map(axis_index).transpose()?;
            let target = doc.scene.constraints.get(*id).map(|c| c.target).ok_or_else(|| EngineError::Invalid(format!("no constraint {id}")))?;
            if spline.is_some_and(|s| s == target || doc.scene.subtree(target).contains(&s)) {
                return invalid("an object cannot follow a spline it carries");
            }
            let Some(c) = doc.scene.constraints.get_mut(*id) else { return invalid(format!("no constraint {id}")) };
            let ConstraintKind::Path { spline: s, follow: f, loops: l, aim: a, up: u, .. } = &mut c.kind else {
                return invalid(format!("constraint {id} does not follow a spline"));
            };
            let (na, nu) = (aim.map_or(*a, |x| x as u8), up.map_or(*u, |x| x as u8));
            if na == nu {
                return invalid("the aim and up axes must differ");
            }
            (*a, *u) = (na, nu);
            *f = follow.unwrap_or(*f);
            *l = loops.unwrap_or(*l);
            *s = spline.unwrap_or(*s);
            let _ = doc.scene.edit(target)?;
            doc.scene.solve_constraints();
            out.warnings.extend(doc.scene.constraints.problems().iter().filter(|p| p.constraint == *id).map(|p| p.message.clone()));
        }
        _ => return invalid("not a path operation"),
    }
    Ok(())
}

/// The path constraint on `target`, if it has one.
pub fn path_of(doc: &Document, target: ObjectId) -> Option<u32> {
    doc.scene.constraints.of(target).find(|c| matches!(c.kind, ConstraintKind::Path { .. })).map(|c| c.id)
}
