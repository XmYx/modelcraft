//! Booleans with open surfaces and with face selections.
//!
//! An open surface (a plane, a sheet, a patch of faces) has no inside, but it has two sides: the
//! side its normals point to and the side behind. Where it reaches all the way across a mesh it
//! cuts that mesh in two, and the pieces on either side are told apart the same way as in a
//! closed boolean, by the other surface's normal along the cut. As a cutter, an open sheet stands
//! for the space its normals point into: Difference removes that side, Intersect keeps it, Slice
//! keeps both as separate shells. An open target keeps its open edges and is only trimmed (the
//! cutter adds no faces to a surface that has no inside to close).
//!
//! A sheet whose open edge ends inside the target's surface makes a cut that stops in the middle
//! of a face; that is refused with a message saying which mesh does not reach across, as is a
//! cutter that does not touch the target. Every result is rebuilt through [`PolyMesh::build`] and
//! checked: an edge on more than two faces, or a closed input left with holes, is an error.
//!
//! Face selections: the selected faces of a mesh can act on the rest of it ([`boolean_faces`]),
//! or another mesh can act on the selected faces with the rest left as it is
//! ([`boolean_faces_with`]).

use std::collections::{HashMap, HashSet};

use glam::{Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};

use super::core::{Outcome, Plan, boolean_plan};
use super::{BoolOp, Limits, TriMesh, to_tris};
use crate::{MAX_RESULT_FACES, OpError};

/// What a boolean that may involve open surfaces or a face selection makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutOp {
    /// Everything in either (closed meshes only).
    Union,
    /// The target without what the cutter covers (an open cutter: without the side its normals
    /// point to).
    #[default]
    Difference,
    /// Only what both cover.
    Intersect,
    /// Both of the above, as separate shells.
    Slice,
}

pub const CUT_OPS: &[&str] = &["union", "difference", "intersect", "slice"];

impl CutOp {
    pub fn name(self) -> &'static str {
        match self {
            CutOp::Union => "union",
            CutOp::Difference => "difference",
            CutOp::Intersect => "intersect",
            CutOp::Slice => "slice",
        }
    }
    pub fn from_name(n: &str) -> Option<CutOp> {
        [CutOp::Union, CutOp::Difference, CutOp::Intersect, CutOp::Slice].into_iter().find(|o| o.name() == n)
    }
    fn parts(self) -> Vec<BoolOp> {
        match self {
            CutOp::Union => vec![BoolOp::Union],
            CutOp::Difference => vec![BoolOp::Subtract],
            CutOp::Intersect => vec![BoolOp::Intersect],
            CutOp::Slice => vec![BoolOp::Subtract, BoolOp::Intersect],
        }
    }
}

impl From<BoolOp> for CutOp {
    fn from(op: BoolOp) -> CutOp {
        match op {
            BoolOp::Union => CutOp::Union,
            BoolOp::Subtract => CutOp::Difference,
            BoolOp::Intersect => CutOp::Intersect,
        }
    }
}

/// The result of a cut: the mesh, the edges along the intersection curve (vertex pairs of the
/// result) and which attempt succeeded (above 0: the cutter was moved by a hair).
#[derive(Clone, Debug)]
pub struct CutResult {
    pub mesh: PolyMesh,
    pub cut_edges: Vec<[u32; 2]>,
    pub attempt: usize,
}

