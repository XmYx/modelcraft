//! Muscles: the `add_muscle` and `set_muscle` operations of the `rig` command
//! ([`modelcraft_scene::muscle`]).

use modelcraft_scene::muscle::Muscle;
use modelcraft_scene::point_deform::PointDeformer;
use modelcraft_scene::{ObjectId, ObjectKind, SceneError};

use crate::command::Outcome;
use crate::document::{Document, EngineError};
use crate::rig::{RigCommand, invalid};

fn finite(v: Option<f32>, what: &str) -> Result<(), EngineError> {
    match v {
        Some(x) if !x.is_finite() => invalid(format!("the {what} is a number")),
        _ => Ok(()),
    }
}

fn distance(doc: &Document, a: ObjectId, b: ObjectId) -> f32 {
    let at = |id| doc.scene.world_matrix(id).transform_point3(glam::Vec3::ZERO);
    at(a).distance(at(b))
}

pub fn apply(doc: &mut Document, cmd: &RigCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        RigCommand::AddMuscle { mesh, origin, insertion, radius, bulge, slide, name } => {
            match doc.scene.get(*mesh).map(|o| &o.kind) {
                Some(ObjectKind::Mesh { .. }) => {}
                Some(_) => return invalid(format!("object {} is not a mesh", mesh.0)),
                None => return Err(SceneError::NoObject(*mesh).into()),
            }
            for id in [origin, insertion] {
                if doc.scene.get(*id).is_none() {
                    return Err(SceneError::NoObject(*id).into());
                }
            }
            if origin == insertion || origin == mesh || insertion == mesh {
                return invalid("a muscle runs between two other objects");
            }
            finite(*radius, "radius")?;
            finite(Some(*bulge), "bulge")?;
            finite(Some(*slide), "slide")?;
            let len = distance(doc, *origin, *insertion);
            if !len.is_finite() || len <= 1e-5 {
                return invalid("the muscle's ends are in the same place");
            }
            let muscle =
                Muscle { origin: *origin, insertion: *insertion, radius: radius.unwrap_or(len * 0.15), rest_length: len, bulge: *bulge, slide: *slide }
                    .sanitized();
            let label = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Muscle").to_string();
            let id = doc.scene.add(doc.scene.unique_name(&label), ObjectKind::PointDeformer { deformer: PointDeformer::Muscle { muscle } }, Some(*mesh))?;
            out.created.push(id);
        }
        RigCommand::SetMuscle { id, radius, bulge, slide, rest_now } => {
            finite(*radius, "radius")?;
            finite(*bulge, "bulge")?;
            finite(*slide, "slide")?;
            let Some(ObjectKind::PointDeformer { deformer: PointDeformer::Muscle { muscle } }) = doc.scene.get(*id).map(|o| &o.kind) else {
                return invalid(format!("object {} is not a muscle", id.0));
            };
            let mut m = *muscle;
            if *rest_now {
                m.rest_length = distance(doc, m.origin, m.insertion);
            }
            m.radius = radius.unwrap_or(m.radius);
            m.bulge = bulge.unwrap_or(m.bulge);
            m.slide = slide.unwrap_or(m.slide);
            if let ObjectKind::PointDeformer { deformer: PointDeformer::Muscle { muscle } } = &mut doc.scene.edit(*id)?.kind {
                *muscle = m.sanitized();
            }
        }
        _ => return invalid("not a muscle operation"),
    }
    Ok(())
}
