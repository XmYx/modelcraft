//! Fog volume objects as participating media for the path tracer (CPU and GPU alike: both read
//! the scene's media).
//!
//! A fog volume ([`modelcraft_scene::volume`]) keeps a density per voxel in leaves of 8 × 8 × 8.
//! At render time the voxels of the box its leaves cover are copied into the same sparse-block
//! [`Grid`] the smoke simulations render through (blocks of zeros take no memory there either),
//! the box placed by the object's world matrix. The density is the voxels times the object's
//! density scale, and the object's colour is the medium's albedo: per channel, that share of the
//! light it meets is scattered and the rest absorbed (white fog only scatters), and its
//! anisotropy says which way the scattered light goes (Henyey-Greenstein). A signed-distance
//! volume renders as its surface instead (see `trace::renderable`).

use std::sync::Arc;

use craft_render_core::medium::{Field, Grid, Medium};
use craft_render_core::medium_detail::Detail;
use glam::{Mat4, Vec3};
use modelcraft_ops::sparse_volume::{GridClass, MAX_VOXELS};
use modelcraft_scene::volume::{VolumeDetail, VolumeObject};
use modelcraft_scene::{ObjectId, ObjectKind, Scene};

/// Most voxels a fog volume's box may hold to render (its stored leaves may be far apart).
const MAX_RENDER_VOXELS: u64 = MAX_VOXELS * 4;

/// The media of the fog volume objects a render shows, each with its object.
pub fn volume_media(scene: &Scene) -> Vec<(ObjectId, Medium)> {
    let mut out = Vec::new();
    for o in scene.objects() {
        let ObjectKind::Volume { volume } = &o.kind else { continue };
        if volume.class() != GridClass::Fog || volume.density <= 0.0 || !scene.renders(o.id) {
            continue;
        }
        match fog_medium(volume, scene.world_matrix(o.id)) {
            Some(m) => out.push((o.id, m)),
            None if volume.grid.is_empty() => {}
            None => log::warn!("{}: its fog spans too large a box to render as a volume", o.name),
        }
    }
    out
}

/// The volume's render detail in the medium's own terms: humps of `size` object units become noise
/// cells across the box from `min`, fixed to the object so they stay put when the box changes.
pub(crate) fn detail_medium(d: VolumeDetail, min: Vec3, size: Vec3) -> Option<Detail> {
    let d = d.sanitized();
    let hump = Vec3::new(d.size, d.size * d.stretch, d.size);
    (d.amount > 0.0).then(|| Detail {
        amount: d.amount,
        cells: size / hump,
        offset: min / hump,
        octaves: d.octaves,
        roughness: d.roughness,
        sharpness: d.sharpness,
        swirl: d.swirl,
        seed: d.seed,
    })
}

/// The medium of a fog volume placed by `world`, or `None` when it is empty or its box is too
/// large.
pub fn fog_medium(v: &VolumeObject, world: Mat4) -> Option<Medium> {
    let g = &v.grid;
    if g.class() != GridClass::Fog {
        return None;
    }
    let (lo, hi) = g.index_bounds()?;
    let dims = [0, 1, 2].map(|a| (i64::from(hi[a]) - i64::from(lo[a]) + 1).clamp(1, i64::from(u32::MAX)) as u32);
    if dims.iter().map(|d| u64::from(*d)).product::<u64>() > MAX_RENDER_VOXELS {
        return None;
    }
    let grid = Grid::from_fn(dims, |i, j, k| g.get(lo[0] + i as i32, lo[1] + j as i32, lo[2] + k as i32)).ok()?;
    // Voxel centres sit at the index points; the medium's grid has them in the middle of its cells.
    let min = g.local(lo) - Vec3::splat(0.5 * g.voxel());
    let size = Vec3::new(dims[0] as f32, dims[1] as f32, dims[2] as f32) * g.voxel();
    let placement = world * Mat4::from_translation(min) * Mat4::from_scale(size);
    if !placement.is_finite() {
        return None;
    }
    let density = if v.density.is_finite() { v.density.max(0.0) } else { 0.0 };
    let color = Vec3::from_array(v.color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 1.0 }));
    Some(Medium {
        placement,
        density: Field::Grid(Arc::new(grid)),
        absorption: (Vec3::ONE - color) * density,
        scattering: color * density,
        anisotropy: if v.anisotropy.is_finite() { v.anisotropy.clamp(-0.95, 0.95) } else { 0.0 },
        emission: Vec3::ZERO,
        flame: Field::Uniform(0.0),
        temperature: None,
        blackbody_reference: 0.0,
        sampled: false,
        detail: detail_medium(v.detail, min, size),
    })
}
