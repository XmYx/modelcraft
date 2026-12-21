//! Volume objects: a sparse voxel volume ([`SparseGrid`]) holding a signed distance or a fog
//! density, with how it shows and renders.
//!
//! The viewport shows a volume as its iso-surface (where the distance or the density crosses
//! [`VolumeObject::iso`]); a signed-distance volume renders as that surface, a fog volume renders
//! as a participating medium (its density times [`VolumeObject::density`], scattering
//! [`VolumeObject::color`]). The voxels are saved next to the project as a blob, not in its JSON.

use std::sync::Arc;

use modelcraft_ops::sparse_volume::{self, GridClass, SparseGrid};
use serde::{Deserialize, Serialize};

use crate::{Evaluated, ObjectId, ObjectKind, Scene, StepError};

/// Strongest forward or backward scattering of a fog volume.
pub const MAX_ANISOTROPY: f32 = 0.95;

/// Largest density scale of a fog volume.
pub const MAX_DENSITY_SCALE: f32 = 1e4;

fn one() -> f32 {
    1.0
}

fn white() -> [f32; 3] {
    [1.0; 3]
}

/// Largest and smallest hump of a volume's render detail, object units.
const DETAIL_SIZE: (f32, f32) = (1e-4, 1e6);

/// Folds finer than the voxels, carved into a fog volume's soft edges while it renders. The
/// voxels keep the large shape; billow noise in the object's own space cuts creases into it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeDetail {
    /// How deep the creases cut, 0 (no detail) to 1.
    pub amount: f32,
    /// Size of the largest humps, object units.
    pub size: f32,
    /// Sizes of hump on hump, each half the one before (1 to 10).
    pub octaves: u32,
    /// How strong each finer size is against the one before (0..1).
    pub roughness: f32,
    /// How crisp the carved edge is: 1 soft, 8 hard.
    pub sharpness: f32,
    /// How far slow noise drags the detail, as a share of `size`: folds that curl.
    pub swirl: f32,
    /// Humps drawn out along the object's Y axis: 1 round, 3 three times as tall as wide.
    pub stretch: f32,
    pub seed: u32,
}

impl Default for VolumeDetail {
    fn default() -> VolumeDetail {
        VolumeDetail { amount: 0.0, size: 1.0, octaves: 5, roughness: 0.55, sharpness: 4.0, swirl: 0.5, stretch: 1.0, seed: 0 }
    }
}

impl VolumeDetail {
    pub fn sanitized(self) -> VolumeDetail {
        let d = VolumeDetail::default();
        let fit = |v: f32, lo: f32, hi: f32, or: f32| if v.is_finite() { v.clamp(lo, hi) } else { or };
        VolumeDetail {
            amount: fit(self.amount, 0.0, 1.0, d.amount),
            size: fit(self.size, DETAIL_SIZE.0, DETAIL_SIZE.1, d.size),
            octaves: self.octaves.clamp(1, 10),
            roughness: fit(self.roughness, 0.0, 1.0, d.roughness),
            sharpness: fit(self.sharpness, 1.0, 64.0, d.sharpness),
            swirl: fit(self.swirl, 0.0, 4.0, d.swirl),
            stretch: fit(self.stretch, 0.05, 20.0, d.stretch),
            seed: self.seed,
        }
    }

    fn is_off(&self) -> bool {
        *self == VolumeDetail::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolumeObject {
    /// The value at the surface the viewport shows and Volume to Mesh makes: a distance (object
    /// units, inside the band) for a signed distance, a density above zero for fog.
    #[serde(default)]
    pub iso: f32,
    /// Fog: how dense it renders (every voxel is multiplied by it), per scene unit.
    #[serde(default = "one")]
    pub density: f32,
    /// Fog: the colour it scatters (0..1 per channel).
    #[serde(default = "white")]
    pub color: [f32; 3],
    /// How much the surface is reduced where it is flat (0..1).
    #[serde(default)]
    pub adaptivity: f32,
    /// Fog: which way it scatters light, -0.95 (back toward the light) to 0.95 (on, away from
    /// it); 0 sends light every way alike. Haze and smoke lit from behind glow at 0.6 to 0.9.
    #[serde(default)]
    pub anisotropy: f32,
    /// Fog: folds finer than its voxels, carved in as it renders (the viewport does not show them).
    #[serde(default, skip_serializing_if = "VolumeDetail::is_off")]
    pub detail: VolumeDetail,
    /// The voxels, saved as a blob beside the project ([`SparseGrid`]).
    #[serde(skip)]
    pub grid: Arc<SparseGrid>,
}

impl Default for VolumeObject {
    fn default() -> VolumeObject {
        VolumeObject::new(SparseGrid::default())
    }
}

impl VolumeObject {
    /// A volume with the usual settings for its kind: the surface at distance 0, or at half
    /// density for fog.
    pub fn new(grid: SparseGrid) -> VolumeObject {
        let iso = default_iso(grid.class());
        VolumeObject { iso, density: 1.0, color: [1.0; 3], adaptivity: 0.0, anisotropy: 0.0, detail: VolumeDetail::default(), grid: Arc::new(grid) }
    }

    pub fn class(&self) -> GridClass {
        self.grid.class()
    }

    /// The settings in range (the grid is checked when it is read).
    pub fn sanitized(&self) -> VolumeObject {
        let mut v = self.clone();
        if !v.iso.is_finite() {
            v.iso = default_iso(v.grid.class());
        }
        v.density = if v.density.is_finite() { v.density.clamp(0.0, MAX_DENSITY_SCALE) } else { 1.0 };
        v.color = v.color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 });
        v.adaptivity = if v.adaptivity.is_finite() { v.adaptivity.clamp(0.0, 1.0) } else { 0.0 };
        v.detail = v.detail.sanitized();
        v.anisotropy = if v.anisotropy.is_finite() { v.anisotropy.clamp(-MAX_ANISOTROPY, MAX_ANISOTROPY) } else { 0.0 };
        v
    }

