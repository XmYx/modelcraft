//! Brushes that add geometry: insert a copy of a part on the surface, or lay a tube along a
//! stroke.
//!
//! A [`Part`] is a closed or open triangle mesh. The built-in parts ([`PartShape`]) are made
//! here in code and fit a box of side 1 around the origin, with +Y as their up direction; any
//! other mesh is brought to the same size by [`Part::from_mesh`]. [`Placement`] stands a part on
//! the surface: its +Y along the surface normal, turned about it, scaled and lifted.
//! [`tube`] sweeps rings along a smoothed stroke, with the radius following the pressure.
//!
//! [`SculptMesh::add_geometry`] appends the result (and its symmetry copies) to the mesh being
//! sculpted as new shells in a new patch, through the same topology record live detail uses,
//! so undo, redo and the journal treat it like any other stroke.

use glam::{Mat4, Quat, Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};
use serde::{Deserialize, Serialize};

use crate::brush::Symmetry;
use crate::live::{MAX_LIVE_TRIANGLES, TopoChange};
use crate::{SculptMesh, StrokeUndo};

/// Most triangles one part may have.
pub const MAX_PART_TRIANGLES: usize = 2_000_000;
/// Most points a tube stroke keeps.
pub const MAX_TUBE_POINTS: usize = crate::stroke::MAX_CURVE_POINTS;
/// Most rings along one tube.
pub const MAX_TUBE_RINGS: usize = 8192;
/// Fewest and most corners around a tube.
pub const MIN_TUBE_SEGMENTS: u32 = 3;
pub const MAX_TUBE_SEGMENTS: u32 = 64;
/// A part or a tube is never larger than this many times the size of the mesh it goes on.
pub const MAX_SIZE_PER_MESH: f32 = 10.0;
/// Nor smaller than this.
pub const MIN_SIZE: f32 = 1e-5;
/// Line pieces between two stroke points while smoothing a tube's path.
const SUBSTEPS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InsertError {
    #[error("the numbers must be finite")]
    NotFinite,
    #[error("the surface direction must be a direction")]
    BadNormal,
    #[error("the part has no triangles")]
    Empty,
    #[error("the stroke is too short for a tube")]
    TooShort,
    #[error("the stroke has more than {MAX_TUBE_POINTS} points")]
    TooManyPoints,
    #[error("too many triangles: {0} (a part may have {MAX_PART_TRIANGLES}, a sculpt {MAX_LIVE_TRIANGLES})")]
    TooLarge(usize),
    #[error("show everything before adding geometry")]
    Hidden,
    #[error("finish the stroke first")]
    InStroke,
    #[error("the part's topology cannot be used: {0}")]
    Topology(String),
}

/// The built-in parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartShape {
    #[default]
    Sphere,
    Cube,
    Cylinder,
    Torus,
    /// A flat ring with a square cross-section.
    Ring,
}

impl PartShape {
    pub const ALL: [PartShape; 5] = [PartShape::Sphere, PartShape::Cube, PartShape::Cylinder, PartShape::Torus, PartShape::Ring];

    pub fn label(self) -> &'static str {
        match self {
            PartShape::Sphere => "Sphere",
            PartShape::Cube => "Cube",
            PartShape::Cylinder => "Cylinder",
            PartShape::Torus => "Torus",
            PartShape::Ring => "Ring",
        }
    }
}

/// Triangles to add, in some space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub positions: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
}

