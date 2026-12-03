//! Reconstruct Lower Levels: the dense mesh being sculpted becomes the top detail level over the
//! coarse mesh found by undoing smooth-cage subdivision (`modelcraft_sculpt::reconstruct`). The
//! coarse mesh becomes the layer's own topology, the dense positions stay exactly as they were
//! (renumbered into the subdivision's order), and stepping down fits the lower levels with the
//! detail kept as a displacement, like any other detail level.

use std::sync::Arc;

use modelcraft_mesh::PolyMesh;
use modelcraft_ops::subdivide;
use modelcraft_scene::SculptLayer;
use modelcraft_sculpt::detail::MAX_DETAIL_LEVEL;

use crate::document::{EngineError, invalid};

/// Values per dense element, renumbered to the subdivision's order (`map[i]` is the dense index).
fn renumber<T: Copy + Default>(values: &[T], map: &[u32]) -> Vec<T> {
    map.iter().map(|d| values.get(*d as usize).copied().unwrap_or_default()).collect()
}

/// Turn the base level of `layer` (sculpting `input`) into the top of reconstructed levels.
pub(crate) fn reconstruct(layer: &mut SculptLayer, input: &PolyMesh) -> Result<(), EngineError> {
    if layer.level != 0 || !layer.finer.is_empty() {
        return invalid("this sculpt already has detail levels: lower levels are reconstructed from a single level");
    }
    if !layer.shapes.is_empty() {
        return invalid("merge or remove the shape layers before reconstructing lower levels");
    }
    let (nv, nf) = (input.vertex_count(), input.face_count());
    if layer.positions.len() != nv {
        return invalid("the sculpt layer no longer matches the mesh (an earlier step changed the vertex count)");
    }
    let mut dense = input.clone();
    dense.set_positions(&layer.positions).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let once = |m: &PolyMesh| subdivide::catmull_clark(m, 1).ok();
    let rec = modelcraft_sculpt::reconstruct::reconstruct(&dense, MAX_DETAIL_LEVEL, &once).map_err(|e| EngineError::Invalid(e.to_string()))?;
    // The patches the faces had; kept on the layer when the subdivided cage would not give them.
    let had: Vec<u32> = if layer.patches.len() == nf { layer.patches.to_vec() } else { (0..nf as u32).map(|f| dense.patch(f)).collect() };
    let patches = renumber(&had, &rec.face_of);
    let differs = patches.iter().enumerate().any(|(i, p)| *p != rec.fine.patch(i as u32));
    layer.patches = if layer.patches.len() == nf || differs { Arc::new(patches) } else { Arc::default() };
    if layer.hidden.len() == nf {
        layer.hidden = Arc::new(renumber(&layer.hidden, &rec.face_of));
    }
    if layer.mask.len() == nv {
        layer.mask = Arc::new(renumber(&layer.mask, &rec.vertex_of));
    }
    layer.positions = Arc::new(renumber(&layer.positions, &rec.vertex_of));
    layer.topology = Some(Arc::new(rec.cage));
    layer.level = rec.levels;
    Ok(())
}
