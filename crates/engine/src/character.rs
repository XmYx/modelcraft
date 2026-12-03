//! Rig controls and character sets: the `add_control`, `add_character_set`,
//! `remove_character_set` and `key_character_set` operations of the `rig` command.
//!
//! A control is a curve shape (a circle, a square or a star) that an animator grabs and keys
//! instead of the joint: it is placed at the joint, facing along its bone, and the joint follows
//! it through a constraint that keeps the joint where it is now (a rotation constraint, or an
//! as-child constraint for a joint that also moves). A character set names attributes of
//! several objects that are keyed together ([`modelcraft_scene::character`]).

use glam::{Quat, Vec3};
use modelcraft_scene::character::{CharacterSet, MAX_CHARACTER_SETS, MAX_MEMBERS, MAX_NAME, MAX_PATHS, Member};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, SplineSource, Transform};
use modelcraft_spline::{Plane, SplinePrimitive};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

/// Largest size of a control shape.
const MAX_SIZE: f32 = 1e4;

fn need_joint(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Joint { .. }) => Ok(()),
        Some(_) => invalid("a control drives a joint"),
        None => Err(SceneError::NoObject(id).into()),
    }
}

/// The shape of a control: a circle, square or star of `size` across, lying in the plane at a
/// right angle to the joint's Y axis (the bone, once joints are oriented).
pub fn control_shape(shape: &str, size: f32) -> Result<SplinePrimitive, EngineError> {
    let r = size * 0.5;
    Ok(match shape {
        "circle" => SplinePrimitive::Circle { radius_x: r, radius_y: r, plane: Plane::Zx },
        "square" => SplinePrimitive::Rectangle { width: size, height: size, corner: 0.0, plane: Plane::Zx },
        "star" => SplinePrimitive::Star { points: 6, inner: r * 0.55, outer: r, plane: Plane::Zx },
        other => return invalid(format!("no control shape {other:?}: circle, square or star")),
    })
}

/// The attributes a set keys on an object by default: its transform channels.
fn default_paths() -> Vec<String> {
    modelcraft_scene::anim::TRANSFORM_PATHS.iter().map(|p| p.to_string()).collect()
}

fn clean_name(name: &str) -> String {
    name.trim().chars().take(MAX_NAME).collect()
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::AddControl { joint, shape, size, mode, name } => {
            need_joint(doc, *joint)?;
            let world = doc.scene.world_matrix(*joint);
            let (_, rotation, at) = world.to_scale_rotation_translation();
            // A size from the joint's bones: half of its longest one, or one unit.
            let size = match size {
                Some(s) if !s.is_finite() || *s <= 0.0 => return invalid("a control's size is a number above 0"),
                Some(s) => s.min(MAX_SIZE),
                None => {
                    let longest = doc.scene.bones_of(*joint).into_iter().map(|(a, b)| a.distance(b)).fold(0.0f32, f32::max);
                    if longest > 1e-4 { longest * 0.5 } else { 1.0 }
                }
            };
            let primitive = control_shape(shape, size)?;
            let as_child = match mode.as_str() {
                "rotate" => false,
                "parent" => true,
                other => return invalid(format!("no control mode {other:?}: rotate or parent")),
            };
            let joint_name = doc.scene.get(*joint).map(|o| o.name.clone()).unwrap_or_default();
            let base = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| format!("{joint_name} control"));
            let label = doc.scene.unique_name(&base);
            let id = doc.scene.add(label, ObjectKind::Spline { source: SplineSource::Primitive { primitive }, tess: Default::default() }, None)?;
            let rotation = if rotation.is_finite() { rotation.normalize() } else { Quat::IDENTITY };
            let at = if at.is_finite() { at } else { Vec3::ZERO };
            doc.scene.edit(id)?.transform = Transform { translation: at, rotation, scale: Vec3::ONE };
            out.created.push(id);
            let add = RigCommand::AddConstraint {
                kind: if as_child { "parent" } else { "orient" }.into(),
                target: *joint,
                sources: vec![id],
                weights: vec![],
                maintain_offset: true,
                aim: "y".into(),
                up: "z".into(),
                up_object: None,
                name: Some(format!("{joint_name} follows its control")),
            };
            crate::constraints::apply(doc, &add, out)?;
        }
        RigCommand::AddCharacterSet { name, objects, paths } => {
            let label = clean_name(name);
            if label.is_empty() {
                return invalid("a character set needs a name");
            }
            if doc.scene.character_sets.len() >= MAX_CHARACTER_SETS {
                return invalid(format!("a scene holds at most {MAX_CHARACTER_SETS} character sets"));
            }
            if doc.scene.character_sets.iter().any(|s| s.name == label) {
                return invalid(format!("there is already a character set {label:?}"));
            }
            let paths: Vec<String> = if paths.is_empty() { default_paths() } else { paths.iter().take(MAX_PATHS).cloned().collect() };
            let mut members: Vec<Member> = Vec::new();
            for o in objects.iter().take(MAX_MEMBERS) {
                if doc.scene.get(*o).is_none() {
                    return Err(SceneError::NoObject(*o).into());
                }
                if members.iter().any(|m| m.object == *o) {
                    continue;
                }
                // Only the attributes the object has.
                let own: Vec<String> = paths.iter().filter(|p| doc.scene.attr(*o, p).is_some()).cloned().collect();
                if !own.is_empty() {
                    members.push(Member { object: *o, paths: own });
                }
            }
            if members.is_empty() {
                return invalid("none of the objects has those attributes");
            }
            let mut set = CharacterSet { name: label, members };
            set.repair(|_| true);
            out.warnings.push(format!("{} attributes of {} objects", set.attribute_count(), set.members.len()));
            doc.scene.character_sets.push(set);
        }
        RigCommand::RemoveCharacterSet { index } => {
            if *index >= doc.scene.character_sets.len() {
                return invalid(format!("no character set {index}"));
            }
            doc.scene.character_sets.remove(*index);
        }
        RigCommand::KeyCharacterSet { index, frame } => {
            let set = doc.scene.character_sets.get(*index).cloned().ok_or_else(|| EngineError::Invalid(format!("no character set {index}")))?;
            let at = frame.unwrap_or(doc.scene.anim.frame);
            if !at.is_finite() {
                return invalid("a key needs a finite frame");
            }
            let mut keyed = 0usize;
            for m in &set.members {
                for p in &m.paths {
                    // An attribute an object lost since stays out without failing the rest.
                    if doc.scene.attr(m.object, p).is_some() {
                        doc.scene.set_key(m.object, p, at, None)?;
                        keyed += 1;
                    }
                }
            }
            if keyed == 0 {
                return invalid("the set has nothing left to key");
            }
            let now = doc.scene.anim.frame;
            doc.scene.set_frame(now);
            out.warnings.push(format!("{keyed} keys set"));
        }
        _ => return invalid("not a control or character-set operation"),
    }
    Ok(())
}
