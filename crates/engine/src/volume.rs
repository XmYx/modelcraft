//! Volume modeling: closed meshes as sparse voxel volumes (a signed distance or fog), booleans
//! between volumes, smoothing, dilate and erode, noise, and the volume back to a mesh
//! ([`modelcraft_ops::sparse_volume`], the objects in [`modelcraft_scene::volume`]).
//!
//! One command, `volume`, with the operation in `op`:
//! `{"cmd":"volume","op":"from_mesh","id":3,"voxel":0.05}`. Each is one undo step; the commands
//! carry only their settings, so a replay recomputes the voxels.

use std::sync::Arc;

use modelcraft_ops::implicit::Blend;
use modelcraft_ops::sparse_volume::{self, DEFAULT_BAND, Filter, GridClass, SparseGrid};
use modelcraft_scene::volume::{VolumeDetail, VolumeObject, default_iso};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, invalid};

fn default_band() -> f32 {
    DEFAULT_BAND
}
fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}
fn unit() -> f32 {
    1.0
}
fn five() -> u32 {
    5
}
fn half() -> f32 {
    0.5
}
fn three() -> u32 {
    3
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum VolumeCommand {
    /// A new volume object from the closed surface object `id` makes, in voxels of `voxel`
    /// (object units): a signed distance (`mode` `sdf`, a band of `band` voxels each side) or fog
    /// (`fog`: filled, or a shell `band` voxels thick when `fill` is false). The volume takes the
    /// object's place; the object is hidden.
    FromMesh {
        id: ObjectId,
        voxel: f32,
        #[serde(default)]
        mode: GridClass,
        #[serde(default = "default_band")]
        band: f32,
        #[serde(default = "yes")]
        fill: bool,
    },
    /// A new volume of volume `a` combined with volume `b` (`union`, `subtract`, `intersect`),
    /// on `a`'s voxels, joined over `smooth` (object units, signed distances only). Both are
    /// hidden.
    Boolean {
        a: ObjectId,
        b: ObjectId,
        blend: Blend,
        #[serde(default)]
        smooth: f32,
    },
    /// Smooth volume `id`: `iterations` passes of a `gaussian` or `mean` filter.
    Smooth {
        id: ObjectId,
        #[serde(default)]
        filter: Filter,
        #[serde(default = "one")]
        iterations: u32,
    },
    /// Move the surface of signed-distance volume `id` out by `distance` (dilate), or in when it
    /// is negative (erode), within its band.
    Offset { id: ObjectId, distance: f32 },
    /// Fractal noise on volume `id`: added to a distance, or scaling fog.
    Noise {
        id: ObjectId,
        amplitude: f32,
        #[serde(default = "unit")]
        frequency: f32,
        #[serde(default = "three")]
        octaves: u32,
        #[serde(default)]
        seed: u32,
    },
    /// Grow signed-distance volume `id` into billows and make it fog: a smoke cloud. `amplitude`
    /// is the tallest billow (object units, within the band), `frequency` the cycles of the
    /// largest per unit, `octaves` the sizes of billow on billow, `roughness` (0..1) how strong
    /// each smaller size is, `edge` the soft edge's width (object units, at least a voxel).
    Billow {
        id: ObjectId,
        amplitude: f32,
        #[serde(default = "unit")]
        frequency: f32,
        #[serde(default = "five")]
        octaves: u32,
        #[serde(default = "half")]
        roughness: f32,
        #[serde(default)]
        edge: f32,
        #[serde(default)]
        seed: u32,
    },
    /// A new mesh object of volume `id`'s surface at `iso` (its own iso value without), reduced
    /// where flat by `adaptivity` (0..1). The volume is hidden.
    ToMesh {
        id: ObjectId,
        #[serde(default)]
        iso: Option<f32>,
        #[serde(default)]
        adaptivity: Option<f32>,
    },
    /// Settings of volume `id`: the surface's `iso`, fog's `density` and `color`, the surface's
    /// `adaptivity`; `voxel` resamples, `mode` converts (a signed distance to fog or back).
    Set {
        id: ObjectId,
        #[serde(default)]
        iso: Option<f32>,
        #[serde(default)]
        density: Option<f32>,
        #[serde(default)]
        color: Option<[f32; 3]>,
        #[serde(default)]
        adaptivity: Option<f32>,
        #[serde(default)]
        voxel: Option<f32>,
        #[serde(default)]
        mode: Option<GridClass>,
        /// Fog: forward (toward 0.95) or backward (toward -0.95) scattering.
        #[serde(default)]
        anisotropy: Option<f32>,
        /// Fog: folds finer than the voxels, carved in as it renders (all its settings at once;
        /// one left out is its default, and an `amount` of 0 turns it off).
        #[serde(default)]
        detail: Option<VolumeDetail>,
    },
}

impl VolumeCommand {
    pub fn label(&self) -> String {
        match self {
            VolumeCommand::FromMesh { .. } => "Mesh to volume".into(),
            VolumeCommand::Boolean { .. } => "Volume boolean".into(),
            VolumeCommand::Smooth { .. } => "Smooth volume".into(),
            VolumeCommand::Offset { distance, .. } if *distance < 0.0 => "Erode volume".into(),
            VolumeCommand::Offset { .. } => "Dilate volume".into(),
            VolumeCommand::Noise { .. } => "Volume noise".into(),
            VolumeCommand::Billow { .. } => "Volume billows".into(),
            VolumeCommand::ToMesh { .. } => "Volume to mesh".into(),
            VolumeCommand::Set { .. } => "Volume settings".into(),
        }
    }
}

/// The operations of `volume`, for `modelcraft-cli commands`.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "from_mesh",
        "id (a closed object), voxel (size), mode? (sdf, fog), band? (voxels each side, 1..32, default 3), fill? (fog: filled, else a shell): a new volume object; the object is hidden",
    ),
    ("boolean", "a, b (volumes of one kind), blend (union, subtract, intersect), smooth? (join radius, signed distances): a new volume; both are hidden"),
    ("smooth", "id, filter? (gaussian, mean), iterations? (1..32)"),
    ("offset", "id (a signed distance), distance (out; negative erodes; within the band)"),
    ("noise", "id, amplitude, frequency?, octaves?, seed?: fractal noise added to a distance or scaling fog"),
    (
        "billow",
        "id (a signed distance), amplitude (tallest billow, within the band), frequency?, octaves? (1..12, default 5), roughness? (0..1, default 0.5), edge? (soft edge width), seed?: grows billows and makes the volume fog",
    ),
    ("to_mesh", "id, iso?, adaptivity? (0..1): a new mesh of the surface; the volume is hidden"),
    (
        "set",
        "id, iso?, density?, color?, adaptivity?, anisotropy? (-0.95..0.95), detail? {amount (0..1, 0 off), size (largest hump), octaves (1..10), roughness, sharpness (1..64), swirl, stretch (along Y), seed}: fog folds finer than the voxels, carved in as it renders; voxel? (resamples), mode? (sdf, fog: converts)",
    ),
];