/// Rings of the same corner count joined into a surface: quads between neighbouring rings
/// (and between the last and the first when `wrap`), fans to `caps` at the two ends.
fn rings_mesh(rings: &[Vec<Vec3>], caps: (Option<Vec3>, Option<Vec3>), wrap: bool) -> Part {
    let s = rings.first().map_or(0, Vec::len);
    let mut part = Part::default();
    if s < 3 || rings.iter().any(|r| r.len() != s) {
        return part;
    }
    for r in rings {
        part.positions.extend_from_slice(r);
    }
    let k = rings.len();
    let at = |ring: usize, j: usize| (ring * s + j % s) as u32;
    let spans = if wrap { k } else { k.saturating_sub(1) };
    for ring in 0..spans {
        let next = (ring + 1) % k;
        for j in 0..s {
            let (a, b, c, d) = (at(ring, j), at(ring, j + 1), at(next, j + 1), at(next, j));
            part.tris.push([a, b, c]);
            part.tris.push([a, c, d]);
        }
    }
    if let Some(c) = caps.0 {
        let ci = part.positions.len() as u32;
        part.positions.push(c);
        for j in 0..s {
            part.tris.push([ci, at(0, j + 1), at(0, j)]);
        }
    }
    if let Some(c) = caps.1 {
        let ci = part.positions.len() as u32;
        part.positions.push(c);
        let last = k - 1;
        for j in 0..s {
            part.tris.push([ci, at(last, j), at(last, j + 1)]);
        }
    }
    part
}

/// A ring of `s` points around the Y axis at height `y`.
fn flat_ring(s: usize, y: f32, r: f32) -> Vec<Vec3> {
    (0..s)
        .map(|j| {
            let a = std::f32::consts::TAU * j as f32 / s as f32;
            Vec3::new(r * a.cos(), y, r * a.sin())
        })
        .collect()
}

/// A torus lying in the XZ plane: `major` to the middle of the tube, `minor` its radius,
/// `u` corners around and `v` around the tube, the tube's corners turned by `twist`.
fn torus(major: f32, minor: f32, u: usize, v: usize, twist: f32) -> Part {
    let rings: Vec<Vec<Vec3>> = (0..u)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / u as f32;
            let out = Vec3::new(a.cos(), 0.0, a.sin());
            (0..v)
                .map(|j| {
                    let b = std::f32::consts::TAU * j as f32 / v as f32 + twist;
                    out * (major + minor * b.cos()) + Vec3::Y * (minor * b.sin())
                })
                .collect()
        })
        .collect();
    rings_mesh(&rings, (None, None), true)
}

/// Signed volume of a closed triangle mesh (six times it, to be exact).
fn signed_volume(positions: &[Vec3], tris: &[[u32; 3]]) -> f32 {
    let p = |i: u32| positions.get(i as usize).copied().unwrap_or_default();
    tris.iter().map(|[a, b, c]| p(*a).dot(p(*b).cross(p(*c)))).sum()
}

impl Part {
    /// A built-in part, made in code: it fits a box of side 1 around the origin, +Y up.
    pub fn builtin(shape: PartShape) -> Part {
        let mut part = match shape {
            PartShape::Sphere => {
                let (stacks, slices) = (12usize, 24usize);
                let rings: Vec<Vec<Vec3>> = (1..stacks)
                    .map(|i| {
                        let phi = std::f32::consts::PI * i as f32 / stacks as f32;
                        flat_ring(slices, -0.5 * phi.cos(), 0.5 * phi.sin())
                    })
                    .collect();
                rings_mesh(&rings, (Some(Vec3::new(0.0, -0.5, 0.0)), Some(Vec3::new(0.0, 0.5, 0.0))), false)
            }
            PartShape::Cylinder => {
                let rings = vec![flat_ring(24, -0.5, 0.5), flat_ring(24, 0.5, 0.5)];
                rings_mesh(&rings, (Some(Vec3::new(0.0, -0.5, 0.0)), Some(Vec3::new(0.0, 0.5, 0.0))), false)
            }
            PartShape::Cube => {
                let positions = (0..8u32).map(|i| Vec3::new((i & 1) as f32 - 0.5, ((i >> 1) & 1) as f32 - 0.5, ((i >> 2) & 1) as f32 - 0.5)).collect();
                let quads: [[u32; 4]; 6] = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
                let tris = quads.iter().flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]]).collect();
                Part { positions, tris }
            }
            PartShape::Torus => torus(0.35, 0.15, 32, 12, 0.0),
            PartShape::Ring => torus(0.4, 0.1 * std::f32::consts::SQRT_2, 32, 4, std::f32::consts::FRAC_PI_4),
        };
        part.orient_outward();
        part
    }

    /// Any mesh as a part: triangulated, centred on its box and scaled so its longest side is 1.
    pub fn from_mesh(mesh: &PolyMesh) -> Result<Part, InsertError> {
        let (tris, _) = mesh.triangulate();
        if tris.is_empty() {
            return Err(InsertError::Empty);
        }
        if tris.len() > MAX_PART_TRIANGLES {
            return Err(InsertError::TooLarge(tris.len()));
        }
        let positions = mesh.positions();
        if positions.iter().any(|p| !p.is_finite()) {
            return Err(InsertError::NotFinite);
        }
        let (lo, hi) = positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let side = (hi - lo).max_element();
        if !(side.is_finite() && side > 0.0) {
            return Err(InsertError::Empty);
        }
        let mid = (lo + hi) * 0.5;
        Ok(Part { positions: positions.iter().map(|p| (*p - mid) / side).collect(), tris })
    }

    /// Turn every triangle around when the closed part's volume comes out negative.
    fn orient_outward(&mut self) {
        if signed_volume(&self.positions, &self.tris) < 0.0 {
            for t in &mut self.tris {
                t.swap(1, 2);
            }
        }
    }

    /// The part moved by `m` (winding kept facing out when `m` mirrors).
    pub fn transformed(&self, m: Mat4) -> Part {
        let flip = m.determinant() < 0.0;
        Part {
            positions: self.positions.iter().map(|p| m.transform_point3(*p)).collect(),
            tris: self.tris.iter().map(|[a, b, c]| if flip { [*a, *c, *b] } else { [*a, *b, *c] }).collect(),
        }
    }
}