impl CutResult {
    /// The result's edge ids along the intersection curve, sorted, without repeats.
    pub fn cut_edge_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.cut_edges.iter().filter_map(|[a, b]| self.mesh.find_edge(*a, *b)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

fn has_open_edges(m: &PolyMesh) -> bool {
    (0..m.edge_count() as u32).any(|e| m.is_boundary_edge(e))
}

/// Open edges of a triangle list: undirected edges used once.
fn tri_open(tris: &[[u32; 3]]) -> bool {
    let mut count: HashMap<(u32, u32), u32> = HashMap::with_capacity(tris.len() * 3);
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *count.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    count.values().any(|n| *n == 1)
}

fn flip(t: &mut TriMesh) {
    for tri in &mut t.tris {
        tri.swap(1, 2);
    }
    if let Some(u) = &mut t.uvs {
        for c in u {
            c.swap(1, 2);
        }
    }
}

/// A surface with no area (every triangle flat or the positions not numbers) cuts nothing.
fn check_area(t: &TriMesh, name: &str) -> Result<(), OpError> {
    if t.tris.is_empty() {
        return Err(OpError::Invalid(format!("{name} has no faces")));
    }
    if t.positions.iter().any(|p| !p.is_finite()) {
        return Err(OpError::Invalid(format!("{name} has a position that is not a number")));
    }
    let p = |i: u32| t.positions.get(i as usize).copied().unwrap_or(Vec3::ZERO);
    let area: f32 = t.tris.iter().map(|tri| (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0])).length()).sum();
    if !(area > 0.0 && area.is_finite()) {
        return Err(OpError::Invalid(format!("{name} has no area")));
    }
    Ok(())
}

/// Give a UV-less side zero UVs when the other has UVs, so the result keeps them.
fn match_uvs(a: &TriMesh, b: &mut TriMesh) {
    if a.uvs.is_some() && b.uvs.is_none() {
        b.uvs = Some(vec![[Vec2::ZERO; 3]; b.tris.len()]);
    }
}

/// Polygons of a boolean's triangles.
fn tri_polygons(t: &TriMesh) -> Vec<Polygon> {
    t.tris
        .iter()
        .enumerate()
        .map(|(i, tri)| {
            let mut p = match t.uvs.as_ref().and_then(|u| u.get(i)) {
                Some(uv) => Polygon::with_uvs(tri.to_vec(), uv.to_vec()),
                None => Polygon::new(tri.to_vec()),
            };
            p.patch = t.patches.get(i).copied().unwrap_or(0);
            p
        })
        .collect()
}

/// Build the result and insist that nothing had to be repaired on the way.
fn build_checked(positions: Vec<Vec3>, polys: Vec<Polygon>, closed: bool) -> Result<PolyMesh, OpError> {
    if polys.len() > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(polys.len()));
    }
    let n = polys.len();
    let (mesh, report) = PolyMesh::build(positions, polys)?;
    if report.dropped > 0 || report.flipped > 0 || report.detached > 0 || mesh.face_count() != n {
        return Err(OpError::Invalid("the boolean result could not be stitched into a clean surface".into()));
    }
    if mesh.face_count() == 0 {
        return Err(OpError::Invalid("nothing is left: the boolean removed every face".into()));
    }
    if closed && has_open_edges(&mesh) {
        return Err(OpError::Invalid(
            "the result would have holes: the faces that cut do not close off the region they cut (try another operation, or turn caps off)".into(),
        ));
    }
    Ok(mesh)
}

fn run_plan(a: &TriMesh, b: &TriMesh, plan: &Plan, limits: &Limits) -> Result<Outcome, OpError> {
    boolean_plan(a, b, plan, limits).map_err(OpError::from)
}

/// The boolean of `target` and `cutter`, either of which may be open. `caps` keeps the cutter's
/// faces where they close the cut (a closed target only); without caps the cut stays open.
pub fn combine_open(target: &PolyMesh, cutter: &PolyMesh, op: CutOp, caps: bool, limits: &Limits) -> Result<CutResult, OpError> {
    let ta = to_tris(target);
    let mut tb = to_tris(cutter);
    check_area(&ta, "the target")?;
    check_area(&tb, "the cutter")?;
    let (a_open, b_open) = (has_open_edges(target), has_open_edges(cutter));
    if op == CutOp::Union && (a_open || b_open) {
        return Err(OpError::Invalid("a union needs two closed meshes; an open surface can only cut (Difference, Intersect or Slice)".into()));
    }
    if b_open {
        // The sheet stands for the space its normals point into.
        flip(&mut tb);
    }
    match_uvs(&ta, &mut tb);
    let plan = Plan {
        parts: op.parts(),
        open: [a_open, b_open],
        keep_b: caps && !a_open,
        same_mesh: false,
        closed: caps && !a_open,
        must_cross: a_open || b_open,
        patch_offset: None,
        names: ["the target", "the cutter"],
    };
    let out = run_plan(&ta, &tb, &plan, limits)?;
    let mesh = build_checked(out.mesh.positions.clone(), tri_polygons(&out.mesh), plan.closed)?;
    Ok(CutResult { mesh, cut_edges: out.cut_edges, attempt: out.stats.attempt })
}