/// The objects a command edits in place, for the lock check (the others make new objects and
/// only hide their inputs).
pub fn check_unlocked(doc: &Document, cmd: &VolumeCommand) -> Result<(), EngineError> {
    let id = match cmd {
        VolumeCommand::Smooth { id, .. }
        | VolumeCommand::Offset { id, .. }
        | VolumeCommand::Noise { id, .. }
        | VolumeCommand::Billow { id, .. }
        | VolumeCommand::Set { id, .. } => *id,
        _ => return Ok(()),
    };
    if doc.scene.is_locked(id) {
        let name = doc.scene.get(id).map_or("an object", |o| o.name.as_str());
        return invalid(format!("{name} is locked; unlock it first"));
    }
    Ok(())
}

fn op_err(e: modelcraft_ops::OpError) -> EngineError {
    EngineError::Invalid(e.to_string())
}

/// The volume object `id`, or an error naming what it is instead.
fn volume_of(doc: &Document, id: ObjectId) -> Result<Arc<VolumeObject>, EngineError> {
    let o = doc.scene.get(id).ok_or(SceneError::NoObject(id))?;
    match &o.kind {
        ObjectKind::Volume { volume } => Ok(volume.clone()),
        _ => invalid(format!("{} is not a volume", o.name)),
    }
}

