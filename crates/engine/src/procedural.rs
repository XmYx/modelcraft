//! Procedural generator commands. One command, `procedural`, with the operation in `op`:
//! `{"cmd":"procedural","op":"add_generator","kind":"thicken","inputs":[3]}`.
//!
//! A generator is an object ([`modelcraft_scene::generator::Generator`]) that takes the meshes
//! inside it and makes one mesh; changing an input or a setting changes the result at once.

use glam::Vec3;
use modelcraft_ops::primitives::Primitive;
use modelcraft_scene::generator::{self, Generator};
use modelcraft_scene::nurbs_object::{self, KnotDirection};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source, Transform};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError};

/// Most inputs one generator is made around.
pub const MAX_INPUTS: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ProceduralCommand {
    /// Make a generator (`kind`: connect, thicken, reduce, boolean, fracture, text) around `inputs`, which move inside it;
    /// without any it makes small meshes of its own to work on, so a first click shows something.
    /// Text takes no inputs.
    AddGenerator {
        kind: String,
        #[serde(default)]
        inputs: Vec<ObjectId>,
    },
    /// Replace a generator's settings (its `generator` with the fields of that kind).
    SetGenerator { id: ObjectId, generator: Generator },
    /// Move control point `index` (row-major: u, then v) of a NURBS object to `position` (in the
    /// object's space) with `weight` (above zero).
    SetNurbsPoint { id: ObjectId, index: usize, position: [f64; 3], weight: f64 },
    /// Insert a knot along `direction` (u or v) at `at` (between 0 and 1 across the surface):
    /// the shape stays, and there is one more row of control points.
    InsertNurbsKnot {
        id: ObjectId,
        #[serde(default)]
        direction: KnotDirection,
        at: f64,
    },
    /// Trim NURBS object `id` with the closed NURBS spline `spline` projected onto it (both as
    /// placed in the scene; along `direction` in world space, or to the nearest points): the
    /// projection is kept as a curve in the surface's parameters, the outline of what stays or, with
    /// `hole`, a hole. It stays on the surface when the surface's points move.
    TrimNurbs {
        id: ObjectId,
        spline: ObjectId,
        #[serde(default)]
        direction: Option<[f64; 3]>,
        #[serde(default)]
        hole: bool,
    },
    /// Remove trim `index` (in the order they were added) from NURBS object `id`.
    RemoveTrim { id: ObjectId, index: usize },
    /// Rebuild NURBS object `id` as a plain B-spline surface of `degree_u` × `degree_v` with
    /// `count_u` × `count_v` control points (2 to 256 each way) through an even grid of its own
    /// points; its trims move with it.
    RebuildNurbs { id: ObjectId, degree_u: usize, degree_v: usize, count_u: usize, count_v: usize },
    /// A new NURBS object blending NURBS object `a`'s edge `edge_a` into `b`'s edge `edge_b` (both
    /// as placed in the scene), tangent to both; `tension` above zero (1: round). Without edges,
    /// the pair whose middles are closest.
    BlendNurbs {
        a: ObjectId,
        #[serde(default)]
        edge_a: Option<modelcraft_scene::nurbs_object::SurfaceEdge>,
        b: ObjectId,
        #[serde(default)]
        edge_b: Option<modelcraft_scene::nurbs_object::SurfaceEdge>,
        #[serde(default = "one")]
        tension: f64,
    },
    /// A new NURBS object rounding where NURBS objects `a` and `b` meet (as placed in the scene)
    /// with a rolling ball of `radius`, on the side each one's normal points to (`flip_a`,
    /// `flip_b`: the other side); with `trim` (the default), each is trimmed back to where the
    /// fillet touches it.
    FilletNurbs {
        a: ObjectId,
        b: ObjectId,
        radius: f64,
        #[serde(default)]
        flip_a: bool,
        #[serde(default)]
        flip_b: bool,
        #[serde(default = "yes")]
        trim: bool,
    },
    /// Join the meshes of the objects `ids` (as placed in the scene) into one new mesh object, with
    /// no cracks where their open edges run along each other within `gap` (0: twice the largest
    /// NURBS tolerance among them); the originals are hidden.
    StitchNurbs {
        ids: Vec<ObjectId>,
        #[serde(default)]
        gap: f32,
    },
}

