//! Tracing clones into splines: `{"cmd":"trace_clones","cloner":5,"mode":"paths","start":0,"end":48}`.
//!
//! - **paths** steps the timeline from `start` to `end` (every `step` frames) and makes one spline
//!   per clone through where that clone was at each frame, all in a new group. The current frame
//!   is put back afterwards.
//! - **connect** makes one spline through every clone at the current frame, in their order
//!   (`closed` joins the last to the first).
//!
//! The splines are in world space at the top level, so they stay where the clones were when the
//! generator moves on. Bounded before any work: at most [`MAX_FRAMES`] frames, [`MAX_PATHS`]
//! clones traced (the rest are left out with a warning) and [`MAX_POINTS`] points in all. One
//! command, so one undo step.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_scene::splines::SplineSource;
use modelcraft_scene::{ObjectId, ObjectKind};
use modelcraft_spline::{Segment, Spline, Tessellation};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError};

/// Most frames one trace steps through.
pub const MAX_FRAMES: usize = 2_000;
/// Most clones one trace follows.
pub const MAX_PATHS: usize = 256;
/// Most points in all the splines of one trace.
pub const MAX_POINTS: usize = 400_000;

/// What a trace makes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TraceMode {
    /// One spline per clone through its places from `start` to `end`, every `step` frames.
    Paths {
        start: f64,
        end: f64,
        #[serde(default = "one")]
        step: f64,
    },
    /// One spline through every clone now.
    Connect {
        #[serde(default)]
        closed: bool,
    },
}

fn one() -> f64 {
    1.0
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

/// Where every clone of `cloner` is now, in world space.
fn clone_points(doc: &mut Document, cloner: ObjectId) -> Vec<Vec3> {
    let world = doc.scene.world_matrix(cloner);
    let e = doc.eval.evaluate(&doc.scene, cloner);
    e.instances.map_or(Vec::new(), |i| i.clones.instances.iter().map(|c| world.transform_point3(c.matrix.w_axis.truncate())).collect())
}

/// The frames a paths trace visits, or why it cannot.
pub fn frames(start: f64, end: f64, step: f64) -> Result<Vec<f64>, String> {
    if !(start.is_finite() && end.is_finite() && step.is_finite()) || step <= 0.0 {
        return Err("the start, end and step must be numbers, with a step above 0".into());
    }
    if end < start {
        return Err("the end comes before the start".into());
    }
    let count = ((end - start) / step).floor() + 1.0;
    if count > MAX_FRAMES as f64 {
        return Err(format!("that is {count} frames; a trace steps through at most {MAX_FRAMES}"));
    }
    Ok((0..count as usize).map(|i| start + i as f64 * step).collect())
}

fn spline(points: &[Vec3], closed: bool) -> SplineSource {
    SplineSource::Curve { spline: Arc::new(Spline::single(Segment::polyline(points, closed))) }
}

pub fn apply(doc: &mut Document, cloner: ObjectId, mode: &TraceMode, out: &mut Outcome) -> Result<(), EngineError> {
    let name = match doc.scene.get(cloner) {
        Some(o) if matches!(o.kind, ObjectKind::Cloner { .. }) => o.name.clone(),
        _ => return invalid("trace a clone generator"),
    };
    let tess = Tessellation::default();
    match *mode {
        TraceMode::Connect { closed } => {
            let pts = clone_points(doc, cloner);
            if pts.len() < 2 {
                return invalid("there are fewer than two clones to connect");
            }
            if pts.len() > MAX_POINTS.min(modelcraft_spline::MAX_KNOTS) {
                return invalid("too many clones to connect");
            }
            let label = doc.scene.unique_name(&format!("{name} connected"));
            out.created.push(doc.scene.add(label, ObjectKind::Spline { source: spline(&pts, closed), tess }, None)?);
        }
        TraceMode::Paths { start, end, step } => {
            let frames = frames(start, end, step).map_err(EngineError::Invalid)?;
            let clones = clone_points(doc, cloner).len();
            if clones == 0 {
                return invalid("the clone generator has no clones to trace");
            }
            let traced = clones.min(MAX_PATHS);
            if traced.saturating_mul(frames.len()) > MAX_POINTS {
                return invalid(format!("{traced} clones over {} frames is more than {MAX_POINTS} points: trace fewer frames", frames.len()));
            }
            if traced < clones {
                out.warnings.push(format!("traced the first {MAX_PATHS} of {clones} clones"));
            }
            let now = doc.scene.anim.frame;
            let mut paths: Vec<Vec<Vec3>> = vec![Vec::with_capacity(frames.len()); traced];
            for f in &frames {
                doc.scene.set_frame(*f);
                let pts = clone_points(doc, cloner);
                // A clone that is not there at this frame (the count changed) gets no point.
                for (path, p) in paths.iter_mut().zip(pts.iter()) {
                    path.push(*p);
                }
            }
            doc.scene.set_frame(now);
            let label = doc.scene.unique_name(&format!("{name} paths"));
            let group = doc.scene.add(label, ObjectKind::Group, None)?;
            out.created.push(group);
            for (i, path) in paths.iter().enumerate() {
                if path.len() < 2 {
                    continue;
                }
                let label = doc.scene.unique_name(&format!("Path {i}"));
                doc.scene.add(label, ObjectKind::Spline { source: spline(path, false), tess }, Some(group))?;
            }
        }
    }
    Ok(())
}
