//! Procedural generators: objects that make one mesh from the meshes inside them (connect,
//! thicken, reduce, boolean). Each is data with a [`Generator::run`] that turns the evaluated
//! inputs (in the generator's space) into one mesh; the evaluator re-runs it whenever an input or
//! a setting changes, so the result stays live.

use glam::Mat4;
use modelcraft_ops::boolean::{self, BoolOp};
use modelcraft_ops::thicken::{self, Direction};
use modelcraft_ops::{OpError, OpResult, PolyMesh, connect, decimate, implicit};
use serde::{Deserialize, Serialize};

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
}

/// Most meshes one boolean folds together (each fold is a whole boolean).
pub const MAX_BOOLEAN_INPUTS: usize = 16;

/// The generator names, in menu order.
pub const KINDS: &[&str] = &["connect", "thicken", "reduce", "boolean", "metaballs", "volume"];

impl Generator {
    pub fn default_of(kind: &str) -> Option<Generator> {
        Some(match kind {
            "connect" => Generator::Connect { weld: 0.0 },
            "thicken" => Generator::Thicken { amount: 0.2, direction: Direction::Both },
            "reduce" => Generator::Reduce { ratio: 0.5 },
            "boolean" => Generator::Boolean { op: BoolOp::Subtract },
            "metaballs" => Generator::Metaballs { threshold: 0.3, cell: 0.0 },
            "volume" => Generator::Volume { blend: modelcraft_ops::implicit::Blend::Union, smooth: 0.2, cell: 0.0 },
            _ => return None,
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Generator::Connect { .. } => "connect",
            Generator::Thicken { .. } => "thicken",
            Generator::Reduce { .. } => "reduce",
            Generator::Boolean { .. } => "boolean",
            Generator::Metaballs { .. } => "metaballs",
            Generator::Volume { .. } => "volume",
        }
    }

    /// The name shown for the object kind.
    pub fn type_name(&self) -> &'static str {
        match self {
            Generator::Connect { .. } => "Connect",
            Generator::Thicken { .. } => "Thicken",
            Generator::Reduce { .. } => "Reduce",
            Generator::Boolean { .. } => "Boolean",
            Generator::Metaballs { .. } => "Metaballs",
            Generator::Volume { .. } => "Volume",
        }
    }

    /// Whether every mesh child is an input (rather than only the first).
    pub fn takes_many(&self) -> bool {
        matches!(self, Generator::Connect { .. } | Generator::Boolean { .. } | Generator::Metaballs { .. } | Generator::Volume { .. })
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
            Generator::Metaballs { threshold, cell } => {
                Generator::Metaballs { threshold: finite(*threshold, 0.3).clamp(0.01, 0.99), cell: finite(*cell, 0.0).clamp(0.0, 1e4) }
            }
            Generator::Volume { blend, smooth, cell } => {
                Generator::Volume { blend: *blend, smooth: finite(*smooth, 0.0).clamp(0.0, 1e4), cell: finite(*cell, 0.0).clamp(0.0, 1e4) }
            }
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
                    let (m, stats) = boolean::combine_with(&acc, b, op, &boolean::Limits::interactive())?;
                    if stats.attempt > 0 && notes.is_empty() {
                        notes.push(
                            "some faces of the two meshes lie in one plane; the second was moved by a hair to resolve them, so the result is not exact"
                                .to_string(),
                        );
                    }
                    acc = m;
                }
                Ok((acc, notes))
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
        }
    }

    /// [`Generator::run_noted`] without the notes.
    pub fn run(&self, inputs: &[PolyMesh]) -> OpResult {
        self.run_noted(inputs).map(|(m, _)| m)
    }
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
