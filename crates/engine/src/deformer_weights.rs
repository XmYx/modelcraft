//! Painted deformer weights: `{"cmd":"deformer_weights","id":7,"op":"paint","center":[0,1,0],"radius":0.5,"strength":0.25}`.
//!
//! A deformer's weight map says how much of its move each point of the mesh takes (0..1, by
//! point index). A deformer without one moves every point fully; the first edit starts from a
//! map of ones. Points are measured where the mesh is before its deformers (the output of its
//! build steps), so painting does not chase the deformed shape.
//!
//! - **paint** adds `strength` (negative takes away) within `radius` of `center`, most at the
//!   centre and nothing at the edge (a smooth falloff);
//! - **fill** sets every point to `value`; **set** sets the listed `points` to `value`;
//! - **invert** turns each weight `w` into `1 - w`; **smooth** averages each weight with its
//!   neighbours `passes` times; **clear** removes the map (full strength again).
//!
//! Each is one command, so one undo step. Bounded: a map holds at most [`MAX_POINTS`] weights,
//! the listed points of a `set` at most that many, and smoothing at most [`MAX_PASSES`] passes.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_scene::{ObjectId, ObjectKind};
use serde::{Deserialize, Serialize};

use crate::document::{Document, EngineError};

/// Most points one weight map holds.
pub const MAX_POINTS: usize = 8_000_000;
/// Most smoothing passes one command makes.
pub const MAX_PASSES: u32 = 50;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WeightsOp {
    Paint { center: [f32; 3], radius: f32, strength: f32 },
    Fill { value: f32 },
    Set { points: Vec<u32>, value: f32 },
    Invert,
    Smooth { passes: u32 },
    Clear,
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// Add `strength` within `radius` of `center` to the weights of `points` (a smooth falloff, most
/// at the centre).
pub fn paint(weights: &mut [f32], points: &[Vec3], center: Vec3, radius: f32, strength: f32) {
    let radius = if radius.is_finite() { radius.abs().clamp(1e-6, 1e6) } else { return };
    let strength = if strength.is_finite() { strength.clamp(-1.0, 1.0) } else { return };
    if !center.is_finite() {
        return;
    }
    for (w, p) in weights.iter_mut().zip(points) {
        let d = p.distance(center) / radius;
        if d < 1.0 {
            let t = 1.0 - d;
            let fall = t * t * (3.0 - 2.0 * t);
            *w = unit(*w + strength * fall);
        }
    }
}

pub fn apply(doc: &mut Document, id: ObjectId, op: &WeightsOp) -> Result<(), EngineError> {
    let mesh = match doc.scene.get(id) {
        Some(o) if matches!(o.kind, ObjectKind::Deformer { .. }) => o.parent,
        _ => return invalid("not a deformer"),
    };
    let Some(mesh) = mesh.filter(|m| matches!(doc.scene.get(*m).map(|o| &o.kind), Some(ObjectKind::Mesh { .. }))) else {
        return invalid("the deformer is not inside a mesh");
    };
    if matches!(op, WeightsOp::Clear) {
        if let ObjectKind::Deformer { weights, .. } = &mut doc.scene.edit(id)?.kind {
            *weights = None;
        }
        return Ok(());
    }
    // The mesh before its deformers: the points the weights belong to.
    let base = doc.eval.steps_output(&doc.scene, mesh, usize::MAX).mesh;
    let n = base.vertex_count();
    if n > MAX_POINTS {
        return invalid(format!("a weight map holds at most {MAX_POINTS} points"));
    }
    let current = match &doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Deformer { weights: Some(w), .. }) if w.len() == n => (**w).clone(),
        _ => vec![1.0; n],
    };
    let mut w = current;
    match op {
        WeightsOp::Paint { center, radius, strength } => paint(&mut w, base.positions(), Vec3::from_array(*center), *radius, *strength),
        WeightsOp::Fill { value } => w.iter_mut().for_each(|x| *x = unit(*value)),
        WeightsOp::Set { points, value } => {
            if points.len() > MAX_POINTS {
                return invalid("too many points");
            }
            for p in points {
                if let Some(x) = w.get_mut(*p as usize) {
                    *x = unit(*value);
                }
            }
        }
        WeightsOp::Invert => w.iter_mut().for_each(|x| *x = 1.0 - unit(*x)),
        WeightsOp::Smooth { passes } => {
            for _ in 0..(*passes).min(MAX_PASSES) {
                let before = w.clone();
                for (v, x) in w.iter_mut().enumerate() {
                    let (mut sum, mut count) = (before[v], 1.0f32);
                    for nb in base.vertex_neighbors(v as u32) {
                        if let Some(o) = before.get(nb as usize) {
                            sum += o;
                            count += 1.0;
                        }
                    }
                    *x = unit(sum / count);
                }
            }
        }
        WeightsOp::Clear => {}
    }
    if let ObjectKind::Deformer { weights, .. } = &mut doc.scene.edit(id)?.kind {
        *weights = Some(Arc::new(w));
    }
    Ok(())
}