/// The `op` names of the `procedural` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "add_generator",
        "Add a generator (connect, thicken, reduce, boolean, fracture, text, metaballs, volume, wireframe, nurbs_sphere, nurbs_cylinder, nurbs_torus, nurbs_patch) around inputs? (meshes or generators; none makes its own; text and NURBS take none): kind, inputs?",
    ),
    (
        "set_generator",
        "Change a generator: id, generator {gen: connect, weld} | {gen: thicken, amount, direction} | {gen: reduce, ratio} | {gen: boolean, op} | {gen: fracture, pieces, seed, gap} | {gen: text, text, font, size, depth, letter_spacing, line_spacing, align: left|center|right, bevel? {width, segments, shape: chamfer|round, ends: both|start|end}} | {gen: metaballs, threshold, cell} | {gen: volume, blend: union|subtract|intersect, smooth, cell} | {gen: wireframe, atom_radius, bond_radius, sides, atoms, bonds} | {gen: nurbs, shape, surface, tolerance}",
    ),
    ("set_nurbs_point", "Move a NURBS object's control point: id, index (row-major, u then v), position [x, y, z], weight"),
    ("insert_nurbs_knot", "Insert a knot into a NURBS object, keeping its shape: id, direction (u or v), at (0 to 1)"),
    ("trim_nurbs", "Trim a NURBS object with a closed NURBS spline projected onto it, as the outline kept or a hole: id, spline, direction? [x, y, z], hole?"),
    ("remove_trim", "Remove a NURBS object's trim: id, index"),
    (
        "rebuild_nurbs",
        "Rebuild a NURBS object as a plain B-spline surface through its own points, trims kept: id, degree_u, degree_v, count_u, count_v (2 to 256)",
    ),
    (
        "blend_nurbs",
        "A new NURBS surface between two NURBS objects' edges, tangent to both: a, edge_a? (u0, u1, v0, v1; default the nearest pair), b, edge_b?, tension? (1)",
    ),
    (
        "fillet_nurbs",
        "A new NURBS surface rounding where two NURBS objects meet, tangent to both, each trimmed back to it: a, b, radius, flip_a?, flip_b? (the ball on the other side), trim? (true)",
    ),
    ("stitch_nurbs", "Join surfaces into one new mesh with no cracks along their shared edges, hiding them: ids, gap? (0: from their tolerances)"),
];

impl ProceduralCommand {
    pub fn label(&self) -> String {
        match self {
            ProceduralCommand::AddGenerator { kind, .. } => format!("Add {kind} generator"),
            ProceduralCommand::SetGenerator { .. } => "Generator settings".into(),
            ProceduralCommand::SetNurbsPoint { .. } => "Move NURBS point".into(),
            ProceduralCommand::InsertNurbsKnot { .. } => "Insert knot".into(),
            ProceduralCommand::TrimNurbs { hole: true, .. } => "Cut hole".into(),
            ProceduralCommand::TrimNurbs { .. } => "Trim surface".into(),
            ProceduralCommand::RemoveTrim { .. } => "Remove trim".into(),
            ProceduralCommand::RebuildNurbs { .. } => "Rebuild surface".into(),
            ProceduralCommand::StitchNurbs { .. } => "Stitch surfaces".into(),
            ProceduralCommand::BlendNurbs { .. } => "Blend surfaces".into(),
            ProceduralCommand::FilletNurbs { .. } => "Fillet surfaces".into(),
        }
    }
}

fn invalid<T>(m: impl Into<String>) -> Result<T, EngineError> {
    Err(EngineError::Invalid(m.into()))
}

fn title(kind: &str) -> String {
    let s = kind.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => s,
    }
}

/// The objects a command edits, for the lock check.
pub fn check_unlocked(doc: &Document, cmd: &ProceduralCommand) -> Result<(), EngineError> {
    let edited = match cmd {
        ProceduralCommand::SetGenerator { id, .. }
        | ProceduralCommand::SetNurbsPoint { id, .. }
        | ProceduralCommand::InsertNurbsKnot { id, .. }
        | ProceduralCommand::TrimNurbs { id, .. }
        | ProceduralCommand::RemoveTrim { id, .. }
        | ProceduralCommand::RebuildNurbs { id, .. } => Some(id),
        // A fillet trims both of its surfaces: it checks both itself.
        ProceduralCommand::StitchNurbs { .. } | ProceduralCommand::BlendNurbs { .. } | ProceduralCommand::FilletNurbs { .. } => None,
        ProceduralCommand::AddGenerator { .. } => None,
    };
    if let Some(id) = edited
        && doc.scene.is_locked(*id)
    {
        let name = doc.scene.get(*id).map_or("an object", |o| o.name.as_str());
        return invalid(format!("{name} is locked; unlock it first"));
    }
    Ok(())
}