/// Check a face selection: not empty, every face in the mesh; returned sorted without repeats.
fn selection(m: &PolyMesh, faces: &[u32]) -> Result<Vec<u32>, OpError> {
    if faces.is_empty() {
        return Err(OpError::Invalid("select faces first".into()));
    }
    let nf = m.face_count() as u32;
    if let Some(f) = faces.iter().find(|f| **f >= nf) {
        return Err(OpError::Invalid(format!("face {f} is not in the mesh (it has {nf})")));
    }
    let mut s = faces.to_vec();
    s.sort_unstable();
    s.dedup();
    Ok(s)
}

/// The mesh's triangles split into those of the selected faces and those of the rest, over the
/// mesh's own vertex list.
fn split_tris(m: &PolyMesh, selected: &HashSet<u32>) -> (TriMesh, TriMesh) {
    let all = to_tris(m);
    let mut sel = TriMesh { positions: all.positions.clone(), uvs: all.uvs.as_ref().map(|_| Vec::new()), ..TriMesh::default() };
    let mut rest = sel.clone();
    let mut i = 0usize;
    for f in 0..m.face_count() as u32 {
        let n = m.face_vertices(f).count().saturating_sub(2);
        let into = if selected.contains(&f) { &mut sel } else { &mut rest };
        for k in i..(i + n).min(all.tris.len()) {
            into.tris.push(all.tris[k]);
            into.patches.push(all.patches.get(k).copied().unwrap_or(0));
            if let (Some(dst), Some(src)) = (&mut into.uvs, &all.uvs) {
                dst.push(src.get(k).copied().unwrap_or([Vec2::ZERO; 3]));
            }
        }
        i += n;
    }
    (sel, rest)
}

/// The selected faces of `m` act on the rest of it: a closed shell or a region joined to the
/// rest stands for what lies behind its faces, a separate open sheet for the side its normals
/// point to. Only faces of the two sets that do not share a vertex are tested for crossing, so
/// the faces around the selection's border do not cut each other. `caps` keeps the selected
/// faces where they close the cut.
pub fn boolean_faces(m: &PolyMesh, faces: &[u32], op: CutOp, caps: bool, limits: &Limits) -> Result<CutResult, OpError> {
    let faces = selection(m, faces)?;
    if faces.len() == m.face_count() {
        return Err(OpError::Invalid("the selected faces act on the rest of the mesh: leave some faces unselected".into()));
    }
    let set: HashSet<u32> = faces.iter().copied().collect();
    let (mut sel, rest) = split_tris(m, &set);
    check_area(&sel, "the selected faces")?;
    check_area(&rest, "the rest of the mesh")?;
    let used = |t: &TriMesh| t.tris.iter().flatten().copied().collect::<HashSet<u32>>();
    let glued = !used(&sel).is_disjoint(&used(&rest));
    let sheet = !glued && tri_open(&sel.tris);
    let target_open = if glued { has_open_edges(m) } else { tri_open(&rest.tris) };
    if op == CutOp::Union && (sheet || target_open) {
        return Err(OpError::Invalid("a union needs closed faces on both sides; an open surface can only cut (Difference, Intersect or Slice)".into()));
    }
    if op == CutOp::Slice && glued {
        return Err(OpError::Invalid("Slice needs the selected faces to be a separate sheet or shell, not joined to the rest of the mesh".into()));
    }
    if sheet {
        flip(&mut sel);
    }
    let plan = Plan {
        parts: op.parts(),
        open: [true, true],
        keep_b: caps && !target_open,
        same_mesh: true,
        // Checked below, so that a result with holes says so.
        closed: false,
        must_cross: true,
        patch_offset: Some(0),
        names: ["the rest of the mesh", "the selected faces"],
    };
    let out = run_plan(&rest, &sel, &plan, limits)?;
    let closed = caps && !target_open;
    let mesh = build_checked(out.mesh.positions.clone(), tri_polygons(&out.mesh), closed)?;
    if closed && super::volume(&out.mesh) < 0.0 {
        // Faces that face into what they enclose (a well pushed through the mesh) stand for
        // everything around it: a union with them is everything but a pocket, inside out.
        return Err(OpError::Invalid(
            "the result would be inside out: the selected faces face into the region they enclose (flip them, or use Intersect)".into(),
        ));
    }
    Ok(CutResult { mesh, cut_edges: out.cut_edges, attempt: out.stats.attempt })
}

