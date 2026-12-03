//! Facial rigging tools: the `add_face_rig` and `add_shape_sliders` operations of the `rig`
//! command.
//!
//! - **Face rig**: under a head joint, a jaw joint with a control, and two eye joints that aim
//!   at one eyes target in front of the face (with a target for each eye inside it, so the eyes
//!   can converge or look apart), plus a character set of the controls. The rig faces +Z with
//!   +Y up and the character's left on +X, like the rig templates.
//! - **Shape sliders**: for each blend shape of a mesh, a slider beside the mesh: a frame and a
//!   knob inside it whose height (0 at the bottom of the frame, 1 at the top) drives the shape's
//!   weight through a driven key, so faces are animated by moving knobs. A character set keys
//!   all the knobs at once.

use glam::{Quat, Vec3};
use modelcraft_scene::point_deform::PointDeformer;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, SplineSource, Transform};
use modelcraft_spline::{Plane, SplinePrimitive};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

/// Most sliders one command makes.
pub const MAX_SLIDERS: usize = 128;

fn need_joint(doc: &Document, id: ObjectId) -> Result<(), EngineError> {
    match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Joint { .. }) => Ok(()),
        Some(_) => invalid("a face rig goes under the head joint"),
        None => Err(SceneError::NoObject(id).into()),
    }
}

fn joint(doc: &mut Document, name: &str, parent: ObjectId, world: Vec3) -> Result<ObjectId, EngineError> {
    let label = doc.scene.unique_name(name);
    let id = doc.scene.add(label, ObjectKind::Joint { radius: modelcraft_scene::rig::JOINT_RADIUS * 0.5 }, Some(parent))?;
    let local = doc.scene.world_matrix(parent).inverse().transform_point3(world);
    if !local.is_finite() {
        return invalid("the head joint has no size");
    }
    doc.scene.edit(id)?.transform.translation = local;
    Ok(id)
}

fn shape(doc: &mut Document, name: &str, primitive: SplinePrimitive, parent: Option<ObjectId>, at: Vec3) -> Result<ObjectId, EngineError> {
    let label = doc.scene.unique_name(name);
    let id = doc.scene.add(label, ObjectKind::Spline { source: SplineSource::Primitive { primitive }, tess: Default::default() }, parent)?;
    doc.scene.edit(id)?.transform = Transform { translation: at, rotation: Quat::IDENTITY, scale: Vec3::ONE };
    Ok(id)
}

fn aim_at(doc: &mut Document, target: ObjectId, source: ObjectId, name: String) -> Result<(), EngineError> {
    let cmd = RigCommand::AddConstraint {
        kind: "aim".into(),
        target,
        sources: vec![source],
        weights: vec![],
        maintain_offset: true,
        aim: "z".into(),
        up: "y".into(),
        up_object: None,
        name: Some(name),
    };
    crate::constraints::apply(doc, &cmd, &mut Outcome::default())
}

