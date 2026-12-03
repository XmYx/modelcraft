//! Geometry operations on [`PolyMesh`]: parametric primitives ([`primitives`]), polygon edits
//! ([`edit`]), smooth-cage subdivision ([`subdivide`]) and deformers ([`deform`]).
//!
//! Every operation takes a mesh and returns a new one built through [`PolyMesh::build`], so the
//! result is always validated; bad selections (out-of-range indices) are ignored, sizes are
//! clamped, and an operation that would exceed [`MAX_RESULT_FACES`] returns [`OpError::TooLarge`]
//! instead of allocating without bound.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod array;
pub mod bevel;
pub mod boolean;
pub mod bridge;
pub mod bvh;
pub mod cap_bevel;
pub mod coil;
pub mod connect;
pub mod cut;
pub mod decimate;
#[cfg(test)]
mod decimate_reference;
pub mod deform;
pub mod edit;
pub mod extrude;
pub mod extrude_path;
pub mod fracture;
pub mod holes;
pub mod implicit;
pub mod loopcut;
pub mod normals;
pub mod paint;
pub mod parts;
pub mod patches;
pub mod polyedit;
pub mod primitives;
mod primitives_more;
pub mod quad_remesh;
pub mod remesh;
pub mod retopo;
pub mod select;
pub mod slide;
pub mod soft;
pub mod spline_gen;
pub mod split;
pub mod subdivide;
pub mod subdivide_stencil;
pub mod texpaint;
pub mod thicken;
pub mod transfer;
pub mod triangulate2d;
pub mod trim;
pub mod wireframe;

pub use modelcraft_mesh::{MeshError, PolyMesh, Polygon};

/// Largest face count an operation may produce (about 1.5 GiB of half-edges).
pub const MAX_RESULT_FACES: usize = 16_000_000;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum OpError {
    #[error(transparent)]
    Mesh(#[from] MeshError),
    #[error("the result would have {0} faces, more than the limit")]
    TooLarge(usize),
    #[error("{0}")]
    Invalid(String),
    /// A long operation was stopped through its progress callback.
    #[error("cancelled")]
    Cancelled,
}

pub type OpResult = Result<PolyMesh, OpError>;

/// Rebuild from a polygon list (the shared tail of every operation).
pub(crate) fn rebuild(positions: Vec<glam::Vec3>, polygons: Vec<Polygon>) -> OpResult {
    if polygons.len() > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(polygons.len()));
    }
    Ok(PolyMesh::build(positions, polygons)?.0)
}

/// Keep only valid, distinct indices below `n`.
pub(crate) fn clean_selection(sel: &[u32], n: usize) -> Vec<u32> {
    let mut v: Vec<u32> = sel.iter().copied().filter(|i| (*i as usize) < n).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;
    /// Euler characteristic V − E + F.
    pub fn euler(m: &PolyMesh) -> i64 {
        m.vertex_count() as i64 - m.edge_count() as i64 + m.face_count() as i64
    }
    pub fn closed(m: &PolyMesh) -> bool {
        (0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e))
    }

    /// The tag [`tag_all`] puts on every edge.
    pub const TAG: modelcraft_mesh::EdgeTag = modelcraft_mesh::EdgeTag { crease: 2.0, hard: true };

    /// `m` with every edge, borders included, creased and hard.
    pub fn tag_all(mut m: PolyMesh) -> PolyMesh {
        let all: Vec<u32> = (0..m.edge_count() as u32).collect();
        m.update_edge_tags(&all, |t| *t = TAG);
        m
    }

    /// Edge tags by the positions of the edge's ends (in either order).
    pub fn tags_by_ends(m: &PolyMesh) -> std::collections::HashMap<([i64; 3], [i64; 3]), modelcraft_mesh::EdgeTag> {
        let key = |p: glam::Vec3| [(p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64, (p.z * 1e4).round() as i64];
        (0..m.edge_count() as u32)
            .map(|e| {
                let (a, b) = m.edge_vertices(e);
                let (ka, kb) = (key(m.position(a)), key(m.position(b)));
                ((ka.min(kb), ka.max(kb)), m.edge_tag(e))
            })
            .collect()
    }

    /// Of the edges of `before` still in `after` (same ends), how many there are and how many
    /// still carry [`TAG`]; and how many edges new in `after` carry a tag.
    pub fn tags_kept(before: &PolyMesh, after: &PolyMesh) -> (usize, usize, usize) {
        let old = tags_by_ends(before);
        let (mut found, mut kept, mut new_tagged) = (0, 0, 0);
        for (k, t) in tags_by_ends(after) {
            if old.contains_key(&k) {
                found += 1;
                kept += usize::from(t == TAG);
            } else if t != modelcraft_mesh::EdgeTag::default() {
                new_tagged += 1;
            }
        }
        (found, kept, new_tagged)
    }
}