/// Where and how a part stands on the surface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// The point on the surface (object space).
    pub point: Vec3,
    /// The surface normal there; the part's +Y follows it.
    pub normal: Vec3,
    /// The part's size (the side of the box it fits), in object units.
    pub size: f32,
    /// A turn about the normal, in degrees.
    #[serde(default)]
    pub turn: f32,
    /// How far the part's centre sits above the surface, in sizes (0: half sunk in, 0.5: resting on it).
    #[serde(default)]
    pub lift: f32,
}

impl Placement {
    /// The transform from part space to object space, the size capped to `[MIN_SIZE, max_size]`.
    pub fn matrix(&self, max_size: f32) -> Result<Mat4, InsertError> {
        if !(self.point.is_finite() && self.normal.is_finite() && self.size.is_finite() && self.turn.is_finite() && self.lift.is_finite()) {
            return Err(InsertError::NotFinite);
        }
        let n = self.normal.try_normalize().ok_or(InsertError::BadNormal)?;
        let size = self.size.clamp(MIN_SIZE, max_size.max(MIN_SIZE));
        let lift = self.lift.clamp(-1.0, 1.0);
        let turn = (self.turn % 360.0).to_radians();
        let rot = Quat::from_rotation_arc(Vec3::Y, n) * Quat::from_rotation_y(turn);
        Ok(Mat4::from_scale_rotation_translation(Vec3::splat(size), rot, self.point + n * (lift * size)))
    }
}

/// A tube along a stroke: the points drawn (object space), the pressure at each (empty: all
/// full), the radius at full pressure, the corners around, and whether the ends are closed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TubeSpec {
    pub points: Vec<Vec3>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pressure: Vec<f32>,
    pub radius: f32,
    #[serde(default = "default_segments")]
    pub segments: u32,
    #[serde(default = "yes")]
    pub caps: bool,
}

fn default_segments() -> u32 {
    12
}
fn yes() -> bool {
    true
}