pub fn apply(doc: &mut Document, cmd: &ProceduralCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        ProceduralCommand::AddGenerator { kind, inputs } => {
            let generator = Generator::default_of(kind)
                .ok_or_else(|| EngineError::Invalid(format!("unknown generator {kind:?}; use one of {}", generator::KINDS.join(", "))))?;
            if inputs.len() > MAX_INPUTS {
                return invalid(format!("a generator takes at most {MAX_INPUTS} inputs"));
            }
            if !generator.needs_mesh() && !inputs.is_empty() {
                return invalid(format!("a {kind} generator takes no inputs"));
            }
            if !generator.takes_many() && inputs.len() > 1 {
                return invalid(format!("a {kind} generator takes one input"));
            }
            for (i, id) in inputs.iter().enumerate() {
                if inputs[..i].contains(id) {
                    return invalid("an input is listed twice");
                }
                match doc.scene.get(*id) {
                    None => return Err(SceneError::NoObject(*id).into()),
                    Some(o) if !o.kind.makes_geometry() => return invalid(format!("{} makes no mesh to use as an input", o.name)),
                    Some(_) => {}
                }
            }
            let parent = inputs.first().and_then(|i| doc.scene.get(*i)).and_then(|o| o.parent);
            let name = doc.scene.unique_name(&title(kind));
            let id = doc.scene.add(name, ObjectKind::Generator { generator }, parent)?;
            if inputs.is_empty() {
                add_defaults(doc, id, kind)?;
            }
            for input in inputs {
                doc.scene.reparent(*input, Some(id))?;
            }
            out.warnings.extend(doc.eval.evaluate(&doc.scene, id).errors.iter().map(|e| e.message.clone()));
            out.created.push(id);
        }
        ProceduralCommand::SetGenerator { id, generator } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Generator { generator: g } => *g = generator.sanitized(),
            _ => return invalid("not a generator"),
        },
        ProceduralCommand::SetNurbsPoint { id, index, position, weight } => {
            let at = glam::DVec3::from_array(*position);
            edit_nurbs(doc, *id, |s| nurbs_object::set_point(s, *index, at, *weight))?;
        }
        ProceduralCommand::InsertNurbsKnot { id, direction, at } => {
            edit_nurbs(doc, *id, |s| nurbs_object::insert_knot(s, *direction, *at))?;
        }
        ProceduralCommand::TrimNurbs { id, spline, direction, hole } => trim_nurbs(doc, *id, *spline, *direction, *hole)?,
        ProceduralCommand::RebuildNurbs { id, degree_u, degree_v, count_u, count_v } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Generator { generator: Generator::Nurbs { surface, trims, .. } } => {
                let rebuilt = surface.rebuild((*degree_u, *degree_v), (*count_u, *count_v)).map_err(|e| EngineError::Invalid(e.to_string()))?;
                // The rebuilt surface runs over 0 to 1 where the old one ran over its own range:
                // each trim's points move by that map (exact for a curve's control points).
                let ((u0, u1), (v0, v1)) = surface.domain();
                let mut moved = Vec::with_capacity(trims.len());
                for t in trims.iter() {
                    let points = t.uv.points().iter().map(|p| glam::DVec3::new((p.x - u0) / (u1 - u0), (p.y - v0) / (v1 - v0), 0.0)).collect();
                    let uv = modelcraft_scene::nurbs_object::NurbsCurve::new(t.uv.degree(), t.uv.knots().to_vec(), points, t.uv.weights().to_vec())
                        .map_err(|e| EngineError::Invalid(e.to_string()))?;
                    moved.push(modelcraft_scene::nurbs_trim::Trim { uv, hole: t.hole });
                }
                *surface = rebuilt;
                *trims = moved;
            }
            _ => return invalid("only a NURBS object can be rebuilt"),
        },
        ProceduralCommand::StitchNurbs { ids, gap } => stitch_nurbs(doc, ids, *gap, out)?,
        ProceduralCommand::BlendNurbs { a, edge_a, b, edge_b, tension } => blend_nurbs(doc, (*a, *edge_a), (*b, *edge_b), *tension, out)?,
        ProceduralCommand::FilletNurbs { a, b, radius, flip_a, flip_b, trim } => fillet_nurbs(doc, (*a, *flip_a), (*b, *flip_b), *radius, *trim, out)?,
        ProceduralCommand::RemoveTrim { id, index } => match &mut doc.scene.edit(*id)?.kind {
            ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } if *index < trims.len() => {
                trims.remove(*index);
            }
            ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } => {
                return invalid(format!("the object has {} trims; there is no trim {index}", trims.len()));
            }
            _ => return invalid("not a NURBS object"),
        },
    }
    Ok(())
}