/// `cutter` (already in `m`'s space) acts on the selected faces of `m`; the other faces stay as
/// they are, joined to the result along the selection's border. With every face selected this is
/// [`combine_open`]. The cutter must not cross the selection's border when its faces are kept.
pub fn boolean_faces_with(m: &PolyMesh, faces: &[u32], cutter: &PolyMesh, op: CutOp, caps: bool, limits: &Limits) -> Result<CutResult, OpError> {
    let faces = selection(m, faces)?;
    if faces.len() == m.face_count() {
        return combine_open(m, cutter, op, caps, limits);
    }
    let set: HashSet<u32> = faces.iter().copied().collect();
    let (sel, _) = split_tris(m, &set);
    let mut tb = to_tris(cutter);
    check_area(&sel, "the selected faces")?;
    check_area(&tb, "the cutter")?;
    let (m_open, b_open) = (has_open_edges(m), has_open_edges(cutter));
    if op == CutOp::Union && (m_open || b_open) {
        return Err(OpError::Invalid("a union needs two closed meshes; an open surface can only cut (Difference, Intersect or Slice)".into()));
    }
    if b_open {
        flip(&mut tb);
    }
    match_uvs(&sel, &mut tb);
    let patch_offset = (0..m.face_count() as u32).map(|f| m.patch(f)).max().map_or(0, |p| p.saturating_add(1));
    let plan = Plan {
        parts: op.parts(),
        open: [true, b_open],
        keep_b: caps && !m_open,
        same_mesh: false,
        // The selected faces are open where the rest joins them: only the whole is checked.
        closed: false,
        must_cross: true,
        patch_offset: Some(patch_offset),
        names: ["the selected faces", "the cutter"],
    };
    let out = run_plan(&sel, &tb, &plan, limits)?;
    // Join the untouched faces back on: a vertex of the mesh that the result kept is shared.
    let mut positions = out.mesh.positions.clone();
    let mut index: HashMap<u32, u32> = HashMap::new();
    for (i, o) in out.origin.iter().enumerate() {
        if let Some(v) = o {
            index.insert(*v, i as u32);
        }
    }
    let mut polys = tri_polygons(&out.mesh);
    let all = m.to_polygons();
    let uvs = out.mesh.uvs.is_some();
    for (f, mut p) in all.into_iter().enumerate() {
        if set.contains(&(f as u32)) {
            continue;
        }
        for v in &mut p.verts {
            *v = *index.entry(*v).or_insert_with(|| {
                positions.push(m.position(*v));
                (positions.len() - 1) as u32
            });
        }
        if !uvs {
            p.uvs = None;
        }
        polys.push(p);
    }
    if uvs && polys.iter().any(|p| p.uvs.is_none()) {
        for p in &mut polys {
            p.uvs = None;
        }
    }
    let mesh = build_checked(positions, polys, caps && !m_open)?;
    Ok(CutResult { mesh, cut_edges: out.cut_edges, attempt: out.stats.attempt })
}

#[cfg(test)]
#[path = "open_tests.rs"]
mod tests;