/// The tube's surface. The path goes through every drawn point, smoothed between them
/// (Catmull–Rom), and gets a ring every half radius; the rings turn as little as possible from
/// one to the next, so the tube does not twist. `max_radius` caps the radius.
pub fn tube(spec: &TubeSpec, max_radius: f32) -> Result<Part, InsertError> {
    if spec.points.len() > MAX_TUBE_POINTS {
        return Err(InsertError::TooManyPoints);
    }
    if !spec.radius.is_finite() || spec.points.iter().any(|p| !p.is_finite()) {
        return Err(InsertError::NotFinite);
    }
    let radius = spec.radius.clamp(MIN_SIZE, max_radius.max(MIN_SIZE));
    let segments = spec.segments.clamp(MIN_TUBE_SEGMENTS, MAX_TUBE_SEGMENTS) as usize;
    let pressure_at = |i: usize| {
        let p = spec.pressure.get(i).copied().unwrap_or(1.0);
        if p.is_finite() { p.clamp(0.05, 1.0) } else { 1.0 }
    };
    // Drop points that add no length.
    let mut pts: Vec<(Vec3, f32)> = Vec::with_capacity(spec.points.len());
    for (i, p) in spec.points.iter().enumerate() {
        if pts.last().is_none_or(|(q, _)| q.distance(*p) > radius * 1e-3) {
            pts.push((*p, pressure_at(i)));
        }
    }
    if pts.len() < 2 {
        return Err(InsertError::TooShort);
    }
    let at = |i: isize| pts.get(i.clamp(0, pts.len() as isize - 1) as usize).copied().unwrap_or_default();
    // A dense line along the smoothed path, with the pressure at each of its points.
    let mut dense: Vec<(Vec3, f32)> = vec![at(0)];
    for i in 0..pts.len() as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1).0, at(i).0, at(i + 1).0, at(i + 2).0);
        let (w1, w2) = (at(i).1, at(i + 1).1);
        for s in 1..=SUBSTEPS {
            let t = s as f32 / SUBSTEPS as f32;
            let (t2, t3) = (t * t, t * t * t);
            let q = 0.5 * (2.0 * p1 + (p2 - p0) * t + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3);
            dense.push((q, w1 + (w2 - w1) * t));
        }
    }
    let length: f32 = dense.windows(2).map(|w| w[0].0.distance(w[1].0)).sum();
    if !(length.is_finite() && length > radius * 1e-2) {
        return Err(InsertError::TooShort);
    }
    // Rings at even steps along it.
    let count = ((length / (radius * 0.5)).ceil() as usize).clamp(1, MAX_TUBE_RINGS - 1);
    let step = length / count as f32;
    let mut centres: Vec<(Vec3, f32)> = Vec::with_capacity(count + 1);
    centres.push(dense.first().copied().unwrap_or_default());
    let mut travelled = 0.0f32;
    let mut next = step;
    for w in dense.windows(2) {
        let (a, b) = (w[0], w[1]);
        let seg = a.0.distance(b.0);
        while seg > 0.0 && travelled + seg >= next && centres.len() < count {
            let t = ((next - travelled) / seg).clamp(0.0, 1.0);
            centres.push((a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t));
            next += step;
        }
        travelled += seg;
    }
    centres.push(dense.last().copied().unwrap_or_default());
    // Frames that turn as little as possible.
    let k = centres.len();
    let tangent = |i: usize| {
        let a = centres.get(i.saturating_sub(1)).map_or(Vec3::ZERO, |c| c.0);
        let b = centres.get((i + 1).min(k - 1)).map_or(Vec3::ZERO, |c| c.0);
        (b - a).normalize_or(Vec3::X)
    };
    let mut n = tangent(0).any_orthonormal_vector();
    let mut rings: Vec<Vec<Vec3>> = Vec::with_capacity(k);
    for (i, (c, w)) in centres.iter().enumerate() {
        let t = tangent(i);
        n = (n - t * n.dot(t)).try_normalize().unwrap_or_else(|| t.any_orthonormal_vector());
        let b = t.cross(n);
        let r = radius * w;
        rings.push(
            (0..segments)
                .map(|j| {
                    let a = std::f32::consts::TAU * j as f32 / segments as f32;
                    *c + (n * a.cos() + b * a.sin()) * r
                })
                .collect(),
        );
    }
    let caps = if spec.caps { (centres.first().map(|c| c.0), centres.last().map(|c| c.0)) } else { (None, None) };
    Ok(rings_mesh(&rings, caps, false))
}