/// Add the trim of `TrimNurbs` to NURBS object `id`.
fn trim_nurbs(doc: &mut Document, id: ObjectId, spline: ObjectId, direction: Option<[f64; 3]>, hole: bool) -> Result<(), EngineError> {
    use modelcraft_scene::nurbs_object::{NurbsCurve, Surface, project_curve};
    use modelcraft_scene::splines::SplineSource;
    let nurbs = |e: modelcraft_scene::nurbs_object::NurbsError| EngineError::Invalid(e.to_string());
    let surface = match doc.scene.get(id).map(|o| &o.kind) {
        Some(ObjectKind::Generator { generator: Generator::Nurbs { surface, trims, .. } }) => {
            if trims.len() >= modelcraft_scene::nurbs_trim::MAX_TRIMS {
                return invalid(format!("at most {} trims on one surface", modelcraft_scene::nurbs_trim::MAX_TRIMS));
            }
            surface.clone()
        }
        Some(_) => return invalid("only a NURBS object can be trimmed"),
        None => return Err(SceneError::NoObject(id).into()),
    };
    let curve = match doc.scene.get(spline) {
        Some(o) => match &o.kind {
            ObjectKind::Spline { source: SplineSource::Nurbs { curve, .. }, .. } => curve.clone(),
            _ => return invalid(format!("{} is not a NURBS spline; only a closed NURBS spline can trim a surface", o.name)),
        },
        None => return Err(SceneError::NoObject(spline).into()),
    };
    // Both in world space (an affine map keeps the surface's parameters): the curve found in the
    // parameter plane is the surface's own, wherever the object is.
    let (ms, mc) = (doc.scene.world_matrix(id).as_dmat4(), doc.scene.world_matrix(spline).as_dmat4());
    let curve =
        NurbsCurve::new(curve.degree(), curve.knots().to_vec(), curve.points().iter().map(|p| mc.transform_point3(*p)).collect(), curve.weights().to_vec())
            .map_err(nurbs)?;
    let (ku, kv) = surface.knots();
    let placed = Surface::new(
        surface.degrees(),
        (ku.to_vec(), kv.to_vec()),
        surface.counts(),
        surface.points().iter().map(|p| ms.transform_point3(*p)).collect(),
        surface.weights().to_vec(),
    )
    .map_err(nurbs)?;
    let direction = match direction.map(glam::DVec3::from_array) {
        Some(d) if !d.is_finite() || d.length_squared() == 0.0 => return invalid("a projection direction needs a length"),
        d => d,
    };
    let (on, _) = project_curve(&curve, &placed, direction, 0).map_err(nurbs)?;
    let trim = modelcraft_scene::nurbs_trim::trim_of(&surface, on.uv, hole).map_err(|e| EngineError::Invalid(e.to_string()))?;
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } => trims.push(trim),
        _ => return invalid("only a NURBS object can be trimmed"),
    }
    Ok(())
}

/// Replace the surface of NURBS object `id` with `change` of it.
fn edit_nurbs(
    doc: &mut Document,
    id: ObjectId,
    change: impl FnOnce(&nurbs_object::Surface) -> Result<nurbs_object::Surface, nurbs_object::NurbsError>,
) -> Result<(), EngineError> {
    match &mut doc.scene.edit(id)?.kind {
        ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } => {
            *surface = change(surface).map_err(|e| EngineError::Invalid(e.to_string()))?;
            Ok(())
        }
        _ => invalid("not a NURBS object"),
    }
}

