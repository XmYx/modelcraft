//! Procedural generators: objects that make one mesh from the meshes inside them (connect,
//! thicken, reduce, boolean, fracture, metaballs, volume, wireframe), or from settings alone (text,
//! NURBS surfaces). Each is data with a [`Generator::run`] that turns the evaluated
//! inputs (in the generator's space) into one mesh; the evaluator re-runs it whenever an input or
//! a setting changes, so the result stays live.

use glam::Mat4;
use modelcraft_ops::boolean::{self, BoolOp};
use modelcraft_ops::cap_bevel::CapBevel;
use modelcraft_ops::thicken::{self, Direction};
use modelcraft_ops::{OpError, OpResult, PolyMesh, connect, decimate, fracture, implicit, wireframe};
use serde::{Deserialize, Serialize};

use crate::nurbs_object::{self, NurbsShape};

/// Most characters in a text object (the text crate's own limit).
pub const MAX_TEXT: usize = modelcraft_text::MAX_CHARS;

/// How lines of text sit against each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextAlign {
    pub const ALL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
    pub fn name(self) -> &'static str {
        match self {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
        }
    }
    pub(crate) fn layout(self) -> modelcraft_text::Align {
        match self {
            TextAlign::Left => modelcraft_text::Align::Left,
            TextAlign::Center => modelcraft_text::Align::Center,
            TextAlign::Right => modelcraft_text::Align::Right,
        }
    }
}

fn one() -> f32 {
    1.0
}

/// What a generator makes and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "gen", rename_all = "snake_case")]
pub enum Generator {
    /// Joins every mesh child into one mesh; `weld` merges points closer than that.
    Connect {
        #[serde(default)]
        weld: f32,
    },
    /// Gives its first mesh child a wall `amount` thick, an open sheet becoming a closed solid.
    Thicken {
        amount: f32,
        #[serde(default)]
        direction: Direction,
    },
    /// Keeps about `ratio` of the triangles of its first mesh child, live.
    Reduce { ratio: f32 },
    /// The first mesh child combined with each of the others in turn.
    Boolean { op: BoolOp },
    /// The first mesh child broken into `pieces` closed pieces around seeded points inside it
    /// (Voronoi cells), `gap` apart, each piece its own patch.
    Fracture {
        pieces: u32,
        #[serde(default)]
        seed: u32,
        #[serde(default)]
        gap: f32,
        /// Seed the pieces at the points of the second object inside (its vertices: a mesh, a
        /// scatter or anything that makes geometry) instead of at random.
        #[serde(default, skip_serializing_if = "is_false")]
        from_points: bool,
    },
    /// Solid letters in a registered font (empty: the default face), `depth` thick, one patch
    /// per letter, on the XY plane. Sizes are in scene units; the spacing numbers add to the
    /// font's own.
    Text {
        text: String,
        #[serde(default)]
        font: String,
        size: f32,
        depth: f32,
        #[serde(default)]
        letter_spacing: f32,
        #[serde(default = "one")]
        line_spacing: f32,
        #[serde(default)]
        align: TextAlign,
        /// A bevel on the letters' faces (start: the back, end: the front); width 0 is none.
        #[serde(default)]
        bevel: CapBevel,
    },
    /// Every mesh child is a ball (its bounding size) whose influence adds to its neighbours';
    /// the surface is where the sum reaches `threshold`. `cell` is the grid spacing (0: about
    /// a fiftieth of the size).
    Metaballs {
        threshold: f32,
        #[serde(default)]
        cell: f32,
    },
    /// The mesh children as solids: the first, then each other one added, cut or intersected
    /// (`blend`), with a rounded join `smooth` wide, meshed on a grid of `cell` (0: automatic).
    Volume {
        #[serde(default)]
        blend: modelcraft_ops::implicit::Blend,
        #[serde(default)]
        smooth: f32,
        #[serde(default)]
        cell: f32,
    },
    /// A ball on every point of the first mesh child ("atoms", `atom_radius`) and a tube along
    /// every edge ("bonds", `bond_radius`), each with `sides` sides; balls are patch 0, tubes 1.
    Wireframe {
        atom_radius: f32,
        bond_radius: f32,
        sides: u32,
        #[serde(default = "yes")]
        atoms: bool,
        #[serde(default = "yes")]
        bonds: bool,
    },
    /// A NURBS surface (control points, weights, knots; checked when read), made as `shape` and
    /// meshed within `tolerance` scene units of the exact surface.
    Nurbs {
        #[serde(default)]
        shape: NurbsShape,
        surface: modelcraft_nurbs::Surface,
        tolerance: f32,
        /// Closed curves in the surface's parameters that cut it (outlines kept, holes cut).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trims: Vec<crate::nurbs_trim::Trim>,
    },
}

