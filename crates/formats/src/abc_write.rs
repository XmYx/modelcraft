//! Alembic export through `craft-abc`: each export item becomes an `Xform` (one matrix per
//! frame) with its mesh as a `PolyMesh` child named after it (`<name>Shape`), the points of every
//! frame stored as samples of one uniform time sampling. A mesh must keep its polygons over the
//! frames (an animated cache moves points, it does not rebuild them).

use craft_abc::{Archive, Limits, Mesh, Node, Object, Xform};

use crate::exchange::Item;
use crate::{FormatError, Result};

/// Most frames one export samples.
pub const MAX_FRAMES: usize = 100_000;

/// Deepest item nesting written.
const MAX_DEPTH: usize = 128;

fn abc_err(e: craft_abc::Error) -> FormatError {
    match e {
        craft_abc::Error::Unsupported(m) => FormatError::Unsupported(m),
        other => FormatError::Malformed(other.to_string()),
    }
}

/// A child name unique among `taken`, without the path separator Alembic reserves.
fn unique(name: &str, taken: &mut std::collections::HashSet<String>) -> String {
    let base: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
    let base = if base.is_empty() { "object".to_string() } else { base };
    let mut n = base.clone();
    let mut k = 1;
    while !taken.insert(n.clone()) {
        n = format!("{base}_{k}");
        k += 1;
    }
    n
}

fn mesh_of(frames: &[&Item]) -> Result<Option<Mesh>> {
    let Some(first) = frames.first().and_then(|i| i.mesh.as_ref()).filter(|m| m.face_count() > 0) else { return Ok(None) };
    let faces = first.face_count() as u32;
    let mut face_counts = Vec::with_capacity(faces as usize);
    let mut face_indices = Vec::new();
    let mut uvs = first.has_uvs().then(Vec::new);
    for f in 0..faces {
        let mut n = 0u32;
        for h in first.face_half_edges(f) {
            face_indices.push(first.origin(h));
            if let Some(u) = uvs.as_mut() {
                u.push(first.uv(h).to_array());
            }
            n += 1;
        }
        face_counts.push(n);
    }
    let mut positions: Vec<Vec<[f32; 3]>> = Vec::with_capacity(frames.len());
    for it in frames {
        let m = it.mesh.as_ref().ok_or_else(|| FormatError::Unsupported(format!("{} loses its mesh during the frames", it.name)))?;
        let same = m.vertex_count() == first.vertex_count()
            && m.face_count() == first.face_count()
            && (0..faces).all(|f| m.face_vertices(f).eq(first.face_vertices(f)));
        if !same {
            return Err(FormatError::Unsupported(format!(
                "{} changes its polygons during the frames; an Alembic cache only moves points (export one frame)",
                it.name
            )));
        }
        positions.push(m.positions().iter().map(|p| p.to_array()).collect());
    }
    // A mesh that does not move is written once.
    if positions.windows(2).all(|w| w[0] == w[1]) {
        positions.truncate(1);
    }
    Ok(Some(Mesh { face_counts, face_indices, positions, uvs, normals: None }))
}

/// Objects for the items whose parent is `parent`, each with one entry per frame.
fn objects(frames: &[Vec<Item>], parent: Option<usize>, depth: usize) -> Result<Vec<Object>> {
    let Some(first) = frames.first() else { return Ok(Vec::new()) };
    if depth > MAX_DEPTH {
        return Ok(Vec::new());
    }
    let mut taken = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (i, it) in first.iter().enumerate() {
        if it.parent.filter(|p| *p < first.len() && *p != i) != parent {
            continue;
        }
        let per_frame: Vec<&Item> = frames.iter().filter_map(|f| f.get(i)).collect();
        let mut matrices: Vec<[f64; 16]> = per_frame.iter().map(|it| it.transform.matrix().as_dmat4().to_cols_array()).collect();
        if matrices.windows(2).all(|w| w[0] == w[1]) {
            matrices.truncate(1);
        }
        let name = unique(&it.name, &mut taken);
        let mut children = Vec::new();
        if let Some(mesh) = mesh_of(&per_frame)? {
            children.push(Object { name: format!("{name}Shape"), node: Node::Mesh(mesh), children: Vec::new() });
        }
        children.extend(objects(frames, Some(i), depth + 1)?);
        out.push(Object { name, node: Node::Xform(Xform { matrices, inherits: true }), children });
    }
    Ok(out)
}

/// An Alembic archive of `frames` (the same items at each frame, in the same order), sampled
/// `fps` times a second from `start` seconds.
pub fn write_frames(frames: &[Vec<Item>], fps: f64, start: f64) -> Result<Vec<u8>> {
    if frames.len() > MAX_FRAMES {
        return Err(FormatError::Unsupported(format!("at most {MAX_FRAMES} frames are written")));
    }
    let n = frames.first().map_or(0, Vec::len);
    if frames.iter().any(|f| f.len() != n) {
        return Err(FormatError::Unsupported("objects appear or disappear during the frames; export one frame".into()));
    }
    let archive = Archive { application: "ModelCraft".into(), fps, start, objects: objects(frames, None, 0)? };
    craft_abc::write(&archive, &Limits::default()).map_err(abc_err)
}