/// The meshes a generator made without inputs works on.
fn add_defaults(doc: &mut Document, parent: ObjectId, kind: &str) -> Result<(), EngineError> {
    let add = |doc: &mut Document, name: &str, primitive: Primitive, at: Vec3| -> Result<(), EngineError> {
        let unique = doc.scene.unique_name(name);
        let id = doc.scene.add(unique, ObjectKind::Mesh { source: Source::Primitive { primitive }, steps: vec![] }, Some(parent))?;
        if at != Vec3::ZERO {
            doc.scene.edit(id)?.transform = Transform { translation: at, ..Transform::default() };
        }
        Ok(())
    };
    let cube = Primitive::Cube { size: Vec3::splat(1.0), segments: 1 };
    match kind {
        "connect" => {
            add(doc, "Cube", cube, Vec3::new(-0.75, 0.0, 0.0))?;
            add(doc, "Cube", cube, Vec3::new(0.75, 0.0, 0.0))?;
        }
        "boolean" => {
            add(doc, "Cube", Primitive::Cube { size: Vec3::splat(1.0), segments: 1 }, Vec3::ZERO)?;
            add(doc, "Sphere", Primitive::Sphere { radius: 0.35, segments: 24, rings: 12 }, Vec3::new(0.35, 0.35, 0.35))?;
        }
        "thicken" => add(doc, "Plane", Primitive::Plane { width: 2.0, depth: 2.0, segments: 4 }, Vec3::ZERO)?,
        "fracture" => add(doc, "Cube", Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }, Vec3::ZERO)?,
        // Text makes its own letters, and a NURBS object its own surface.
        "text" | "nurbs_sphere" | "nurbs_cylinder" | "nurbs_torus" | "nurbs_patch" => {}
        "metaballs" => {
            let ball = |r: f32| Primitive::Sphere { radius: r, segments: 16, rings: 8 };
            add(doc, "Ball", ball(0.6), Vec3::new(-0.5, 0.0, 0.0))?;
            add(doc, "Ball", ball(0.5), Vec3::new(0.5, 0.2, 0.0))?;
            add(doc, "Ball", ball(0.4), Vec3::new(0.1, 0.7, 0.2))?;
        }
        "volume" => {
            add(doc, "Cube", Primitive::Cube { size: Vec3::splat(1.2), segments: 1 }, Vec3::ZERO)?;
            add(doc, "Sphere", Primitive::Sphere { radius: 0.5, segments: 24, rings: 12 }, Vec3::new(0.6, 0.6, 0.0))?;
        }
        // Atoms and bonds of a small solid: twelve balls and thirty tubes.
        "wireframe" => match Primitive::default_of("icosahedron") {
            Some(p) => add(doc, "Icosahedron", p, Vec3::ZERO)?,
            None => add(doc, "Sphere", Primitive::Sphere { radius: 1.0, segments: 8, rings: 4 }, Vec3::ZERO)?,
        },
        _ => add(doc, "Sphere", Primitive::Sphere { radius: 1.0, segments: 24, rings: 12 }, Vec3::ZERO)?,
    }
    Ok(())
}

/// The new mesh object of `StitchNurbs`.
fn stitch_nurbs(doc: &mut Document, ids: &[ObjectId], gap: f32, out: &mut Outcome) -> Result<(), EngineError> {
    use modelcraft_scene::Source;
    if ids.len() < 2 {
        return invalid("select at least two surfaces to stitch");
    }
    let mut tolerance = 0.0f32;
    for (i, id) in ids.iter().enumerate() {
        if ids[..i].contains(id) {
            return invalid("a surface is listed twice");
        }
        match doc.scene.get(*id) {
            None => return Err(SceneError::NoObject(*id).into()),
            Some(o) if !o.kind.makes_geometry() => return invalid(format!("{} makes no surface to stitch", o.name)),
            Some(o) => {
                if let ObjectKind::Generator { generator: Generator::Nurbs { tolerance: t, .. } } = &o.kind {
                    tolerance = tolerance.max(*t);
                }
            }
        }
    }
    let gap = if gap.is_finite() && gap > 0.0 { gap } else { (tolerance * 2.0).max(1e-4) };
    let meshes: Vec<(std::sync::Arc<modelcraft_ops::PolyMesh>, glam::Mat4)> =
        ids.iter().map(|id| (doc.eval.evaluate(&doc.scene, *id).mesh, doc.scene.world_matrix(*id))).collect();
    if let Some(i) = meshes.iter().position(|(m, _)| m.face_count() == 0) {
        let name = doc.scene.get(ids[i]).map_or(String::new(), |o| o.name.clone());
        return invalid(format!("{name} has no mesh to stitch"));
    }
    let parts: Vec<(&modelcraft_ops::PolyMesh, glam::Mat4)> = meshes.iter().map(|(m, x)| (m.as_ref(), *x)).collect();
    let mesh = modelcraft_scene::nurbs_stitch::stitch(&parts, gap).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let name = doc.scene.unique_name("Stitched");
    let id = doc.scene.add(name, ObjectKind::Mesh { source: Source::Mesh { mesh: std::sync::Arc::new(mesh) }, steps: vec![] }, None)?;
    for o in ids {
        doc.scene.edit(*o)?.visible = false;
    }
    out.created.push(id);
    Ok(())
}

