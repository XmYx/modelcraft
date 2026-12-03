//! Spline commands. One command, `spline`, with the operation in `op`:
//! `{"cmd":"spline","op":"add","kind":"circle"}`.
//!
//! A spline is an object ([`modelcraft_scene::splines`]): a primitive's numbers or points edited
//! by hand, and how finely the curve is tessellated. Generators (extrude, lathe, loft, sweep)
//! read spline children and follow them when they change.

use std::sync::Arc;

use modelcraft_scene::nurbs_object::{self, NurbsCurve, NurbsError};
use modelcraft_scene::splines::{SplineSource, TextOutline};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Spline, SplineGen, SplinePrimitive, Tessellation};
use modelcraft_spline::SplineEdit;
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SplineCommand {
    /// Add a spline object: a primitive (`circle`, `rectangle`, `star`, `n_side`, `arc`,
    /// `helix`), `text` for the outlines of a text's letters, or `empty` for a curve with no
    /// points yet (to draw into).
    Add {
        kind: String,
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default)]
        name: Option<String>,
    },
    /// Change a primitive spline's numbers.
    SetPrimitive { id: ObjectId, primitive: SplinePrimitive },
    /// Change a text outline's text, font and numbers.
    SetText { id: ObjectId, outline: TextOutline },
    /// Change how finely the curve is tessellated (fixed steps, uniform length or adaptive).
    SetTessellation { id: ObjectId, tess: Tessellation },
    /// Turn a primitive into points and handles that can be edited (the shape does not change).
    MakeEditable { id: ObjectId },
    /// Replace the curve with this one (segments, knots, handles); a primitive becomes editable.
    SetCurve { id: ObjectId, spline: Spline },
    /// Edit the points: add, move, set a handle, insert, remove, close, change the curve type
    /// ([`SplineEdit`]). A primitive becomes editable points first.
    Edit { id: ObjectId, edit: SplineEdit },
    /// Add a generator (`extrude`, `revolve`, `loft`, `sweep`) that shows a surface made from the
    /// splines inside it. The listed spline objects move inside it; with none, it starts with
    /// example splines so that a first click shows something.
    AddGenerator {
        kind: String,
        #[serde(default)]
        inputs: Vec<ObjectId>,
    },
    /// Change a generator's options.
    SetGenerator { id: ObjectId, generator: SplineGen },
    /// A mesh object with a flat face filling the closed curves of a spline (holes by nesting).
    ToMesh { id: ObjectId },
    /// A new spline: the closed curves of the first spline combined with each of the others in
    /// turn (union, subtract, intersect) in the first one's plane.
    Boolean { ids: Vec<ObjectId>, mode: modelcraft_ops::boolean::BoolOp },
    /// Move control point `index` of a NURBS spline to `position` with `weight` (above zero).
    SetNurbsPoint { id: ObjectId, index: usize, position: [f64; 3], weight: f64 },
    /// Insert a knot into a NURBS spline at `at` (between 0 and 1 along it): the shape stays and
    /// there is one more control point.
    InsertNurbsKnot { id: ObjectId, at: f64 },
    /// Give a NURBS spline's control points another degree (1 to one less than their count),
    /// with evenly spaced knots.
    SetNurbsDegree { id: ObjectId, degree: usize },
    /// How closely a NURBS spline is followed when drawn and used by generators, in scene units.
    SetNurbsTolerance { id: ObjectId, tolerance: f32 },
    /// Project the NURBS spline `spline` onto the NURBS object `surface`, both as placed in the
    /// scene: along `direction` (in world space), or to the nearest points without one. Makes a new
    /// NURBS spline through the projected points (on the surface at every sample), at the top of
    /// the scene; the original stays.
    ProjectOnto {
        spline: ObjectId,
        surface: ObjectId,
        #[serde(default)]
        direction: Option<[f64; 3]>,
    },
}

