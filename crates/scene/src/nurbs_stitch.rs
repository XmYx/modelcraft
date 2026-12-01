//! Stitching: several surfaces' meshes joined into one mesh with no cracks along the edges they
//! share.
//!
//! Two surfaces that meet along an edge are usually meshed with different points along it, so
//! welding equal points alone leaves T-junctions (a point of one mesh in the middle of an edge of
//! the other) and cracks. Stitching first puts every open-edge point of one mesh that lies on an
//! open edge of another (within the gap, away from that edge's ends) into the face of that edge, so
//! both sides of the seam have the same points; then points closer than the gap are joined (the
//! mean of each group), and faces that collapse are dropped.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use modelcraft_mesh::Polygon;
use modelcraft_ops::{OpError, PolyMesh};

/// Most meshes stitched at once.
pub const MAX_STITCH_PARTS: usize = 64;
/// Most points in all the meshes stitched at once.
pub const MAX_STITCH_POINTS: usize = 4_000_000;

/// Points in a spatial hash of cubes `cell` wide.
struct Grid {
    cell: f32,
    cells: HashMap<[i64; 3], Vec<u32>>,
}

impl Grid {
    fn key(&self, p: Vec3) -> [i64; 3] {
        [(p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64, (p.z / self.cell).floor() as i64]
    }
    fn insert(&mut self, p: Vec3, id: u32) {
        let k = self.key(p);
        self.cells.entry(k).or_default().push(id);
    }
    /// The points in the cells that the box from `lo` to `hi` touches.
    fn near(&self, lo: Vec3, hi: Vec3) -> Vec<u32> {
        let (a, b) = (self.key(lo), self.key(hi));
        let mut out = Vec::new();
        for x in a[0]..=b[0] {
            for y in a[1]..=b[1] {
                for z in a[2]..=b[2] {
                    if let Some(c) = self.cells.get(&[x, y, z]) {
                        out.extend_from_slice(c);
                    }
                }
            }
        }
        out
    }
}

fn find(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let up = parent[parent[i as usize] as usize];
        parent[i as usize] = up;
        i = up;
    }
    i
}

