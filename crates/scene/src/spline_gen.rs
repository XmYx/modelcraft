//! Spline generators: objects that show a surface made from the splines inside them.
//!
//! - **Extrude** and **Revolve** use every spline inside (nested outlines make holes).
//! - **Loft** blends through the splines inside, in order.
//! - **Sweep** moves the first spline (the profile) along the second (the path).
//! - **NURBS Loft** is the exact surface through NURBS splines inside it, in order
//!   ([`modelcraft_nurbs::Surface::loft`]), meshed within a tolerance.
//! - **NURBS Extrude**, **NURBS Revolve** and **NURBS Planar** make the exact surface of each
//!   NURBS spline inside them; **NURBS Birail** carries the first (the profile) along the second
//!   and third (the rails).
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
    NurbsExtrude(NurbsSurfaceOptions),
    NurbsRevolve(NurbsSurfaceOptions),
    NurbsPlanar(NurbsSurfaceOptions),
    NurbsBirail(NurbsSurfaceOptions),
}

/// The generator kinds, in menu order.
pub const KINDS: &[&str] = &["extrude", "revolve", "loft", "sweep", "nurbs_loft", "nurbs_extrude", "nurbs_revolve", "nurbs_planar", "nurbs_birail"];

/// Options of the NURBS extrude, revolve, planar and birail generators (each uses its own):
/// how closely the exact surface is meshed, the extrusion's `distance` and `axis` (`Auto`: the
/// curve's plane normal), the revolution's `angle` in degrees and `axis` (`Auto`: Y), and the
/// birail's number of `sections`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NurbsSurfaceOptions {
    #[serde(default = "loft_tolerance")]
    pub tolerance: f32,
    #[serde(default = "two")]
    pub distance: f32,
    #[serde(default)]
    pub axis: Axis,
    #[serde(default = "full_turn")]
    pub angle: f32,
    #[serde(default = "eight")]
    pub sections: u32,
}

fn two() -> f32 {
    2.0
}

fn full_turn() -> f32 {
    360.0
}

fn eight() -> u32 {
    8
}

impl Default for NurbsSurfaceOptions {
    fn default() -> Self {
        NurbsSurfaceOptions { tolerance: loft_tolerance(), distance: two(), axis: Axis::Auto, angle: full_turn(), sections: eight() }
    }
}

impl NurbsSurfaceOptions {
    pub fn sanitized(&self) -> NurbsSurfaceOptions {
        let (lo, hi) = crate::nurbs_object::TOLERANCE_RANGE;
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        NurbsSurfaceOptions {
            tolerance: fin(self.tolerance, loft_tolerance()).abs().clamp(lo, hi),
            distance: fin(self.distance, two()).clamp(-1.0e6, 1.0e6),
            axis: self.axis,
            angle: fin(self.angle, full_turn()).clamp(-360.0, 360.0),
            sections: self.sections.clamp(2, modelcraft_nurbs::MAX_BIRAIL_SECTIONS as u32),
        }
    }
}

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
            "nurbs_extrude" => SplineGen::NurbsExtrude(NurbsSurfaceOptions::default()),
            "nurbs_revolve" => SplineGen::NurbsRevolve(NurbsSurfaceOptions::default()),
            "nurbs_planar" => SplineGen::NurbsPlanar(NurbsSurfaceOptions::default()),
            "nurbs_birail" => SplineGen::NurbsBirail(NurbsSurfaceOptions::default()),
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
            SplineGen::NurbsExtrude(_) => "nurbs_extrude",
            SplineGen::NurbsRevolve(_) => "nurbs_revolve",
            SplineGen::NurbsPlanar(_) => "nurbs_planar",
            SplineGen::NurbsBirail(_) => "nurbs_birail",
        }
    }

    pub fn sanitized(&self) -> SplineGen {
        match self {
            SplineGen::Extrude(o) => SplineGen::Extrude(o.sanitized()),
            SplineGen::Revolve(o) => SplineGen::Revolve(o.sanitized()),
            SplineGen::Loft(o) => SplineGen::Loft(o.sanitized()),
            SplineGen::Sweep(o) => SplineGen::Sweep(o.sanitized()),
            SplineGen::NurbsLoft(o) => SplineGen::NurbsLoft(o.sanitized()),
            SplineGen::NurbsExtrude(o) => SplineGen::NurbsExtrude(o.sanitized()),
            SplineGen::NurbsRevolve(o) => SplineGen::NurbsRevolve(o.sanitized()),
            SplineGen::NurbsPlanar(o) => SplineGen::NurbsPlanar(o.sanitized()),
            SplineGen::NurbsBirail(o) => SplineGen::NurbsBirail(o.sanitized()),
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
            SplineGen::Extrude(_) | SplineGen::Revolve(_) | SplineGen::NurbsExtrude(_) | SplineGen::NurbsRevolve(_) | SplineGen::NurbsPlanar(_) => 1,
            SplineGen::Loft(_) | SplineGen::Sweep(_) | SplineGen::NurbsLoft(_) => 2,
            SplineGen::NurbsBirail(_) => 3,
        };
        if inputs.len() < need {
            let what = match generator {
                SplineGen::Extrude(_) | SplineGen::Revolve(_) | SplineGen::NurbsExtrude(_) | SplineGen::NurbsRevolve(_) | SplineGen::NurbsPlanar(_) => {
                    "needs a spline inside it"
                }
                SplineGen::NurbsBirail(_) => "needs three NURBS splines inside it: the profile, then the two rails",
                SplineGen::Loft(_) | SplineGen::NurbsLoft(_) => "needs at least two splines inside it",
                SplineGen::Sweep(_) => "needs two splines inside it: the profile, then the path",
            };
            err(what.into());
            return Evaluated { errors, ..Evaluated::default() };
        }
        self.runs += 1;
        if let Some(result) = nurbs_surfaces(scene, id, generator) {
            return match result {
                Ok((mesh, notes)) => {
                    let warnings = notes.into_iter().map(|message| StepError { step: usize::MAX, message }).collect();
                    Evaluated { mesh: Arc::new(mesh), errors, warnings, ..Evaluated::default() }
                }
                Err(e) => {
                    err(e.to_string());
                    Evaluated { errors, ..Evaluated::default() }
                }
            };
        }
        let mut notes: Vec<String> = Vec::new();
        let result = match generator {
            SplineGen::Extrude(o) => {
                let curves: Vec<Polyline> = inputs.iter().flat_map(|i| i.lines.iter().cloned()).collect();
                spline_gen::extrude_noted(&curves, o).map(|(m, n)| {
                    notes = n;
                    m
                })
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
            SplineGen::NurbsLoft(_) | SplineGen::NurbsExtrude(_) | SplineGen::NurbsRevolve(_) | SplineGen::NurbsPlanar(_) | SplineGen::NurbsBirail(_) => {
                Err(modelcraft_ops::OpError::Invalid("a NURBS generator is made from its NURBS splines".into()))
            }
            SplineGen::Sweep(o) => match inputs[1].lines.first() {
                Some(path) => spline_gen::sweep(&inputs[0].lines, path, o),
                None => Err(modelcraft_ops::OpError::Invalid(format!("{} has no points", inputs[1].name))),
            },
        };
        match result {
            Ok(mesh) => {
                let warnings = notes.into_iter().map(|message| StepError { step: usize::MAX, message }).collect();
                Evaluated { mesh: Arc::new(mesh), errors, warnings, ..Evaluated::default() }
            }
            Err(e) => {
                err(e.to_string());
                Evaluated { errors, ..Evaluated::default() }
            }
        }
    }
}

