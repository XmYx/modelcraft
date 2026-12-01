//! Spline generators: objects that show a surface made from the splines inside them.
//!
//! - **Extrude** and **Revolve** use every spline inside (nested outlines make holes).
//! - **Loft** blends through the splines inside, in order.
//! - **Sweep** moves the first spline (the profile) along the second (the path).
//! - **NURBS Loft** is the exact surface through NURBS splines inside it, in order
//!   ([`modelcraft_nurbs::Surface::loft`]), meshed within a tolerance.
//!
//! The splines stay editable children; the generator re-evaluates whenever one of them changes
//! (its cache key covers its children), and it can itself be the input of an array, a symmetry
//! or another generator.

use std::sync::Arc;

use glam::Mat4;
use modelcraft_ops::spline_gen::{self, Axis, ExtrudeOptions, LoftOptions, RevolveOptions, SweepOptions};
use modelcraft_spline::Polyline;
use serde::{Deserialize, Serialize};

use crate::{Evaluated, Evaluator, ObjectId, ObjectKind, Scene, StepError};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SplineGen {
    Extrude(ExtrudeOptions),
    Revolve(RevolveOptions),
    Loft(LoftOptions),
    Sweep(SweepOptions),
    NurbsLoft(NurbsLoftOptions),
}

/// The generator kinds, in menu order.
pub const KINDS: &[&str] = &["extrude", "revolve", "loft", "sweep", "nurbs_loft"];

/// A NURBS loft: the degree across the sections (at most one less than their count) and how
/// closely the exact surface is meshed, in scene units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NurbsLoftOptions {
    #[serde(default = "three")]
    pub degree: u32,
    #[serde(default = "loft_tolerance")]
    pub tolerance: f32,
}

fn three() -> u32 {
    3
}

fn loft_tolerance() -> f32 {
    crate::nurbs_object::CURVE_TOLERANCE
}

impl Default for NurbsLoftOptions {
    fn default() -> Self {
        NurbsLoftOptions { degree: three(), tolerance: loft_tolerance() }
    }
}

impl NurbsLoftOptions {
    pub fn sanitized(&self) -> NurbsLoftOptions {
        let (lo, hi) = crate::nurbs_object::TOLERANCE_RANGE;
        NurbsLoftOptions {
            degree: self.degree.clamp(1, crate::nurbs_object::MAX_DEGREE as u32),
            tolerance: if self.tolerance.is_finite() { self.tolerance.abs().clamp(lo, hi) } else { loft_tolerance() },
        }
    }
}