/// The `op` names of the `spline` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("add", "Add a spline: kind (circle, rectangle, star, n_side, arc, helix, text, empty, nurbs_circle, nurbs_curve), parent?, name?"),
    ("set_primitive", "Change a primitive spline's numbers: id, primitive {kind, …}"),
    ("set_text", "Change a text outline: id, outline {text, font, size, letter_spacing, line_spacing, align: left|center|right}"),
    ("set_tessellation", "Change the curve's tessellation: id, tess {mode: fixed {steps} | uniform {length} | adaptive {tolerance, angle_deg}}"),
    ("make_editable", "Turn a primitive spline into editable points and handles: id"),
    ("set_curve", "Replace the curve: id, spline {segments [{kind (linear, bezier, b_spline), closed, knots [{pos, tan_in, tan_out, mode}]}]}"),
    ("add_generator", "Add a generator (extrude, revolve, loft, sweep) around the spline objects inputs?; without inputs it starts with example splines"),
    (
        "set_generator",
        "Change a generator's options: id, generator {kind: extrude {distance, axis, steps, cap_start, cap_end, bevel? {width, segments, shape: chamfer|round, ends: both|start|end}} | revolve {angle, steps, axis, caps} | loft {steps, smooth, caps, points} | sweep {end_scale, twist, roll, caps}}",
    ),
    ("to_mesh", "Make a mesh object with a flat face filling the closed curves of a spline (holes by nesting): id"),
    ("boolean", "A new spline combining the closed curves of splines in the first one's plane: ids, mode (union, subtract, intersect)"),
    ("set_nurbs_point", "Move a NURBS spline's control point: id, index, position [x, y, z], weight"),
    ("insert_nurbs_knot", "Insert a knot into a NURBS spline, keeping its shape: id, at (0 to 1)"),
    ("set_nurbs_degree", "Set a NURBS spline's degree over the same control points: id, degree"),
    ("set_nurbs_tolerance", "How closely a NURBS spline is followed, in scene units: id, tolerance"),
    (
        "project_onto",
        "A new NURBS spline: a NURBS spline projected onto a NURBS object, along direction [x, y, z] or to the nearest points: spline, surface, direction?",
    ),
    (
        "edit",
        "Edit the points of a spline: id, edit {edit: append {segment, knot, kind?} | move_knots {moves [{at {segment, knot}, pos}]} | translate {knots, by} | set_handle {at, side (in, out), offset} | set_mode {at, mode (free, aligned, mirrored, auto)} | set_kind {segment, kind} | set_closed {segment, closed} | insert {segment, u} | remove {knots} | add_segment {segment} | remove_segment {segment} | reverse {segment} | chamfer {knots, distance} | fillet {knots, radius} | to_polygon {tess}}",
    ),
];

fn edit_label(e: &SplineEdit) -> &'static str {
    match e {
        SplineEdit::Append { .. } => "Add spline point",
        SplineEdit::MoveKnots { .. } | SplineEdit::Translate { .. } => "Move spline points",
        SplineEdit::SetHandle { .. } | SplineEdit::SetMode { .. } => "Spline handle",
        SplineEdit::SetKind { .. } => "Spline curve type",
        SplineEdit::SetClosed { .. } => "Open or close spline",
        SplineEdit::Insert { .. } => "Insert spline point",
        SplineEdit::Remove { .. } => "Delete spline points",
        SplineEdit::AddSegment { .. } | SplineEdit::RemoveSegment { .. } => "Spline curves",
        SplineEdit::Reverse { .. } => "Reverse spline",
        SplineEdit::Chamfer { .. } => "Chamfer spline points",
        SplineEdit::Fillet { .. } => "Fillet spline points",
        SplineEdit::ToPolygon { .. } => "Convert spline to polygon",
        SplineEdit::Offset { .. } => "Offset spline",
        SplineEdit::Outline { .. } => "Outline spline",
    }
}

impl SplineCommand {
    pub fn label(&self) -> String {
        match self {
            SplineCommand::Add { kind, .. } => format!("Add {kind} spline"),
            SplineCommand::SetPrimitive { .. } => "Spline shape".into(),
            SplineCommand::SetText { .. } => "Text outline".into(),
            SplineCommand::SetTessellation { .. } => "Spline tessellation".into(),
            SplineCommand::MakeEditable { .. } => "Make spline editable".into(),
            SplineCommand::SetCurve { .. } => "Edit spline".into(),
            SplineCommand::Edit { edit, .. } => edit_label(edit).into(),
            SplineCommand::AddGenerator { kind, .. } => format!("Add {kind}"),
            SplineCommand::SetGenerator { .. } => "Spline generator settings".into(),
            SplineCommand::ToMesh { .. } => "Spline to mesh".into(),
            SplineCommand::Boolean { .. } => "Spline boolean".into(),
            SplineCommand::SetNurbsPoint { .. } => "Move NURBS point".into(),
            SplineCommand::InsertNurbsKnot { .. } => "Insert knot".into(),
            SplineCommand::SetNurbsDegree { .. } => "NURBS degree".into(),
            SplineCommand::SetNurbsTolerance { .. } => "NURBS tolerance".into(),
            SplineCommand::ProjectOnto { .. } => "Project curve onto surface".into(),
        }
    }