impl SculptMesh {
    /// The longest side of the mesh's box: parts and tubes are capped against it.
    pub fn box_size(&self) -> f32 {
        let (lo, hi) = self.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let side = (hi - lo).max_element();
        if side.is_finite() && side > 0.0 { side } else { 1.0 }
    }

    /// The largest part or tube this mesh takes.
    pub fn max_insert_size(&self) -> f32 {
        self.box_size() * MAX_SIZE_PER_MESH
    }

    /// Add `part` (object space) and a copy for every symmetry pass as new shells, all in one new
    /// patch, and return the undo record. Nothing changes on an error.
    pub fn add_geometry(&mut self, part: &Part, symmetry: &Symmetry) -> Result<StrokeUndo, InsertError> {
        if self.in_stroke() {
            return Err(InsertError::InStroke);
        }
        if !self.hidden.is_empty() {
            return Err(InsertError::Hidden);
        }
        if part.tris.is_empty() {
            return Err(InsertError::Empty);
        }
        if part.tris.len() > MAX_PART_TRIANGLES || part.positions.len() > 3 * MAX_PART_TRIANGLES {
            return Err(InsertError::TooLarge(part.tris.len()));
        }
        if part.positions.iter().any(|p| !p.is_finite()) {
            return Err(InsertError::NotFinite);
        }
        let part = checked(part)?;
        let passes = symmetry.passes();
        let added = part.tris.len().saturating_mul(passes.len());
        if self.tris.len().saturating_add(added) > MAX_LIVE_TRIANGLES {
            return Err(InsertError::TooLarge(self.tris.len().saturating_add(added)));
        }
        let (vb, tb) = (self.positions.len(), self.tris.len());
        let patch = self.tri_patch.iter().copied().max().map_or(1, |p| p.saturating_add(1));
        let mut change = TopoChange {
            verts_before: vb as u32,
            tris_before: tb as u32,
            changed: Vec::new(),
            new_positions: Vec::new(),
            new_mask: Vec::new(),
            new_tris: Vec::new(),
            new_patch: Vec::new(),
            changed_uv: Vec::new(),
            new_uv: Vec::new(),
        };
        for m in passes {
            let copy = part.transformed(Mat4::from_mat3(m));
            let base = (vb + change.new_positions.len()) as u32;
            change.new_tris.extend(copy.tris.iter().map(|t| t.map(|v| v + base)));
            change.new_positions.extend(copy.positions);
            change.new_patch.extend(std::iter::repeat_n(patch, copy.tris.len()));
        }
        change.new_mask = vec![0.0; change.new_positions.len()];
        // A mesh with UVs needs them on every new triangle. The part brings none of its own, so
        // its corners sit at the origin of the UV square until it is unwrapped.
        if self.has_uvs() {
            change.new_uv = vec![[Vec2::ZERO; 3]; change.new_tris.len()];
        }
        if !self.apply_topo(&change, true) {
            return Err(InsertError::Topology("the record does not fit the mesh".into()));
        }
        Ok(StrokeUndo { topo: Some(Box::new(change)), ..StrokeUndo::default() })
    }
}

/// The part as triangles a mesh can be built from without repair (repaired once when needed,
/// e.g. an edge shared by more than two triangles).
fn checked(part: &Part) -> Result<Part, InsertError> {
    let build = |p: &Part| PolyMesh::build(p.positions.clone(), p.tris.iter().map(|t| Polygon::new(t.to_vec())).collect());
    let (mesh, report) = build(part).map_err(|e| InsertError::Topology(e.to_string()))?;
    if report.is_clean() {
        return Ok(part.clone());
    }
    let (tris, _) = mesh.triangulate();
    let fixed = Part { positions: mesh.positions().to_vec(), tris };
    match build(&fixed) {
        Ok((_, r)) if r.is_clean() && !fixed.tris.is_empty() => Ok(fixed),
        Ok(_) => Err(InsertError::Topology("the triangles do not form a surface".into())),
        Err(e) => Err(InsertError::Topology(e.to_string())),
    }
}