fn yes() -> bool {
    true
}

/// Most meshes one boolean folds together (each fold is a whole boolean).
pub const MAX_BOOLEAN_INPUTS: usize = 16;

fn is_false(v: &bool) -> bool {
    !*v
}

/// The generator names, in menu order.
pub const KINDS: &[&str] = &[
    "connect",
    "thicken",
    "reduce",
    "boolean",
    "fracture",
    "text",
    "metaballs",
    "volume",
    "wireframe",
    "nurbs_sphere",
    "nurbs_cylinder",
    "nurbs_torus",
    "nurbs_patch",
];

/// The tolerance a new NURBS object is meshed to.
pub const NURBS_TOLERANCE: f32 = 0.002;

impl Generator {
    pub fn default_of(kind: &str) -> Option<Generator> {
        Some(match kind {
            "connect" => Generator::Connect { weld: 0.0 },
            "thicken" => Generator::Thicken { amount: 0.2, direction: Direction::Both },
            "reduce" => Generator::Reduce { ratio: 0.5 },
            "boolean" => Generator::Boolean { op: BoolOp::Subtract },
            "fracture" => Generator::Fracture { pieces: 12, seed: 1, gap: 0.0, from_points: false },
            "text" => Generator::Text {
                text: "Text".into(),
                font: String::new(),
                size: 1.0,
                depth: 0.25,
                letter_spacing: 0.0,
                line_spacing: 1.0,
                align: TextAlign::Center,
                bevel: CapBevel::default(),
            },
            "metaballs" => Generator::Metaballs { threshold: 0.3, cell: 0.0 },
            "volume" => Generator::Volume { blend: modelcraft_ops::implicit::Blend::Union, smooth: 0.2, cell: 0.0 },
            "wireframe" => Generator::Wireframe { atom_radius: 0.05, bond_radius: 0.02, sides: 8, atoms: true, bonds: true },
            _ => {
                let shape = NurbsShape::from_kind(kind)?;
                Generator::Nurbs { shape, surface: shape.surface().ok()?, tolerance: NURBS_TOLERANCE, trims: Vec::new() }
            }
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Generator::Connect { .. } => "connect",
            Generator::Thicken { .. } => "thicken",
            Generator::Reduce { .. } => "reduce",
            Generator::Boolean { .. } => "boolean",
            Generator::Fracture { .. } => "fracture",
            Generator::Text { .. } => "text",
            Generator::Metaballs { .. } => "metaballs",
            Generator::Volume { .. } => "volume",
            Generator::Wireframe { .. } => "wireframe",
            Generator::Nurbs { shape, .. } => shape.kind(),
        }
    }

    /// The name shown for the object kind.
    pub fn type_name(&self) -> &'static str {
        match self {
            Generator::Connect { .. } => "Connect",
            Generator::Thicken { .. } => "Thicken",
            Generator::Reduce { .. } => "Reduce",
            Generator::Boolean { .. } => "Boolean",
            Generator::Fracture { .. } => "Fracture",
            Generator::Text { .. } => "Text",
            Generator::Metaballs { .. } => "Metaballs",
            Generator::Volume { .. } => "Volume",
            Generator::Wireframe { .. } => "Wireframe",
            Generator::Nurbs { shape, .. } => match shape {
                NurbsShape::Sphere => "NURBS Sphere",
                NurbsShape::Cylinder => "NURBS Cylinder",
                NurbsShape::Torus => "NURBS Torus",
                NurbsShape::Patch => "NURBS Patch",
                NurbsShape::Blend => "NURBS Blend",
                NurbsShape::Fillet => "NURBS Fillet",
            },
        }
    }

    /// Whether every mesh child is an input (rather than only the first).
    pub fn takes_many(&self) -> bool {
        matches!(self, Generator::Connect { .. } | Generator::Boolean { .. } | Generator::Metaballs { .. } | Generator::Volume { .. })
    }

    /// Whether the generator works on meshes inside it (text makes its own).
    pub fn needs_mesh(&self) -> bool {
        !matches!(self, Generator::Text { .. } | Generator::Nurbs { .. })
    }