/// A character-set name not taken yet: `base`, else `base 2`, `base 3`…
fn unique_set_name(doc: &Document, base: &str) -> String {
    let taken = |n: &str| doc.scene.character_sets.iter().any(|s| s.name == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..=modelcraft_scene::character::MAX_CHARACTER_SETS + 1).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

fn size_or(size: &Option<f32>, fallback: f32, what: &str) -> Result<f32, EngineError> {
    match size {
        Some(v) if !v.is_finite() || *v <= 0.0 || *v > 1e4 => invalid(format!("a {what}'s size is a number above 0")),
        Some(v) => Ok(*v),
        None => Ok(fallback),
    }
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::AddFaceRig { head, size } => {
            need_joint(doc, *head)?;
            let longest = doc.scene.bones_of(*head).into_iter().map(|(a, b)| a.distance(b)).fold(0.0f32, f32::max);
            let s = size_or(size, if longest > 1e-4 { longest } else { 0.25 }, "face")?;
            let h = doc.scene.world_matrix(*head).transform_point3(Vec3::ZERO);
            let at = |x: f32, y: f32, z: f32| h + Vec3::new(x, y, z) * s;
            let jaw = joint(doc, "Jaw", *head, at(0.0, -0.15, 0.1))?;
            let jaw_end = joint(doc, "JawEnd", jaw, at(0.0, -0.35, 0.55))?;
            out.created.extend([jaw, jaw_end]);
            // The eyes, and what they look at.
            let frame = SplinePrimitive::Rectangle { width: 0.7 * s, height: 0.3 * s, corner: 0.1 * s, plane: Plane::Xy };
            let target = shape(doc, "Eyes target", frame, None, at(0.0, 0.35, 2.5))?;
            out.created.push(target);
            let mut handles = vec![target];
            for (side, x) in [("L", 0.18f32), ("R", -0.18)] {
                let eye = joint(doc, &format!("Eye_{side}"), *head, at(x, 0.35, 0.45))?;
                let end = joint(doc, &format!("EyeEnd_{side}"), eye, at(x, 0.35, 0.55))?;
                let ring = SplinePrimitive::Circle { radius_x: 0.08 * s, radius_y: 0.08 * s, plane: Plane::Xy };
                let look = shape(doc, &format!("Eye_{side} target"), ring, Some(target), Vec3::new(x * s, 0.0, 0.0))?;
                aim_at(doc, eye, look, format!("Eye_{side} looks at its target"))?;
                out.created.extend([eye, end, look]);
                handles.push(look);
            }
            // A control for the jaw.
            let mut made = Outcome::default();
            let ctl = RigCommand::AddControl { joint: jaw, shape: "square".into(), size: Some(0.35 * s), mode: "rotate".into(), name: None };
            crate::character::apply(doc, &ctl, &mut made)?;
            handles.extend(made.created.iter().copied());
            out.created.extend(made.created);
            let set = RigCommand::AddCharacterSet { name: unique_set_name(doc, "Face"), objects: handles, paths: Vec::new() };
            crate::character::apply(doc, &set, &mut Outcome::default())?;
            doc.scene.solve_constraints();
            out.warnings.push("jaw, two eyes aiming at a target, and their controls".into());
        }
        RigCommand::AddShapeSliders { mesh, size } => {
            let o = doc.scene.get(*mesh).ok_or(SceneError::NoObject(*mesh))?;
            if !matches!(o.kind, ObjectKind::Mesh { .. }) {
                return invalid(format!("object {} is not a mesh", mesh.0));
            }
            let mesh_name = o.name.clone();
            let found = doc.scene.objects().iter().filter(|c| c.parent == Some(*mesh)).find_map(|c| match &c.kind {
                ObjectKind::PointDeformer { deformer: PointDeformer::BlendShapes { targets } } => {
                    Some((c.id, targets.iter().map(|t| t.name.clone()).collect::<Vec<_>>()))
                }
                _ => None,
            });
            let Some((shapes, targets)) = found.filter(|(_, t)| !t.is_empty()) else { return invalid("the mesh has no blend shapes to make sliders for") };
            // Beside the mesh's evaluated box, one column per slider.
            let m = doc.eval.evaluate(&doc.scene, *mesh).mesh;
            let world = doc.scene.world_matrix(*mesh);
            let (lo, hi) =
                m.positions().iter().map(|p| world.transform_point3(*p)).fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(p), b.max(p)));
            let (lo, hi) = if lo.cmple(hi).all() && lo.is_finite() && hi.is_finite() { (lo, hi) } else { (Vec3::ZERO, Vec3::ZERO) };
            let s = size_or(size, ((hi - lo).y * 0.25).clamp(0.05, 100.0), "slider")?;
            let mut knobs = Vec::new();
            for (i, name) in targets.iter().take(MAX_SLIDERS).enumerate() {
                // The frame spans the knob's heights −s/2 (weight 0) to +s/2 (weight 1).
                let base = Vec3::new(hi.x + s * (0.6 + i as f32 * 0.4), lo.y + s * 0.5, (lo.z + hi.z) * 0.5);
                let rect = SplinePrimitive::Rectangle { width: 0.2 * s, height: s, corner: 0.0, plane: Plane::Xy };
                let frame = shape(doc, &format!("{name} slider"), rect, None, base)?;
                let dot = SplinePrimitive::Circle { radius_x: 0.08 * s, radius_y: 0.08 * s, plane: Plane::Xy };
                let knob = shape(doc, &format!("{name} knob"), dot, Some(frame), Vec3::new(0.0, -0.5 * s, 0.0))?;
                let path = format!("target.{i}.weight");
                for (height, weight) in [(-0.5 * s, 0.0), (0.5 * s, 1.0)] {
                    let key = RigCommand::SetDrivenKey {
                        driver: knob,
                        driver_path: "translate.y".into(),
                        target: shapes,
                        path: path.clone(),
                        driver_value: Some(f64::from(height)),
                        value: Some(weight),
                    };
                    crate::constraints::apply(doc, &key, &mut Outcome::default())?;
                }
                out.created.extend([frame, knob]);
                knobs.push(knob);
            }
            let n = knobs.len();
            let set =
                RigCommand::AddCharacterSet { name: unique_set_name(doc, &format!("{mesh_name} shapes")), objects: knobs, paths: vec!["translate.y".into()] };
            crate::character::apply(doc, &set, &mut Outcome::default())?;
            doc.scene.solve_constraints();
            out.warnings.push(format!("{n} sliders"));
        }
        _ => return invalid("not a face operation"),
    }
    Ok(())
}
