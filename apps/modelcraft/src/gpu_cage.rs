//! Smooth Cages drawn by GPU subdivision: what the viewport hands the GPU instead of the CPU's
//! subdivided mesh.
//!
//! A Smooth Cage evaluates to its first mesh child subdivided `levels` times. With GPU
//! subdivision on, the viewport takes the child as it is (in the cage's space, as the evaluator
//! does) and the GPU refines it: the stencils are built once per cage topology ([`topology_key`])
//! and each later frame only uploads the cage's points. A cage the GPU cannot take (no device, a
//! table too big for it) falls back to the CPU's mesh.

use std::sync::Arc;

use glam::Mat4;
use modelcraft_engine::scene::{Evaluator, ObjectId, ObjectKind, PolyMesh, Scene};

/// Most levels the viewport subdivides (as the evaluator).
pub const MAX_VIEW_LEVELS: u32 = 6;

/// A Smooth Cage ready for the GPU: its input mesh in the cage's own space, the levels, and a key
/// that changes whenever the input's points or placement do.
#[derive(Clone, Debug)]
pub struct Cage {
    pub mesh: Arc<PolyMesh>,
    pub levels: u32,
    pub change: u64,
}

/// The cage of the Smooth Cage `id` as the viewport would subdivide it (`None`: not a Smooth
/// Cage, or no mesh inside it).
pub fn cage_of(scene: &Scene, eval: &mut Evaluator, id: ObjectId) -> Option<Cage> {
    let ObjectKind::SmoothCage { levels, .. } = scene.get(id)?.kind else { return None };
    let child = scene.children(id).into_iter().find(|c| scene.get(*c).is_some_and(|o| matches!(o.kind, ObjectKind::Mesh { .. })))?;
    let inner = eval.evaluate(scene, child).mesh;
    let local = scene.get(child).map(|o| o.local_matrix()).unwrap_or(Mat4::IDENTITY);
    // The change key: the input's allocation (a new mesh each time it changes) and its placement.
    let mut change = Arc::as_ptr(&inner) as u64;
    for v in local.to_cols_array() {
        change = (change ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3);
    }
    let mesh = if local == Mat4::IDENTITY {
        inner
    } else {
        let mut m = (*inner).clone();
        m.map_positions(|_, p| local.transform_point3(p));
        Arc::new(m)
    };
    Some(Cage { mesh, levels: levels.min(MAX_VIEW_LEVELS), change })
}

/// A hash of everything subdivision weights depend on: the faces (their corners), the edge
/// creases and the level count. Points moving keep it; anything else changes it.
pub fn topology_key(m: &PolyMesh, levels: u32) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |x: u64| h = (h ^ x).wrapping_mul(0x0100_0000_01b3);
    mix(u64::from(levels));
    mix(m.vertex_count() as u64);
    mix(m.face_count() as u64);
    for f in 0..m.face_count() as u32 {
        mix(u64::MAX);
        for v in m.face_vertices(f) {
            mix(u64::from(v));
        }
    }
    if m.has_edge_tags() {
        for e in 0..m.edge_count() as u32 {
            let (a, b) = m.edge_vertices(e);
            mix((u64::from(a) << 32) | u64::from(b));
            mix(u64::from(m.edge_crease(e).to_bits()));
        }
    }
    h
}

#[cfg(test)]
#[path = "gpu_cage_tests.rs"]
mod tests;