/// `parts` (each mesh with its matrix into one space) stitched into one mesh: open edges that run
/// along each other within `gap` are joined point for point.
pub fn stitch(parts: &[(&PolyMesh, Mat4)], gap: f32) -> Result<PolyMesh, OpError> {
    if parts.len() < 2 {
        return Err(OpError::Invalid("stitching needs at least two surfaces".into()));
    }
    if parts.len() > MAX_STITCH_PARTS {
        return Err(OpError::Invalid(format!("at most {MAX_STITCH_PARTS} surfaces are stitched at once")));
    }
    let total: usize = parts.iter().map(|(m, _)| m.vertex_count()).sum();
    if total > MAX_STITCH_POINTS {
        return Err(OpError::Invalid(format!("{total} points are too many to stitch at once")));
    }
    if !(gap.is_finite() && gap > 0.0) {
        return Err(OpError::Invalid("the stitching gap must be above zero".into()));
    }
    // Every point in the shared space, which part it is from, and every face as point numbers.
    let mut positions: Vec<Vec3> = Vec::with_capacity(total);
    let mut part_of: Vec<u16> = Vec::with_capacity(total);
    let mut faces: Vec<Vec<u32>> = Vec::new();
    // Open edges as (face, corner): the edge from that corner to the next.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (k, (m, matrix)) in parts.iter().enumerate() {
        let base = positions.len() as u32;
        positions.extend(m.positions().iter().map(|p| matrix.transform_point3(*p)));
        part_of.extend(std::iter::repeat_n(k as u16, m.vertex_count()));
        let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
        let first_face = faces.len();
        for f in 0..m.face_count() as u32 {
            let vs: Vec<u32> = m.face_vertices(f).map(|v| v + base).collect();
            for c in 0..vs.len() {
                let (a, b) = (vs[c], vs[(c + 1) % vs.len()]);
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
            faces.push(vs);
        }
        for (f, vs) in faces.iter().enumerate().skip(first_face) {
            for c in 0..vs.len() {
                let (a, b) = (vs[c], vs[(c + 1) % vs.len()]);
                if uses.get(&(a.min(b), a.max(b))) == Some(&1) {
                    open.push((f, c));
                }
            }
        }
    }
    // The points on open edges, hashed.
    let mut grid = Grid { cell: gap.max(1e-6) * 2.0, cells: HashMap::new() };
    let mut on_open = vec![false; positions.len()];
    for (f, c) in &open {
        let vs = &faces[*f];
        for v in [vs[*c], vs[(*c + 1) % vs.len()]] {
            if !on_open[v as usize] {
                on_open[v as usize] = true;
                grid.insert(positions[v as usize], v);
            }
        }
    }
    // Points of other parts that lie along an open edge go into its face, in order along the edge.
    let mut inserts: Vec<(usize, usize, Vec<u32>)> = Vec::new();
    for (f, c) in &open {
        let vs = &faces[*f];
        let (a, b) = (vs[*c], vs[(*c + 1) % vs.len()]);
        let (pa, pb) = (positions[a as usize], positions[b as usize]);
        let d = pb - pa;
        let len2 = d.length_squared();
        if len2 <= gap * gap {
            continue;
        }
        let pad = Vec3::splat(gap);
        let mut along: Vec<(f32, u32)> = grid
            .near(pa.min(pb) - pad, pa.max(pb) + pad)
            .into_iter()
            .filter(|v| part_of[*v as usize] != part_of[a as usize])
            .filter_map(|v| {
                let p = positions[v as usize];
                let t = (p - pa).dot(d) / len2;
                let off = (pa + d * t).distance(p);
                (off <= gap && p.distance(pa) > gap && p.distance(pb) > gap && t > 0.0 && t < 1.0).then_some((t, v))
            })
            .collect();
        if along.is_empty() {
            continue;
        }
        along.sort_by(|x, y| x.0.total_cmp(&y.0));
        along.dedup_by_key(|x| x.1);
        inserts.push((*f, *c, along.into_iter().map(|(_, v)| v).collect()));
    }
    // Apply the inserts face by face, last corner first so earlier corners keep their places.
    inserts.sort_by(|x, y| (x.0, std::cmp::Reverse(x.1)).cmp(&(y.0, std::cmp::Reverse(y.1))));
    for (f, c, vs) in inserts {
        if let Some(face) = faces.get_mut(f) {
            let at = (c + 1).min(face.len());
            face.splice(at..at, vs);
        }
    }
    // Join points closer than the gap: groups by union–find, each placed at its mean.
    let mut parent: Vec<u32> = (0..positions.len() as u32).collect();
    for v in 0..positions.len() as u32 {
        if !on_open[v as usize] {
            continue;
        }
        let p = positions[v as usize];
        for w in grid.near(p - Vec3::splat(gap), p + Vec3::splat(gap)) {
            if w != v && positions[w as usize].distance(p) <= gap {
                let (ra, rb) = (find(&mut parent, v), find(&mut parent, w));
                if ra != rb {
                    parent[ra.max(rb) as usize] = ra.min(rb);
                }
            }
        }
    }
    let roots: Vec<u32> = (0..positions.len() as u32).map(|v| find(&mut parent, v)).collect();
    let mut sum: HashMap<u32, (Vec3, f32)> = HashMap::new();
    for (v, r) in roots.iter().enumerate() {
        let e = sum.entry(*r).or_insert((Vec3::ZERO, 0.0));
        e.0 += positions[v];
        e.1 += 1.0;
    }
    let mut index: HashMap<u32, u32> = HashMap::new();
    let mut out: Vec<Vec3> = Vec::new();
    let mut polys: Vec<Polygon> = Vec::with_capacity(faces.len());
    for face in faces {
        let mut vs: Vec<u32> = Vec::with_capacity(face.len());
        for v in face {
            let r = roots[v as usize];
            let id = *index.entry(r).or_insert_with(|| {
                let (s, n) = sum.get(&r).copied().unwrap_or((Vec3::ZERO, 1.0));
                out.push(s / n.max(1.0));
                (out.len() - 1) as u32
            });
            if !vs.contains(&id) {
                vs.push(id);
            }
        }
        if vs.len() >= 3 {
            polys.push(Polygon::new(vs));
        }
    }
    PolyMesh::build(out, polys)
        .map(|(m, _)| m)
        .map_err(|e| OpError::Invalid(format!("the stitched mesh is not valid (do more than two surfaces meet along one edge?): {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs_object::{self, NurbsShape};

    fn open_edges_near_x(m: &PolyMesh, x: f32) -> usize {
        (0..m.edge_count() as u32)
            .filter(|e| m.is_boundary_edge(*e))
            .filter(|e| {
                let (a, b) = m.edge_vertices(*e);
                ((m.position(a).x + m.position(b).x) * 0.5 - x).abs() < 1e-3
            })
            .count()
    }

    #[test]
    fn two_patches_meshed_differently_are_stitched_without_a_crack() {
        // Two flat 2 × 2 patches side by side, sharing the edge x = 1, meshed 24 and 17 segments
        // each way: their points along that edge do not line up.
        let a = NurbsShape::Patch.surface().unwrap();
        let (ma, mb) = (a.mesh(24, 24).unwrap(), a.mesh(17, 17).unwrap());
        let along = |m: &PolyMesh, x: f32| m.positions().iter().filter(|p| (p.x - x).abs() < 1e-5).count();
        assert_ne!(along(&ma, 1.0), along(&mb, -1.0), "the meshes differ along the shared edge");
        let shift = Mat4::from_translation(Vec3::new(2.0, 0.0, 0.0));
        let welded_only = modelcraft_ops::connect::connect(&[(&ma, Mat4::IDENTITY), (&mb, shift)], 1e-4).unwrap();
        assert!(open_edges_near_x(&welded_only, 1.0) > 0, "welding alone leaves the seam open");
        let s = stitch(&[(&ma, Mat4::IDENTITY), (&mb, shift)], 1e-4).unwrap();
        assert_eq!(open_edges_near_x(&s, 1.0), 0, "the seam is closed");
        assert_eq!(s.face_count(), ma.face_count() + mb.face_count());
    }

    #[test]
    fn bad_stitches_are_refused() {
        let (m, _) = nurbs_object::tessellate(&NurbsShape::Patch.surface().unwrap(), 0.01).unwrap();
        assert!(stitch(&[(&m, Mat4::IDENTITY)], 0.01).is_err(), "one surface");
        assert!(stitch(&[(&m, Mat4::IDENTITY), (&m, Mat4::IDENTITY)], 0.0).is_err(), "no gap");
        assert!(stitch(&vec![(&m, Mat4::IDENTITY); MAX_STITCH_PARTS + 1], 0.01).is_err(), "too many");
    }
}