fn one() -> f64 {
    1.0
}

fn yes() -> bool {
    true
}

/// A NURBS object's surface as placed in the scene (an affine map moves control points exactly).
fn placed_surface(doc: &Document, id: ObjectId) -> Result<modelcraft_scene::nurbs_object::Surface, EngineError> {
    use modelcraft_scene::nurbs_object::Surface;
    let surface = match doc.scene.get(id) {
        Some(o) => match &o.kind {
            ObjectKind::Generator { generator: Generator::Nurbs { surface, .. } } => surface.clone(),
            _ => return invalid(format!("{} is not a NURBS object", o.name)),
        },
        None => return Err(SceneError::NoObject(id).into()),
    };
    let m = doc.scene.world_matrix(id).as_dmat4();
    let (ku, kv) = surface.knots();
    Surface::new(
        surface.degrees(),
        (ku.to_vec(), kv.to_vec()),
        surface.counts(),
        surface.points().iter().map(|p| m.transform_point3(*p)).collect(),
        surface.weights().to_vec(),
    )
    .map_err(|e| EngineError::Invalid(e.to_string()))
}

/// The side of `own` to keep beside a fillet's contact curve on it: of the two points just off
/// the middle of the contact, the one farther from `other` on the ball's side of `other`.
fn kept_side(
    own: &modelcraft_scene::nurbs_object::Surface,
    contact: &[(f64, f64)],
    other: &modelcraft_scene::nurbs_object::Surface,
    other_sign: f64,
) -> (f64, f64) {
    let ((u0, u1), (v0, v1)) = own.domain();
    let mid = contact.len() / 2;
    let (p, q) = (contact[mid.saturating_sub(1)], contact[(mid + 1).min(contact.len() - 1)]);
    let at = contact[mid];
    // Across the contact in the parameters, a fiftieth of the range.
    let (du, dv) = ((q.0 - p.0) / (u1 - u0), (q.1 - p.1) / (v1 - v0));
    let len = (du * du + dv * dv).sqrt().max(1e-30);
    let step = 0.02;
    let side = |s: f64| ((at.0 - dv / len * step * s * (u1 - u0)).clamp(u0, u1), (at.1 + du / len * step * s * (v1 - v0)).clamp(v0, v1));
    let away = |uv: (f64, f64)| {
        let x = own.point(uv.0, uv.1);
        let (ou, ov) = other.closest_param(x);
        (x - other.point(ou, ov)).dot(other.normal(ou, ov)) * other_sign
    };
    let (left, right) = (side(1.0), side(-1.0));
    if away(left) >= away(right) { left } else { right }
}