    /// The object the command changes (for the lock check).
    pub fn target(&self) -> Option<ObjectId> {
        match self {
            SplineCommand::Add { .. } | SplineCommand::AddGenerator { .. } | SplineCommand::Boolean { .. } | SplineCommand::ProjectOnto { .. } => None,
            SplineCommand::SetPrimitive { id, .. }
            | SplineCommand::SetText { id, .. }
            | SplineCommand::SetTessellation { id, .. }
            | SplineCommand::MakeEditable { id }
            | SplineCommand::SetCurve { id, .. }
            | SplineCommand::Edit { id, .. }
            | SplineCommand::SetGenerator { id, .. }
            | SplineCommand::ToMesh { id }
            | SplineCommand::SetNurbsPoint { id, .. }
            | SplineCommand::InsertNurbsKnot { id, .. }
            | SplineCommand::SetNurbsDegree { id, .. }
            | SplineCommand::SetNurbsTolerance { id, .. } => Some(*id),
        }
    }
}

fn title(kind: &str) -> String {
    match kind {
        "n_side" => "N-Side".into(),
        "empty" => "Spline".into(),
        "nurbs_circle" => "NURBS Circle".into(),
        "nurbs_curve" => "NURBS Curve".into(),
        k => {
            let mut c = k.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

pub fn apply(doc: &mut Document, cmd: &SplineCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        SplineCommand::Add { kind, parent, name } => {
            let source = match kind.as_str() {
                "empty" => SplineSource::Curve { spline: Arc::new(Spline::default()) },
                "text" => SplineSource::Text { outline: TextOutline::default() },
                k if nurbs_object::CURVE_KINDS.contains(&k) => match nurbs_object::curve_of(k) {
                    Some(curve) => SplineSource::Nurbs { curve, tolerance: nurbs_object::CURVE_TOLERANCE },
                    None => return invalid(format!("the {kind} curve could not be made")),
                },
                k => SplineSource::Primitive {
                    primitive: SplinePrimitive::default_of(k).ok_or_else(|| EngineError::Invalid(format!("unknown spline {kind:?}")))?,
                },
            };
            let base = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| title(kind), str::to_string);
            let name = doc.scene.unique_name(&base);
            let id = doc.scene.add(name, ObjectKind::Spline { source, tess: Tessellation::default() }, *parent)?;
            out.created.push(id);
        }
        SplineCommand::SetPrimitive { id, primitive } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { source: SplineSource::Primitive { primitive: p }, .. } => *p = primitive.sanitized(),
            ObjectKind::Spline { .. } => return invalid("this spline has its own points; its shape is not a primitive any more"),
            _ => return invalid("not a spline"),
        },
        SplineCommand::SetText { id, outline } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { source: SplineSource::Text { outline: o }, .. } => *o = outline.sanitized(),
            ObjectKind::Spline { .. } => return invalid("this spline is not a text outline"),
            _ => return invalid("not a spline"),
        },
        SplineCommand::SetTessellation { id, tess } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { tess: t, .. } => *t = tess.sanitized(),
            _ => return invalid("not a spline"),
        },
        SplineCommand::MakeEditable { id } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { source, .. } => {
                let spline = source.spline();
                *source = SplineSource::Curve { spline };
            }
            _ => return invalid("not a spline"),
        },
        SplineCommand::SetCurve { id, spline } => {
            spline.validate().map_err(|e| EngineError::Invalid(e.to_string()))?;
            match &mut doc.scene.edit(*id)?.kind {
                ObjectKind::Spline { source, .. } => *source = SplineSource::Curve { spline: Arc::new(spline.clone()) },
                _ => return invalid("not a spline"),
            }
        }
        SplineCommand::Edit { id, edit } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { source, .. } => {
                let mut spline = (*source.spline()).clone();
                spline.apply(edit).map_err(|e| EngineError::Invalid(e.to_string()))?;
                *source = SplineSource::Curve { spline: Arc::new(spline) };
            }
            _ => return invalid("not a spline"),
        },
        SplineCommand::AddGenerator { kind, inputs } => add_generator(doc, kind, inputs, out)?,
        SplineCommand::SetNurbsPoint { id, index, position, weight } => {
            let at = glam::DVec3::from_array(*position);
            edit_nurbs(doc, *id, |c| nurbs_object::curve_set_point(c, *index, at, *weight))?;
        }
        SplineCommand::InsertNurbsKnot { id, at } => edit_nurbs(doc, *id, |c| nurbs_object::curve_insert_knot(c, *at))?,
        SplineCommand::SetNurbsDegree { id, degree } => edit_nurbs(doc, *id, |c| nurbs_object::curve_with_degree(c, *degree))?,
        SplineCommand::ProjectOnto { spline, surface, direction } => project_onto(doc, *spline, *surface, *direction, out)?,
        SplineCommand::SetNurbsTolerance { id, tolerance } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Spline { source: SplineSource::Nurbs { tolerance: t, .. }, .. } => {
                let (lo, hi) = nurbs_object::TOLERANCE_RANGE;
                *t = if tolerance.is_finite() { tolerance.abs().clamp(lo, hi) } else { nurbs_object::CURVE_TOLERANCE };
            }
            _ => return invalid("not a NURBS spline"),
        },
        SplineCommand::ToMesh { id } => {
            let (name, parent, transform) = match doc.scene.get(*id) {
                Some(o) if matches!(o.kind, ObjectKind::Spline { .. }) => (o.name.clone(), o.parent, o.transform),
                Some(_) => return invalid("not a spline"),
                None => return Err(SceneError::NoObject(*id).into()),
            };
            let eval = doc.eval.spline(&doc.scene, *id).ok_or_else(|| EngineError::Invalid("not a spline".into()))?;
            if let Some(e) = &eval.error {
                return invalid(e.clone());
            }
            let mesh = modelcraft_ops::spline_gen::fill(&eval.lines).map_err(|e| EngineError::Invalid(e.to_string()))?;
            // A spline inside a generator is its input: the mesh goes beside the generator, not inside it.
            let parent = parent.map(|p| if doc.scene.is_spline_generator(p) { doc.scene.get(p).and_then(|o| o.parent) } else { Some(p) }).unwrap_or(None);
            let unique = doc.scene.unique_name(&format!("{name} Mesh"));
            let new = doc.scene.add(unique, ObjectKind::Mesh { source: modelcraft_scene::Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, parent)?;
            doc.scene.edit(new)?.transform = transform;
            out.created.push(new);
        }
        SplineCommand::Boolean { ids, mode } => crate::spline_bool::boolean(doc, ids, *mode, out)?,
        SplineCommand::SetGenerator { id, generator } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::SplineGenerator { generator: g } => *g = generator.sanitized(),
            _ => return invalid("not a spline generator"),
        },
    }
    Ok(())
}