/// Replace the voxels of volume `id`.
fn set_grid(doc: &mut Document, id: ObjectId, grid: SparseGrid) -> Result<(), EngineError> {
    if let ObjectKind::Volume { volume } = &mut doc.scene.edit(id)?.kind {
        Arc::make_mut(volume).grid = Arc::new(grid);
    }
    Ok(())
}

/// A new object beside `like` (same parent, placement and pivot).
fn add_beside(doc: &mut Document, like: ObjectId, name: &str, kind: ObjectKind) -> Result<ObjectId, EngineError> {
    let o = doc.scene.get(like).ok_or(SceneError::NoObject(like))?;
    let (parent, transform, pivot, material) = (o.parent, o.transform, o.pivot, o.material.clone());
    let name = doc.scene.unique_name(name);
    let id = doc.scene.add(name, kind, parent)?;
    let n = doc.scene.edit(id)?;
    n.transform = transform;
    n.pivot = pivot;
    n.material = material;
    Ok(id)
}

pub fn apply(doc: &mut Document, cmd: &VolumeCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        VolumeCommand::FromMesh { id, voxel, mode, band, fill } => {
            let o = doc.scene.get(*id).ok_or(SceneError::NoObject(*id))?;
            let name = o.name.clone();
            if !o.kind.makes_geometry() {
                return invalid(format!("{name} makes no mesh to turn into a volume"));
            }
            let e = doc.eval.evaluate(&doc.scene, *id);
            if let Some(err) = e.errors.first() {
                return invalid(format!("{name} has an error: {}", err.message));
            }
            let grid = sparse_volume::from_mesh(&e.mesh, *mode, *voxel, *band, *fill).map_err(|e| EngineError::Invalid(format!("{name}: {e}")))?;
            if grid.is_empty() {
                return invalid(format!("{name} is too thin for voxels of {voxel}: use smaller voxels"));
            }
            let made = add_beside(doc, *id, &format!("{name} Volume"), ObjectKind::Volume { volume: Arc::new(VolumeObject::new(grid)) })?;
            doc.scene.edit(*id)?.visible = false;
            out.created.push(made);
        }
        VolumeCommand::Boolean { a, b, blend, smooth } => {
            if a == b {
                return invalid("pick two different volumes");
            }
            let (va, vb) = (volume_of(doc, *a)?, volume_of(doc, *b)?);
            let b_to_a = doc.scene.world_matrix(*a).inverse() * doc.scene.world_matrix(*b);
            let grid = sparse_volume::combine(&va.grid, &vb.grid, b_to_a, *blend, *smooth).map_err(op_err)?;
            if grid.is_empty() {
                return invalid("the result is empty: the volumes do not overlap");
            }
            let name = doc.scene.get(*a).map_or_else(|| "Volume".to_string(), |o| o.name.clone());
            let result = VolumeObject { grid: Arc::new(grid), ..(*va).clone() };
            let made = add_beside(doc, *a, &format!("{name} Boolean"), ObjectKind::Volume { volume: Arc::new(result) })?;
            doc.scene.edit(*a)?.visible = false;
            doc.scene.edit(*b)?.visible = false;
            out.created.push(made);
        }
        VolumeCommand::Smooth { id, filter, iterations } => {
            let v = volume_of(doc, *id)?;
            if *iterations == 0 || *iterations > sparse_volume::MAX_ITERATIONS {
                return invalid(format!("smooth with 1 to {} passes", sparse_volume::MAX_ITERATIONS));
            }
            let grid = sparse_volume::smooth(&v.grid, *filter, *iterations).map_err(op_err)?;
            set_grid(doc, *id, grid)?;
        }
        VolumeCommand::Offset { id, distance } => {
            let v = volume_of(doc, *id)?;
            let grid = sparse_volume::offset(&v.grid, *distance).map_err(op_err)?;
            set_grid(doc, *id, grid)?;
        }
        VolumeCommand::Noise { id, amplitude, frequency, octaves, seed } => {
            let v = volume_of(doc, *id)?;
            let grid = sparse_volume::noise(&v.grid, *amplitude, *frequency, *octaves, *seed).map_err(op_err)?;
            set_grid(doc, *id, grid)?;
        }
        VolumeCommand::Billow { id, amplitude, frequency, octaves, roughness, edge, seed } => {
            let v = volume_of(doc, *id)?;
            let settings =
                sparse_volume::Billow { amplitude: *amplitude, frequency: *frequency, octaves: *octaves, roughness: *roughness, edge: *edge, seed: *seed };
            let grid = sparse_volume::billow(&v.grid, &settings).map_err(op_err)?;
            if grid.is_empty() {
                return invalid("the billows left nothing: the volume has no inside");
            }
            let next = VolumeObject { grid: Arc::new(grid), iso: default_iso(GridClass::Fog), ..(*v).clone() }.sanitized();
            if let ObjectKind::Volume { volume } = &mut doc.scene.edit(*id)?.kind {
                *volume = Arc::new(next);
            }
        }
        VolumeCommand::ToMesh { id, iso, adaptivity } => {
            let v = volume_of(doc, *id)?;
            let (mesh, _) = sparse_volume::to_mesh(&v.grid, iso.unwrap_or(v.iso), adaptivity.unwrap_or(v.adaptivity)).map_err(op_err)?;
            let name = doc.scene.get(*id).map_or_else(|| "Volume".to_string(), |o| o.name.clone());
            let made = add_beside(doc, *id, &format!("{name} Mesh"), ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: Vec::new() })?;
            doc.scene.edit(*id)?.visible = false;
            out.created.push(made);
        }
        VolumeCommand::Set { id, iso, density, color, adaptivity, voxel, mode, anisotropy, detail } => {
            let v = volume_of(doc, *id)?;
            let mut next = (*v).clone();
            if let Some(x) = iso {
                if !x.is_finite() {
                    return invalid("the iso value must be a number");
                }
                next.iso = *x;
            }
            if let Some(x) = density {
                if !x.is_finite() || *x < 0.0 {
                    return invalid("the density must be zero or more");
                }
                next.density = *x;
            }
            if let Some(c) = color {
                next.color = *c;
            }
            if let Some(x) = adaptivity {
                next.adaptivity = *x;
            }
            if let Some(g) = anisotropy {
                if !g.is_finite() {
                    return invalid("the anisotropy must be a number from -0.95 to 0.95");
                }
                next.anisotropy = *g;
            }
            if let Some(d) = detail {
                if ![d.amount, d.size, d.roughness, d.sharpness, d.swirl, d.stretch].iter().all(|v| v.is_finite()) {
                    return invalid("the detail settings must be numbers");
                }
                next.detail = *d;
            }
            if let Some(m) = mode
                && *m != next.grid.class()
            {
                next.grid = Arc::new(sparse_volume::convert(&next.grid, *m, next.iso).map_err(op_err)?);
                next.iso = default_iso(*m);
            }
            if let Some(x) = voxel
                && *x != next.grid.voxel()
            {
                next.grid = Arc::new(sparse_volume::resample(&next.grid, *x).map_err(op_err)?);
            }
            let next = next.sanitized();
            if next != *v
                && let ObjectKind::Volume { volume } = &mut doc.scene.edit(*id)?.kind
            {
                *volume = Arc::new(next);
            }
        }
    }
    Ok(())
}