impl SplineGen {
    /// The default generator of a kind; `None` for an unknown kind.
    pub fn default_of(kind: &str) -> Option<SplineGen> {
        Some(match kind {
            "extrude" => SplineGen::Extrude(ExtrudeOptions::default()),
            "revolve" => SplineGen::Revolve(RevolveOptions::default()),
            "loft" => SplineGen::Loft(LoftOptions::default()),
            "sweep" => SplineGen::Sweep(SweepOptions::default()),
            "nurbs_loft" => SplineGen::NurbsLoft(NurbsLoftOptions::default()),
            _ => return None,
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            SplineGen::Extrude(_) => "extrude",
            SplineGen::Revolve(_) => "revolve",
            SplineGen::Loft(_) => "loft",
            SplineGen::Sweep(_) => "sweep",
            SplineGen::NurbsLoft(_) => "nurbs_loft",
        }
    }

    pub fn sanitized(&self) -> SplineGen {
        match self {
            SplineGen::Extrude(o) => SplineGen::Extrude(o.sanitized()),
            SplineGen::Revolve(o) => SplineGen::Revolve(o.sanitized()),
            SplineGen::Loft(o) => SplineGen::Loft(o.sanitized()),
            SplineGen::Sweep(o) => SplineGen::Sweep(o.sanitized()),
            SplineGen::NurbsLoft(o) => SplineGen::NurbsLoft(o.sanitized()),
        }
    }
}

/// One spline child, tessellated and placed in the generator's space.
struct Input {
    name: String,
    lines: Vec<Polyline>,
}

fn place(lines: &[Polyline], m: Mat4) -> Vec<Polyline> {
    lines.iter().map(|l| Polyline { points: l.points.iter().map(|p| m.transform_point3(*p)).collect(), closed: l.closed }).collect()
}

impl Evaluator {
    /// The mesh a spline generator shows.
    pub(crate) fn spline_generate(&mut self, scene: &Scene, id: ObjectId, generator: &SplineGen) -> Evaluated {
        let mut errors: Vec<StepError> = Vec::new();
        let mut err = |message: String| errors.push(StepError { step: usize::MAX, message });
        let mut inputs: Vec<Input> = Vec::new();
        let children = scene.spline_children(id);
        if children.len() > modelcraft_ops::spline_gen::MAX_INPUTS {
            err(format!("{} splines inside it are too many; at most {} are used", children.len(), modelcraft_ops::spline_gen::MAX_INPUTS));
            return Evaluated { errors, ..Evaluated::default() };
        }
        // Count the points before copying any: a file can hold far more than a generator takes.
        let mut points = 0usize;
        for c in &children {
            if let Some(e) = self.spline(scene, *c) {
                points = points.saturating_add(e.point_count());
            }
        }
        if points > modelcraft_ops::spline_gen::MAX_INPUT_POINTS {
            err(format!("the splines inside it have {points} points; at most {} are used", modelcraft_ops::spline_gen::MAX_INPUT_POINTS));
            return Evaluated { errors, ..Evaluated::default() };
        }
        for c in children {
            let Some(o) = scene.get(c) else { continue };
            match self.spline(scene, c) {
                Some(e) if e.error.is_none() => inputs.push(Input { name: o.name.clone(), lines: place(&e.lines, o.local_matrix()) }),
                Some(e) => err(format!("{}: {}", o.name, e.error.clone().unwrap_or_default())),
                None => {}
            }
        }
        let need = match generator {
            SplineGen::Extrude(_) | SplineGen::Revolve(_) => 1,
            SplineGen::Loft(_) | SplineGen::Sweep(_) | SplineGen::NurbsLoft(_) => 2,
        };
        if inputs.len() < need {
            let what = match generator {
                SplineGen::Extrude(_) | SplineGen::Revolve(_) => "needs a spline inside it",
                SplineGen::Loft(_) | SplineGen::NurbsLoft(_) => "needs at least two splines inside it",
                SplineGen::Sweep(_) => "needs two splines inside it: the profile, then the path",
            };
            err(what.into());
            return Evaluated { errors, ..Evaluated::default() };
        }
        self.runs += 1;
        if let SplineGen::NurbsLoft(o) = generator {
            let o = o.sanitized();
            let mut warnings = Vec::new();
            let result = nurbs_sections(scene, id).and_then(|sections| {
                let surface = modelcraft_nurbs::Surface::loft(&sections, o.degree as usize).map_err(crate::nurbs_object::op_error)?;
                crate::nurbs_object::tessellate(&surface, o.tolerance)
            });
            return match result {
                Ok((mesh, notes)) => {
                    warnings.extend(notes.into_iter().map(|message| StepError { step: usize::MAX, message }));
                    Evaluated { mesh: Arc::new(mesh), errors, warnings, ..Evaluated::default() }
                }
                Err(e) => {
                    err(e.to_string());
                    Evaluated { errors, ..Evaluated::default() }
                }
            };
        }
        let result = match generator {
            SplineGen::Extrude(o) => {
                let curves: Vec<Polyline> = inputs.iter().flat_map(|i| i.lines.iter().cloned()).collect();
                spline_gen::extrude(&curves, o)
            }
            SplineGen::Revolve(o) => {
                let curves: Vec<Polyline> = inputs.iter().flat_map(|i| i.lines.iter().cloned()).collect();
                spline_gen::revolve(&curves, o)
            }
            SplineGen::Loft(o) => {
                let sections: Vec<Polyline> = inputs.iter().filter_map(|i| i.lines.first().cloned()).collect();
                spline_gen::loft(&sections, o)
            }
            // Handled above, from the exact curves.
            SplineGen::NurbsLoft(_) => Err(modelcraft_ops::OpError::Invalid("a NURBS loft is made from its NURBS splines".into())),
            SplineGen::Sweep(o) => match inputs[1].lines.first() {
                Some(path) => spline_gen::sweep(&inputs[0].lines, path, o),
                None => Err(modelcraft_ops::OpError::Invalid(format!("{} has no points", inputs[1].name))),
            },
        };
        match result {
            Ok(mesh) => Evaluated { mesh: Arc::new(mesh), errors, ..Evaluated::default() },
            Err(e) => {
                err(e.to_string());
                Evaluated { errors, ..Evaluated::default() }
            }
        }
    }
}

/// The NURBS curves of a generator's spline children, in order and in the generator's space (a
/// rational curve's control points move with an affine map exactly). Every child must be a NURBS
/// spline.
fn nurbs_sections(scene: &Scene, id: ObjectId) -> Result<Vec<modelcraft_nurbs::Curve>, modelcraft_ops::OpError> {
    let mut out = Vec::new();
    for c in scene.spline_children(id) {
        let Some(o) = scene.get(c) else { continue };
        let ObjectKind::Spline { source: crate::splines::SplineSource::Nurbs { curve, .. }, .. } = &o.kind else {
            return Err(modelcraft_ops::OpError::Invalid(format!(
                "{} is not a NURBS spline: a NURBS loft goes through NURBS splines only (Loft takes any spline)",
                o.name
            )));
        };
        let m = o.local_matrix().as_dmat4();
        let points = curve.points().iter().map(|p| m.transform_point3(*p)).collect();
        let placed =
            modelcraft_nurbs::Curve::new(curve.degree(), curve.knots().to_vec(), points, curve.weights().to_vec()).map_err(crate::nurbs_object::op_error)?;
        out.push(placed);
    }
    Ok(out)
}

impl Scene {
    /// True if the object is a spline generator.
    pub fn is_spline_generator(&self, id: ObjectId) -> bool {
        self.get(id).is_some_and(|o| matches!(o.kind, ObjectKind::SplineGenerator { .. }))
    }
}

/// Axis names for the Properties pickers.
pub const AXES: [Axis; 4] = Axis::ALL;