/// Example splines for a generator that starts with none: a first click shows a surface.
fn demo_inputs(doc: &mut Document, generator: ObjectId, kind: &str) -> Result<(), EngineError> {
    use modelcraft_scene::Transform;
    use modelcraft_spline::Plane;
    let add = |doc: &mut Document, name: &str, primitive: SplinePrimitive, translation: glam::Vec3, scale: f32| -> Result<(), EngineError> {
        let n = doc.scene.unique_name(name);
        let id = doc.scene.add(n, ObjectKind::Spline { source: SplineSource::Primitive { primitive }, tess: Tessellation::default() }, Some(generator))?;
        doc.scene.edit(id)?.transform = Transform { translation, scale: glam::Vec3::splat(scale), ..Transform::default() };
        Ok(())
    };
    let circle = SplinePrimitive::Circle { radius_x: 1.0, radius_y: 1.0, plane: Plane::Xy };
    match kind {
        "extrude" => add(doc, "Star", SplinePrimitive::Star { points: 5, inner: 0.45, outer: 1.0, plane: Plane::Xy }, glam::Vec3::ZERO, 1.0),
        "revolve" => {
            add(doc, "Profile", SplinePrimitive::Rectangle { width: 1.0, height: 2.0, corner: 0.0, plane: Plane::Xy }, glam::Vec3::new(1.5, 0.0, 0.0), 1.0)
        }
        "loft" => {
            add(doc, "Circle", circle, glam::Vec3::ZERO, 1.0)?;
            add(doc, "Circle", circle, glam::Vec3::new(0.0, 0.0, 2.0), 0.5)
        }
        // Three exact rings stacked up the Y axis: a vase.
        "nurbs_loft" => {
            let ring = nurbs_object::curve_of("nurbs_circle").ok_or_else(|| EngineError::Invalid("the NURBS circle could not be made".into()))?;
            for (y, scale) in [(0.0, 1.0), (1.0, 1.6), (2.0, 0.8)] {
                let n = doc.scene.unique_name("NURBS Circle");
                let source = SplineSource::Nurbs { curve: ring.clone(), tolerance: nurbs_object::CURVE_TOLERANCE };
                let id = doc.scene.add(n, ObjectKind::Spline { source, tess: Tessellation::default() }, Some(generator))?;
                doc.scene.edit(id)?.transform =
                    Transform { translation: glam::Vec3::new(0.0, y, 0.0), scale: glam::Vec3::splat(scale), ..Transform::default() };
            }
            Ok(())
        }
        // A ring to extrude or fill, a profile to turn about Y, and an arc carried by two rails.
        "nurbs_extrude" | "nurbs_planar" | "nurbs_revolve" | "nurbs_birail" => {
            use glam::DVec3;
            let mut add_nurbs = |name: &str, curve: NurbsCurve| -> Result<(), EngineError> {
                let n = doc.scene.unique_name(name);
                let source = SplineSource::Nurbs { curve, tolerance: nurbs_object::CURVE_TOLERANCE };
                doc.scene.add(n, ObjectKind::Spline { source, tess: Tessellation::default() }, Some(generator))?;
                Ok(())
            };
            let fail = |e: NurbsError| EngineError::Invalid(e.to_string());
            match kind {
                "nurbs_revolve" => {
                    let points = vec![DVec3::new(1.0, 0.0, 0.0), DVec3::new(1.6, 0.6, 0.0), DVec3::new(0.7, 1.3, 0.0), DVec3::new(1.1, 2.0, 0.0)];
                    add_nurbs("Profile", NurbsCurve::from_points(points, 3).map_err(fail)?)
                }
                "nurbs_birail" => {
                    let s = std::f64::consts::FRAC_1_SQRT_2;
                    let arc = NurbsCurve::new(
                        2,
                        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                        vec![DVec3::ZERO, DVec3::new(1.0, 1.0, 0.0), DVec3::new(2.0, 0.0, 0.0)],
                        vec![1.0, s, 1.0],
                    );
                    add_nurbs("Profile", arc.map_err(fail)?)?;
                    let rail =
                        |x: f64, bend: f64| NurbsCurve::from_points(vec![DVec3::new(x, 0.0, 0.0), DVec3::new(x + bend, 0.0, 2.0), DVec3::new(x, 0.0, 4.0)], 2);
                    add_nurbs("Rail", rail(0.0, -0.5).map_err(fail)?)?;
                    add_nurbs("Rail", rail(2.0, 1.0).map_err(fail)?)
                }
                _ => add_nurbs(
                    "NURBS Circle",
                    nurbs_object::curve_of("nurbs_circle").ok_or_else(|| EngineError::Invalid("the NURBS circle could not be made".into()))?,
                ),
            }
        }
        _ => {
            add(doc, "Profile", circle, glam::Vec3::ZERO, 0.25)?;
            add(
                doc,
                "Path",
                SplinePrimitive::Helix { radius_start: 1.0, radius_end: 1.0, height: 3.0, turns: 3.0, knots_per_turn: 12, plane: Plane::Zx },
                glam::Vec3::ZERO,
                1.0,
            )
        }
    }
}

