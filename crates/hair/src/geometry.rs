//! Hair as polygons: each strand becomes a flat card or a closed tube that follows its points.
//!
//! A card is a strip `width` wide whose face looks away from the surface the strand grows from,
//! the usual way a game-ready groom is built from a few hundred cards. A tube is a ring of
//! `sides` quads around the strand, which is what a sculpted fibre or a printable hair is. The
//! frame along the strand is carried by parallel transport (each point's side vector is the last
//! one with its component along the new tangent removed), so a tube does not twist where the
//! strand curls. Widths run from `root_width` to `tip_width`; UVs run across (u) and along (v)
//! the strand.
//!
//! The face and vertex counts are checked against [`MAX_GEOMETRY_FACES`] before anything is
//! allocated.

use glam::{Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};
use serde::{Deserialize, Serialize};

use crate::{HairError, in_range};

/// Most faces one conversion may make.
pub const MAX_GEOMETRY_FACES: usize = 4_000_000;
/// Most sides of a tube.
pub const MAX_TUBE_SIDES: u32 = 16;
/// Widest strand, in scene units.
pub const MAX_WIDTH: f32 = 1.0e3;

/// The cross-section of a converted strand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StrandShape {
    /// A flat strip facing away from the surface.
    #[default]
    Card,
    /// A closed ring of `sides` quads (3 to [`MAX_TUBE_SIDES`]).
    Tube { sides: u32 },
}

impl StrandShape {
    /// Quads around one segment of a strand.
    pub fn faces_per_segment(&self) -> usize {
        match self {
            StrandShape::Card => 1,
            StrandShape::Tube { sides } => *sides as usize,
        }
    }

    /// Vertices at one point of a strand.
    pub fn vertices_per_point(&self) -> usize {
        match self {
            StrandShape::Card => 2,
            StrandShape::Tube { sides } => *sides as usize,
        }
    }
}

/// How strands become polygons.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeometrySpec {
    pub shape: StrandShape,
    /// Width (a card) or diameter (a tube) at the root, in scene units.
    pub root_width: f32,
    /// The same at the tip. A tip is never narrower than 5 % of the root, so no face collapses.
    pub tip_width: f32,
}

impl Default for GeometrySpec {
    fn default() -> GeometrySpec {
        GeometrySpec { shape: StrandShape::Card, root_width: 0.01, tip_width: 0.004 }
    }
}

impl GeometrySpec {
    pub fn validate(&self) -> Result<(), HairError> {
        in_range("root width", self.root_width, 0.0, MAX_WIDTH)?;
        in_range("tip width", self.tip_width, 0.0, MAX_WIDTH)?;
        if self.root_width <= 0.0 {
            return Err(HairError::OutOfRange { what: "root width", min: 1e-6, max: f64::from(MAX_WIDTH), found: 0.0 });
        }
        if let StrandShape::Tube { sides } = self.shape
            && !(3..=MAX_TUBE_SIDES).contains(&sides)
        {
            return Err(HairError::OutOfRange { what: "tube sides", min: 3.0, max: f64::from(MAX_TUBE_SIDES), found: f64::from(sides) });
        }
        Ok(())
    }

    /// The faces converting `strands` strands of `points_per_strand` points makes.
    pub fn face_count(&self, strands: usize, points_per_strand: usize) -> usize {
        strands.saturating_mul(points_per_strand.saturating_sub(1)).saturating_mul(self.shape.faces_per_segment())
    }

    /// The width at `t` (0 at the root, 1 at the tip).
    pub fn width_at(&self, t: f32) -> f32 {
        let root = self.root_width.max(1e-6);
        let tip = self.tip_width.max(root * 0.05);
        root + (tip - root) * t
    }
}

/// A unit vector at right angles to `v` (which must not be zero).
fn any_perpendicular(v: Vec3) -> Vec3 {
    let other = if v.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    v.cross(other).normalize_or(Vec3::Z)
}

/// The tangent of a strand at point `k`: central differences inside, one-sided at the ends; the
/// previous tangent where the strand has a zero-length stretch.
fn tangent(strand: &[Vec3], k: usize, previous: Vec3) -> Vec3 {
    let a = strand[k.saturating_sub(1)];
    let b = strand[(k + 1).min(strand.len() - 1)];
    (b - a).try_normalize().unwrap_or(previous)
}