type Meshed = Result<(modelcraft_ops::PolyMesh, Vec<String>), modelcraft_ops::OpError>;

/// The mesh of a NURBS generator from the exact curves of its NURBS splines; `None` for the
/// other kinds.
fn nurbs_surfaces(scene: &Scene, id: ObjectId, generator: &SplineGen) -> Option<Meshed> {
    use glam::DVec3;
    use modelcraft_nurbs::Surface;
    let op = crate::nurbs_object::op_error;
    let axis_of = |a: Axis, auto: DVec3| match a {
        Axis::Auto => auto,
        Axis::X => DVec3::X,
        Axis::Y => DVec3::Y,
        Axis::Z => DVec3::Z,
    };
    // Each curve's own surface, meshed and joined into one mesh.
    let each = |make: &dyn Fn(&modelcraft_nurbs::Curve) -> Result<Surface, modelcraft_nurbs::NurbsError>, tolerance: f32| -> Meshed {
        let curves = nurbs_sections(scene, id)?;
        let mut meshes = Vec::with_capacity(curves.len());
        let mut notes = Vec::new();
        for c in &curves {
            let (m, n) = crate::nurbs_object::tessellate(&make(c).map_err(op)?, tolerance)?;
            meshes.push(m);
            notes.extend(n);
        }
        let parts: Vec<(&modelcraft_ops::PolyMesh, Mat4)> = meshes.iter().map(|m| (m, Mat4::IDENTITY)).collect();
        Ok((modelcraft_ops::connect::connect(&parts, 0.0)?, notes))
    };
    Some(match generator {
        SplineGen::NurbsLoft(o) => {
            let o = o.sanitized();
            nurbs_sections(scene, id)
                .and_then(|sections| crate::nurbs_object::tessellate(&Surface::loft(&sections, o.degree as usize).map_err(op)?, o.tolerance))
        }
        SplineGen::NurbsExtrude(o) => {
            let o = o.sanitized();
            each(&|c| Surface::extrude(c, axis_of(o.axis, plane_normal(c)) * f64::from(o.distance)), o.tolerance)
        }
        SplineGen::NurbsRevolve(o) => {
            let o = o.sanitized();
            // A negative angle turns the other way: about the reversed axis.
            let axis = axis_of(o.axis, DVec3::Y) * f64::from(o.angle.signum());
            each(&|c| Surface::revolve(c, DVec3::ZERO, axis, f64::from(o.angle.abs()).to_radians()), o.tolerance)
        }
        SplineGen::NurbsPlanar(o) => each(&Surface::planar, o.sanitized().tolerance),
        SplineGen::NurbsBirail(o) => {
            let o = o.sanitized();
            nurbs_sections(scene, id).and_then(|c| match c.as_slice() {
                [profile, a, b, ..] => crate::nurbs_object::tessellate(&Surface::birail(profile, a, b, o.sections as usize).map_err(op)?, o.tolerance),
                _ => Err(modelcraft_ops::OpError::Invalid("a NURBS birail needs three NURBS splines inside it: the profile, then the two rails".into())),
            })
        }
        _ => return None,
    })
}

/// The normal of a curve's control polygon (Newell's method), or Z when it has none.
fn plane_normal(c: &modelcraft_nurbs::Curve) -> glam::DVec3 {
    let p = c.points();
    let mut n = glam::DVec3::ZERO;
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        n += glam::DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n.try_normalize().unwrap_or(glam::DVec3::Z)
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
                "{} is not a NURBS spline: the NURBS generators take NURBS splines only (Extrude, Revolve, Loft and Sweep take any spline)",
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