    /// Clamp every number into its safe range (a number that is not finite becomes the neutral one).
    pub fn sanitized(&self) -> Generator {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        match self {
            Generator::Connect { weld } => Generator::Connect { weld: finite(*weld, 0.0).clamp(0.0, 1_000.0) },
            Generator::Thicken { amount, direction } => {
                Generator::Thicken { amount: finite(*amount, 0.2).abs().clamp(thicken::MIN_AMOUNT, thicken::MAX_AMOUNT), direction: *direction }
            }
            Generator::Reduce { ratio } => Generator::Reduce { ratio: finite(*ratio, 0.5).clamp(0.0, 1.0) },
            Generator::Boolean { op } => Generator::Boolean { op: *op },
            Generator::Fracture { pieces, seed, gap, from_points } => Generator::Fracture {
                pieces: (*pieces).clamp(1, fracture::MAX_PIECES),
                seed: *seed,
                gap: finite(*gap, 0.0).clamp(0.0, 1_000.0),
                from_points: *from_points,
            },
            Generator::Text { text, font, size, depth, letter_spacing, line_spacing, align, bevel } => Generator::Text {
                text: text.chars().take(MAX_TEXT).collect(),
                font: font.chars().take(256).collect(),
                size: finite(*size, 1.0).abs().clamp(1e-3, 10_000.0),
                depth: finite(*depth, 0.25).abs().clamp(1e-4, 10_000.0),
                letter_spacing: finite(*letter_spacing, 0.0).clamp(-10_000.0, 10_000.0),
                line_spacing: finite(*line_spacing, 1.0).clamp(0.0, 100.0),
                align: *align,
                bevel: bevel.sanitized(),
            },
            Generator::Metaballs { threshold, cell } => {
                Generator::Metaballs { threshold: finite(*threshold, 0.3).clamp(0.01, 0.99), cell: finite(*cell, 0.0).clamp(0.0, 1e4) }
            }
            Generator::Volume { blend, smooth, cell } => {
                Generator::Volume { blend: *blend, smooth: finite(*smooth, 0.0).clamp(0.0, 1e4), cell: finite(*cell, 0.0).clamp(0.0, 1e4) }
            }
            Generator::Wireframe { atom_radius, bond_radius, sides, atoms, bonds } => Generator::Wireframe {
                atom_radius: finite(*atom_radius, 0.05).abs().clamp(0.0, 1e4),
                bond_radius: finite(*bond_radius, 0.02).abs().clamp(0.0, 1e4),
                sides: (*sides).clamp(wireframe::MIN_SIDES, wireframe::MAX_SIDES),
                atoms: *atoms,
                bonds: *bonds,
            },
            Generator::Nurbs { shape, surface, tolerance, trims } => Generator::Nurbs {
                shape: *shape,
                surface: surface.clone(),
                tolerance: finite(*tolerance, NURBS_TOLERANCE).abs().clamp(nurbs_object::TOLERANCE_RANGE.0, nurbs_object::TOLERANCE_RANGE.1),
                trims: trims.iter().take(crate::nurbs_trim::MAX_TRIMS).cloned().collect(),
            },
        }
    }