/// The new NURBS object of `FilletNurbs`, and the trims of its two surfaces.
fn fillet_nurbs(
    doc: &mut Document,
    (a, flip_a): (ObjectId, bool),
    (b, flip_b): (ObjectId, bool),
    radius: f64,
    trim: bool,
    out: &mut Outcome,
) -> Result<(), EngineError> {
    use modelcraft_scene::nurbs_object::{NurbsShape, fillet_surfaces};
    use modelcraft_scene::nurbs_trim::trim_beside;
    if a == b {
        return invalid("a fillet rounds between two different surfaces");
    }
    if !(radius.is_finite() && radius > 0.0) {
        return invalid("a fillet's radius must be above zero");
    }
    let (sa, sb) = (placed_surface(doc, a)?, placed_surface(doc, b)?);
    let fillet = fillet_surfaces(&sa, flip_a, &sb, flip_b, radius).map_err(|e| EngineError::Invalid(e.to_string()))?;
    // Trims first, all or none: each surface keeps the side away from the other.
    let mut cuts = Vec::new();
    if trim {
        let sign = |flip: bool| if flip { -1.0 } else { 1.0 };
        for (id, own, contact, other, other_sign) in [(a, &sa, &fillet.contact_a, &sb, sign(flip_b)), (b, &sb, &fillet.contact_b, &sa, sign(flip_a))] {
            let object = doc.scene.get(id).ok_or(SceneError::NoObject(id))?;
            let name = object.name.clone();
            let trims = match &object.kind {
                ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } => trims.len(),
                _ => return invalid(format!("{name} is not a NURBS object")),
            };
            if doc.scene.is_locked(id) {
                return invalid(format!("{name} is locked; unlock it first, or fillet without trimming"));
            }
            if trims > 0 {
                // Trims nest by outline and hole; one more beside a contact could cut the wrong part.
                out.warnings.push(format!("{name} already has trims, so it was not trimmed back to the fillet"));
                continue;
            }
            let keep = kept_side(own, contact, other, other_sign);
            let cut = trim_beside(own, contact, fillet.closed, keep).map_err(|e| EngineError::Invalid(format!("{name}: {e}")))?;
            cuts.push((id, cut));
        }
    }
    let name = doc.scene.unique_name("NURBS Fillet");
    let generator = Generator::Nurbs { shape: NurbsShape::Fillet, surface: fillet.surface, tolerance: generator::NURBS_TOLERANCE, trims: Vec::new() };
    let id = doc.scene.add(name, ObjectKind::Generator { generator }, None)?;
    out.created.push(id);
    for (target, cut) in cuts {
        if let ObjectKind::Generator { generator: Generator::Nurbs { trims, .. } } = &mut doc.scene.edit(target)?.kind {
            trims.push(cut);
        }
    }
    Ok(())
}

/// The new NURBS object of `BlendNurbs`.
fn blend_nurbs(
    doc: &mut Document,
    (a, edge_a): (ObjectId, Option<modelcraft_scene::nurbs_object::SurfaceEdge>),
    (b, edge_b): (ObjectId, Option<modelcraft_scene::nurbs_object::SurfaceEdge>),
    tension: f64,
    out: &mut Outcome,
) -> Result<(), EngineError> {
    use modelcraft_scene::nurbs_object::{NurbsShape, SurfaceEdge, blend_surfaces};
    if a == b {
        return invalid("a blend joins two different surfaces");
    }
    let (sa, sb) = (placed_surface(doc, a)?, placed_surface(doc, b)?);
    // Unnamed edges: the pair whose middles are closest.
    let middle = |s: &modelcraft_scene::nurbs_object::Surface, e: SurfaceEdge| s.edge_sample(e, 0.5).0;
    let nearest = |fixed_a: Option<SurfaceEdge>, fixed_b: Option<SurfaceEdge>| {
        let mut best = (SurfaceEdge::U0, SurfaceEdge::U0, f64::INFINITY);
        for ea in fixed_a.map_or(SurfaceEdge::ALL.to_vec(), |e| vec![e]) {
            for eb in fixed_b.map_or(SurfaceEdge::ALL.to_vec(), |e| vec![e]) {
                let d = middle(&sa, ea).distance(middle(&sb, eb));
                if d < best.2 {
                    best = (ea, eb, d);
                }
            }
        }
        (best.0, best.1)
    };
    let (edge_a, edge_b) = nearest(edge_a, edge_b);
    let tension = if tension.is_finite() { tension.clamp(0.01, 10.0) } else { 1.0 };
    let surface = blend_surfaces(&sa, edge_a, &sb, edge_b, tension, 48).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let name = doc.scene.unique_name("NURBS Blend");
    let generator = Generator::Nurbs { shape: NurbsShape::Blend, surface, tolerance: generator::NURBS_TOLERANCE, trims: Vec::new() };
    let id = doc.scene.add(name, ObjectKind::Generator { generator }, None)?;
    out.created.push(id);
    Ok(())
}