fn add_generator(doc: &mut Document, kind: &str, inputs: &[ObjectId], out: &mut Outcome) -> Result<(), EngineError> {
    let generator = SplineGen::default_of(kind).ok_or_else(|| EngineError::Invalid(format!("unknown spline generator {kind:?}")))?;
    if inputs.len() > modelcraft_ops::spline_gen::MAX_INPUTS {
        return invalid("too many splines for one generator");
    }
    for (i, id) in inputs.iter().enumerate() {
        if !doc.scene.is_spline(*id) {
            return invalid("a spline generator takes spline objects as its input");
        }
        if inputs[..i].contains(id) {
            return invalid("a spline is listed twice");
        }
    }
    let parent = inputs.first().and_then(|i| doc.scene.get(*i)).and_then(|o| o.parent);
    let base = match kind {
        "extrude" => "Extrude",
        "revolve" => "Revolve",
        "loft" => "Loft",
        "nurbs_loft" => "NURBS Loft",
        "nurbs_extrude" => "NURBS Extrude",
        "nurbs_revolve" => "NURBS Revolve",
        "nurbs_planar" => "NURBS Planar",
        "nurbs_birail" => "NURBS Birail",
        _ => "Sweep",
    };
    let name = doc.scene.unique_name(base);
    let id = doc.scene.add(name, ObjectKind::SplineGenerator { generator }, parent)?;
    if inputs.is_empty() {
        demo_inputs(doc, id, kind)?;
    } else {
        for i in inputs {
            doc.scene.reparent(*i, Some(id))?;
        }
    }
    out.warnings.extend(doc.eval.evaluate(&doc.scene, id).errors.iter().map(|e| e.message.clone()));
    out.created.push(id);
    Ok(())
}