    pub fn heap_bytes(&self) -> usize {
        self.grid.heap_bytes()
    }

    /// The surface the viewport shows (and a signed-distance volume renders as), in the object's
    /// own space.
    pub fn surface(&self) -> Evaluated {
        match sparse_volume::to_mesh(&self.grid, self.iso, self.adaptivity) {
            Ok((mesh, _)) => Evaluated { mesh: Arc::new(mesh), ..Evaluated::default() },
            Err(e) => Evaluated { errors: vec![StepError { step: usize::MAX, message: e.to_string() }], ..Evaluated::default() },
        }
    }
}

/// Where the surface of a new volume of `class` is.
pub fn default_iso(class: GridClass) -> f32 {
    match class {
        GridClass::Sdf => 0.0,
        GridClass::Fog => 0.5,
    }
}

impl Scene {
    /// The volume object `id`, when it is one.
    pub fn volume(&self, id: ObjectId) -> Option<&Arc<VolumeObject>> {
        match self.get(id).map(|o| &o.kind) {
            Some(ObjectKind::Volume { volume }) => Some(volume),
            _ => None,
        }
    }
}

/// Repair the volume objects of a scene read from a file: settings in range.
pub(crate) fn repair(scene: &mut Scene) {
    let ids: Vec<ObjectId> = scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Volume { .. })).map(|o| o.id).collect();
    for id in ids {
        let Ok(o) = scene.edit(id) else { continue };
        if let ObjectKind::Volume { volume } = &mut o.kind {
            let clean = volume.sanitized();
            if clean != **volume {
                *volume = Arc::new(clean);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use modelcraft_ops::primitives::Primitive;

    #[test]
    fn a_volume_object_shows_its_surface_and_keeps_settings_in_range() {
        let mesh = Primitive::Sphere { radius: 1.0, segments: 32, rings: 16 }.build().unwrap();
        let grid = sparse_volume::from_mesh(&mesh, GridClass::Fog, 0.1, sparse_volume::DEFAULT_BAND, true).unwrap();
        let v = VolumeObject::new(grid);
        assert_eq!(v.iso, 0.5);
        let e = v.surface();
        assert!(e.errors.is_empty(), "{:?}", e.errors);
        assert!(e.mesh.face_count() > 0);
        let mut s = Scene::new();
        let id = s.add("Fog", ObjectKind::Volume { volume: Arc::new(v.clone()) }, None).unwrap();
        assert_eq!(s.get(id).map(|o| o.kind.type_name()), Some("Volume"));
        assert!(s.volume(id).is_some());
        let mut eval = crate::Evaluator::new();
        assert_eq!(eval.evaluate(&s, id).mesh.face_count(), e.mesh.face_count());
        let bad = VolumeObject { iso: f32::NAN, density: -3.0, color: [f32::NAN, 2.0, 0.5], adaptivity: 9.0, anisotropy: f32::NAN, ..v.clone() };
        let fixed = bad.sanitized();
        assert_eq!((fixed.iso, fixed.density, fixed.color, fixed.adaptivity), (0.5, 0.0, [1.0, 1.0, 0.5], 1.0));
        // So do the detail's settings, and a project from before it has none.
        let detail = VolumeDetail { amount: 7.0, size: 0.0, octaves: 0, roughness: f32::NAN, sharpness: -1.0, swirl: f32::INFINITY, stretch: 0.0, seed: 3 };
        let fixed = VolumeObject { detail, ..v.clone() }.sanitized().detail;
        assert_eq!((fixed.amount, fixed.octaves, fixed.roughness, fixed.sharpness, fixed.swirl), (1.0, 1, 0.55, 1.0, 0.5));
        assert!(fixed.size > 0.0 && fixed.stretch > 0.0);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("detail"), "{json}");
        assert_eq!(serde_json::from_str::<VolumeObject>(&json).unwrap().detail, VolumeDetail::default());
        // An empty volume says so instead of showing nothing silently.
        let empty = VolumeObject::default().surface();
        assert!(empty.errors.iter().any(|e| e.message.contains("empty")));
    }
}