    /// The mesh the generator makes from `inputs` (each already placed in the generator's space),
    /// with notes about what it could not do.
    pub fn run_noted(&self, inputs: &[PolyMesh]) -> Result<(PolyMesh, Vec<String>), OpError> {
        let first = || inputs.first().ok_or_else(|| OpError::Invalid("needs a mesh inside it".into()));
        match self.sanitized() {
            Generator::Connect { weld } => {
                first()?;
                let parts: Vec<(&PolyMesh, Mat4)> = inputs.iter().map(|m| (m, Mat4::IDENTITY)).collect();
                connect::connect(&parts, weld).map(|m| (m, Vec::new()))
            }
            Generator::Thicken { amount, direction } => thicken::thicken(first()?, amount, direction).map(|m| (m, Vec::new())),
            Generator::Reduce { ratio } => decimate::decimate(first()?, ratio).map(|m| (m, Vec::new())),
            Generator::Fracture { gap, from_points: true, .. } => {
                let Some(points) = inputs.get(1) else {
                    return Err(OpError::Invalid("put a second object inside: its points seed the pieces".into()));
                };
                let (m, made) = fracture::fracture_at(first()?, points.positions(), gap)?;
                let given = points.vertex_count();
                let notes = if made < given.min(fracture::MAX_PIECES as usize) {
                    vec![format!("{made} pieces from {given} points: the others fell outside the mesh or past the {} cap", fracture::MAX_PIECES)]
                } else {
                    Vec::new()
                };
                Ok((m, notes))
            }
            Generator::Fracture { pieces, seed, gap, .. } => {
                let (m, made) = fracture::fracture(first()?, pieces, seed, gap)?;
                let notes =
                    if made < pieces as usize { vec![format!("{made} of {pieces} pieces: the other seeds found no room inside the mesh")] } else { Vec::new() };
                Ok((m, notes))
            }
            Generator::Boolean { op } => {
                let mut acc = first()?.clone();
                if inputs.len() < 2 {
                    return Err(OpError::Invalid("a boolean needs two meshes inside it".into()));
                }
                if inputs.len() > MAX_BOOLEAN_INPUTS {
                    return Err(OpError::Invalid(format!("a boolean combines at most {MAX_BOOLEAN_INPUTS} meshes")));
                }
                let mut notes = Vec::new();
                for b in &inputs[1..] {
                    let is_open = |m: &PolyMesh| (0..m.edge_count() as u32).any(|e| m.is_boundary_edge(e));
                    // An open mesh cuts (or is trimmed): an open cutter stands for the side its
                    // normals point to, an open first mesh keeps its open edges.
                    let (m, attempt) = if is_open(&acc) || is_open(b) {
                        let r = boolean::combine_open(&acc, b, op.into(), true, &boolean::Limits::interactive())?;
                        (r.mesh, r.attempt)
                    } else {
                        let (m, stats) = boolean::combine_with(&acc, b, op, &boolean::Limits::interactive())?;
                        (m, stats.attempt)
                    };
                    if attempt > 0 && notes.is_empty() {
                        notes.push(
                            "some faces of the two meshes lie in one plane; the second was moved by a hair to resolve them, so the result is not exact"
                                .to_string(),
                        );
                    }
                    acc = m;
                }
                Ok((acc, notes))
            }
            Generator::Text { text, font, size, depth, letter_spacing, line_spacing, align, bevel } => {
                text_mesh(&text, &font, size, modelcraft_text::ExtrudeStyle { depth, bevel, ..Default::default() }, letter_spacing, line_spacing, align)
            }
            Generator::Metaballs { threshold, cell } => {
                first()?;
                // A lone ball's surface sits where (1 - q)³ = threshold, q the squared share of its
                // reach: make the reach such that a lone sphere keeps its own size.
                let shrink = (1.0 - threshold.cbrt()).max(1e-3).sqrt();
                let balls: Vec<implicit::Ball> = inputs
                    .iter()
                    .filter(|m| m.vertex_count() > 0)
                    .map(|m| {
                        let (lo, hi) = m.bounds();
                        implicit::Ball { center: (lo + hi) * 0.5, radius: (hi - lo).max_element() * 0.5 / shrink }
                    })
                    .collect();
                let cell = auto_cell(cell, inputs);
                let (mesh, used) = implicit::metaballs(&balls, threshold, cell)?;
                Ok((mesh, coarsened(cell, used)))
            }
            Generator::Volume { blend, smooth, cell } => {
                first()?;
                let parts: Vec<(&PolyMesh, implicit::Blend)> =
                    inputs.iter().enumerate().map(|(i, m)| (m, if i == 0 { implicit::Blend::Union } else { blend })).collect();
                let cell = auto_cell(cell, inputs);
                let (mesh, used) = implicit::volume(&parts, smooth, cell)?;
                Ok((mesh, coarsened(cell, used)))
            }
            Generator::Wireframe { atom_radius, bond_radius, sides, atoms, bonds } => {
                wireframe::wireframe(first()?, &wireframe::Wireframe { atom_radius, bond_radius, sides, atoms, bonds }).map(|m| (m, Vec::new()))
            }
            Generator::Nurbs { surface, tolerance, trims, .. } => crate::nurbs_trim::tessellate_trimmed(&surface, &trims, tolerance),
        }
    }

    /// [`Generator::run_noted`] without the notes.
    pub fn run(&self, inputs: &[PolyMesh]) -> OpResult {
        self.run_noted(inputs).map(|(m, _)| m)
    }
}