/// Refuse an edit of a locked spline.
pub(crate) fn check_unlocked(doc: &Document, cmd: &SplineCommand) -> Result<(), EngineError> {
    if let Some(id) = cmd.target() {
        if doc.scene.get(id).is_none() {
            return Err(SceneError::NoObject(id).into());
        }
        if doc.scene.is_locked(id) {
            let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
            return invalid(format!("{name} is locked; unlock it first"));
        }
    }
    Ok(())
}

/// Replace the curve of NURBS spline `id` with `change` of it.
fn edit_nurbs(doc: &mut Document, id: ObjectId, change: impl FnOnce(&NurbsCurve) -> Result<NurbsCurve, NurbsError>) -> Result<(), EngineError> {
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::Spline { source: SplineSource::Nurbs { curve, .. }, .. } => {
            *curve = change(curve).map_err(|e| EngineError::Invalid(e.to_string()))?;
            Ok(())
        }
        _ => invalid("not a NURBS spline"),
    }
}

/// The new NURBS spline of `ProjectOnto`.
fn project_onto(doc: &mut Document, spline: ObjectId, surface: ObjectId, direction: Option<[f64; 3]>, out: &mut Outcome) -> Result<(), EngineError> {
    use modelcraft_scene::generator::Generator;
    let nurbs = |e: NurbsError| EngineError::Invalid(e.to_string());
    let (curve, name) = match doc.scene.get(spline) {
        Some(o) => match &o.kind {
            ObjectKind::Spline { source: SplineSource::Nurbs { curve, .. }, .. } => (curve.clone(), o.name.clone()),
            _ => return invalid(format!("{} is not a NURBS spline; only a NURBS spline can be projected", o.name)),
        },
        None => return Err(SceneError::NoObject(spline).into()),
    };
    let sheet = match doc.scene.get(surface) {
        Some(o) => match &o.kind {
            ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } => surface.clone(),
            _ => return invalid(format!("{} is not a NURBS object (a NURBS sphere, cylinder, torus or patch)", o.name)),
        },
        None => return Err(SceneError::NoObject(surface).into()),
    };
    // Both in world space: an affine map moves a rational curve's or surface's control points exactly.
    let (mc, ms) = (doc.scene.world_matrix(spline).as_dmat4(), doc.scene.world_matrix(surface).as_dmat4());
    let curve =
        NurbsCurve::new(curve.degree(), curve.knots().to_vec(), curve.points().iter().map(|p| mc.transform_point3(*p)).collect(), curve.weights().to_vec())
            .map_err(nurbs)?;
    let (ku, kv) = sheet.knots();
    let sheet = nurbs_object::Surface::new(
        sheet.degrees(),
        (ku.to_vec(), kv.to_vec()),
        sheet.counts(),
        sheet.points().iter().map(|p| ms.transform_point3(*p)).collect(),
        sheet.weights().to_vec(),
    )
    .map_err(nurbs)?;
    let direction = match direction.map(glam::DVec3::from_array) {
        Some(d) if !d.is_finite() || d.length_squared() == 0.0 => return invalid("a projection direction needs a length"),
        d => d,
    };
    let (_, projected) = nurbs_object::project_curve(&curve, &sheet, direction, 0).map_err(nurbs)?;
    let unique = doc.scene.unique_name(&format!("{name} Projected"));
    let source = SplineSource::Nurbs { curve: projected, tolerance: nurbs_object::CURVE_TOLERANCE };
    let id = doc.scene.add(unique, ObjectKind::Spline { source, tess: Tessellation::default() }, None)?;
    out.created.push(id);
    Ok(())
}