/// Turn strands into one polygon mesh.
///
/// `points` holds `normals.len()` strands of `points_per_strand` points each, root first, and
/// `normals` the surface normal at each root (cards face along it; tubes start their ring from
/// it). Non-finite points are refused.
pub fn strands_to_mesh(points: &[Vec3], points_per_strand: usize, normals: &[Vec3], spec: &GeometrySpec) -> Result<PolyMesh, HairError> {
    spec.validate()?;
    let pps = points_per_strand;
    if !(2..=crate::ABSOLUTE_MAX_POINTS_PER_STRAND).contains(&pps) {
        return Err(HairError::OutOfRange { what: "points per strand", min: 2.0, max: crate::ABSOLUTE_MAX_POINTS_PER_STRAND as f64, found: pps as f64 });
    }
    let strands = normals.len();
    if points.len() != strands.saturating_mul(pps) {
        return Err(HairError::LengthMismatch { what: "strand points", expected: strands.saturating_mul(pps), found: points.len() });
    }
    let faces = spec.face_count(strands, pps);
    if faces > MAX_GEOMETRY_FACES {
        return Err(HairError::TooMany { what: "faces", requested: faces, max: MAX_GEOMETRY_FACES });
    }
    if strands == 0 {
        return Err(HairError::NoGuides);
    }
    if points.iter().any(|p| !p.is_finite()) {
        return Err(HairError::NotFinite("a strand point"));
    }
    if normals.iter().any(|n| !n.is_finite()) {
        return Err(HairError::NotFinite("a root normal"));
    }
    let per_point = spec.shape.vertices_per_point();
    let vertex_total = strands.saturating_mul(pps).saturating_mul(per_point);
    let mut positions: Vec<Vec3> = Vec::new();
    positions.try_reserve_exact(vertex_total).map_err(|_| HairError::OutOfMemory(vertex_total.saturating_mul(12)))?;
    let mut polygons: Vec<Polygon> = Vec::new();
    polygons.try_reserve_exact(faces).map_err(|_| HairError::OutOfMemory(faces.saturating_mul(64)))?;
    let last = (pps - 1) as f32;
    for (s, normal) in normals.iter().enumerate() {
        let strand = &points[s * pps..(s + 1) * pps];
        let base = positions.len() as u32;
        let n = normal.try_normalize().unwrap_or(Vec3::Y);
        let mut t = tangent(strand, 0, n);
        // The side vector at the root: across the strand and along the surface.
        let mut side = t.cross(n).try_normalize().unwrap_or_else(|| any_perpendicular(t));
        for (k, p) in strand.iter().enumerate() {
            if k > 0 {
                t = tangent(strand, k, t);
                // Parallel transport: keep the side vector at right angles to the new tangent.
                side = (side - t * side.dot(t)).try_normalize().unwrap_or_else(|| any_perpendicular(t));
            }
            let half = spec.width_at(k as f32 / last) * 0.5;
            match spec.shape {
                StrandShape::Card => {
                    positions.push(*p - side * half);
                    positions.push(*p + side * half);
                }
                StrandShape::Tube { sides } => {
                    let bin = t.cross(side);
                    for j in 0..sides {
                        let a = std::f32::consts::TAU * j as f32 / sides as f32;
                        positions.push(*p + (side * a.cos() + bin * a.sin()) * half);
                    }
                }
            }
        }
        let pp = per_point as u32;
        for k in 0..(pps - 1) as u32 {
            let (v0, v1) = (k as f32 / last, (k + 1) as f32 / last);
            let row = base + k * pp;
            let next = row + pp;
            match spec.shape {
                StrandShape::Card => polygons.push(Polygon::with_uvs(
                    vec![row, row + 1, next + 1, next],
                    vec![Vec2::new(0.0, v0), Vec2::new(1.0, v0), Vec2::new(1.0, v1), Vec2::new(0.0, v1)],
                )),
                StrandShape::Tube { sides } => {
                    for j in 0..sides {
                        let j1 = (j + 1) % sides;
                        let (u0, u1) = (j as f32 / sides as f32, (j + 1) as f32 / sides as f32);
                        polygons.push(Polygon::with_uvs(
                            vec![row + j, row + j1, next + j1, next + j],
                            vec![Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)],
                        ));
                    }
                }
            }
        }
    }
    PolyMesh::build(positions, polygons).map(|(m, _)| m).map_err(|e| HairError::Simulation(e.to_string()))
}