/// The solid letters of a text generator, with a note naming the characters the font lacks.
fn text_mesh(
    text: &str,
    font: &str,
    size: f32,
    extrude: modelcraft_text::ExtrudeStyle,
    letter_spacing: f32,
    line_spacing: f32,
    align: TextAlign,
) -> Result<(PolyMesh, Vec<String>), OpError> {
    let err = |e: modelcraft_text::TextError| OpError::Invalid(e.to_string());
    let name = if font.is_empty() {
        modelcraft_text::fonts::default_name().ok_or_else(|| OpError::Invalid("no font is available for text".into()))?
    } else {
        font.to_string()
    };
    if text.trim().is_empty() {
        return Ok((PolyMesh::default(), vec!["the text is empty".to_string()]));
    }
    let style = modelcraft_text::TextStyle { size, letter_spacing, line_spacing, align: align.layout() };
    let layout = modelcraft_text::layout(&name, text, &style).map_err(err)?;
    let (mesh, mut notes) = modelcraft_text::extrude_noted(&layout, size, &extrude).map_err(err)?;
    if !layout.missing.is_empty() {
        let shown: String = layout.missing.iter().take(16).collect();
        notes.push(format!("the font {name:?} has no letter for {shown:?}; those are left out"));
    }
    Ok((mesh, notes))
}

/// The grid spacing to use: the one asked for, or about a fiftieth of the inputs' size.
fn auto_cell(cell: f32, inputs: &[PolyMesh]) -> f32 {
    if cell > 0.0 {
        return cell;
    }
    let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
    for m in inputs.iter().filter(|m| m.vertex_count() > 0) {
        let (a, b) = m.bounds();
        lo = lo.min(a);
        hi = hi.max(b);
    }
    if lo.x > hi.x { 0.1 } else { ((hi - lo).max_element() / 50.0).max(1e-4) }
}

/// A note when the grid had to be coarser than asked.
fn coarsened(asked: f32, used: f32) -> Vec<String> {
    if used > asked * 1.01 { vec![format!("the grid was coarsened to a cell of {used:.4} to stay within the sample limit")] } else { Vec::new() }
}

/// One part of a boolean whose parts each have a role ([`boolean_parts`]).
pub struct BoolPart<'a> {
    pub mesh: &'a PolyMesh,
    pub role: BoolOp,
    /// The part's name, for messages.
    pub name: &'a str,
}

/// A boolean of parts that each say what they do: the first part that adds is the base, and every
/// other part, in order, is added to, cut from or intersected with what has been made so far.
/// Parts with no faces are left out (with a note). A part that is not a closed surface is
/// refused with its name, and so is a set with no part that adds.
pub fn boolean_parts(parts: &[BoolPart<'_>]) -> Result<(PolyMesh, Vec<String>), OpError> {
    if parts.len() > MAX_BOOLEAN_INPUTS {
        return Err(OpError::Invalid(format!("a boolean combines at most {MAX_BOOLEAN_INPUTS} meshes")));
    }
    let mut notes = Vec::new();
    let mut used: Vec<&BoolPart<'_>> = Vec::with_capacity(parts.len());
    for p in parts {
        if p.mesh.face_count() == 0 {
            notes.push(format!("{} has no faces and is left out", p.name));
            continue;
        }
        if (0..p.mesh.edge_count() as u32).any(|e| p.mesh.is_boundary_edge(e)) {
            return Err(OpError::Invalid(format!("{} is not a closed surface: a boolean part needs one (close its holes first, or leave it out)", p.name)));
        }
        used.push(p);
    }
    let Some(base) = used.iter().position(|p| p.role == BoolOp::Union) else {
        return Err(OpError::Invalid("a boolean of parts needs at least one part that adds (Union)".into()));
    };
    let mut acc = used[base].mesh.clone();
    for (i, p) in used.iter().enumerate() {
        if i == base {
            continue;
        }
        // Nothing is left (an intersection that missed): only a part that adds brings something back.
        if acc.face_count() == 0 {
            if p.role == BoolOp::Union {
                acc = p.mesh.clone();
            }
            continue;
        }
        let (m, stats) = boolean::combine_with(&acc, p.mesh, p.role, &boolean::Limits::interactive())?;
        if stats.attempt > 0 && !notes.iter().any(|n| n.contains("in one plane")) {
            notes
                .push(format!("some faces of {} lie in one plane with the others; it was moved by a hair to resolve them, so the result is not exact", p.name));
        }
        acc = m;
    }
    Ok((acc, notes))
}
