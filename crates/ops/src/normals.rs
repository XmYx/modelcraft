//! Custom shading normals: set the normals of the corners at a selection to their faces'
//! normals (harden), to the average of the faces around each vertex (plain, or weighted by face
//! area), or back to automatic shading. The normals live on the mesh's corners
//! ([`PolyMesh::custom_normal`]); positions and topology are unchanged.

use glam::Vec3;
use modelcraft_mesh::NONE;

use crate::polyedit::Elements;
use crate::{OpResult, PolyMesh, clean_selection};

/// What [`set_normals`] gives the chosen corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NormalMode {
    /// Each corner takes its own face's normal: hard shading at the selection.
    Harden,
    /// Each corner takes the average of the normals of the faces around its vertex.
    Average,
    /// As [`NormalMode::Average`], with each face counted by its area, so large faces stay flat
    /// and small bevel faces take the bend.
    AreaWeighted,
    /// Automatic shading again (the viewport's angle and hard edges decide).
    Reset,
}

/// A face's normal scaled by its area (Newell's method; robust for non-planar polygons).
fn area_vector(m: &PolyMesh, f: u32) -> Vec3 {
    let mut n = Vec3::ZERO;
    for h in m.face_half_edges(f) {
        let a = m.position(m.origin(h));
        let b = m.position(m.dest(h));
        n += Vec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n * 0.5
}

/// The corners (interior half-edges) a selection reaches: the corners of the listed faces, at
/// the listed vertices, or at either end of the listed edges; every corner when `ids` is empty.
/// Out-of-range ids are skipped.
pub fn corners_of(m: &PolyMesh, elements: Elements, ids: &[u32]) -> Vec<bool> {
    let n = m.corner_count();
    if ids.is_empty() {
        return vec![true; n];
    }
    let mut hit = vec![false; n];
    let mut mark = |h: u32| {
        if let Some(c) = hit.get_mut(h as usize) {
            *c = true;
        }
    };
    let at_vertex = |v: u32, mark: &mut dyn FnMut(u32)| {
        for h in m.vertex_out(v) {
            if m.face_of(h) != NONE {
                mark(h);
            }
        }
    };
    match elements {
        Elements::Faces => {
            for f in clean_selection(ids, m.face_count()) {
                for h in m.face_half_edges(f) {
                    mark(h);
                }
            }
        }
        Elements::Vertices => {
            for v in clean_selection(ids, m.vertex_count()) {
                at_vertex(v, &mut mark);
            }
        }
        Elements::Edges => {
            for e in clean_selection(ids, m.edge_count()) {
                let h = m.edge_half_edge(e);
                at_vertex(m.origin(h), &mut mark);
                at_vertex(m.dest(h), &mut mark);
            }
        }
    }
    hit
}

/// Set the custom normals of the corners `elements`/`ids` reach (see [`corners_of`]) by `mode`;
/// the other corners keep theirs. Work is one pass over the corners and their vertex fans.
pub fn set_normals(m: &PolyMesh, mode: NormalMode, elements: Elements, ids: &[u32]) -> OpResult {
    let hit = corners_of(m, elements, ids);
    let n = m.corner_count();
    let mut normals: Vec<Vec3> = if m.has_custom_normals() { m.corner_normals().to_vec() } else { vec![Vec3::ZERO; n] };
    normals.resize(n, Vec3::ZERO);
    let face_n: Vec<Vec3> = (0..m.face_count() as u32).map(|f| m.face_normal(f)).collect();
    let face_a: Vec<Vec3> = if mode == NormalMode::AreaWeighted { (0..m.face_count() as u32).map(|f| area_vector(m, f)).collect() } else { Vec::new() };
    for (h, slot) in normals.iter_mut().enumerate() {
        if !hit.get(h).copied().unwrap_or(false) {
            continue;
        }
        let h = h as u32;
        let own = face_n.get(m.face_of(h) as usize).copied().unwrap_or(Vec3::ZERO);
        *slot = match mode {
            NormalMode::Reset => Vec3::ZERO,
            NormalMode::Harden => own,
            NormalMode::Average | NormalMode::AreaWeighted => {
                let table = if mode == NormalMode::Average { &face_n } else { &face_a };
                let sum: Vec3 = m.vertex_faces(m.origin(h)).filter_map(|f| table.get(f as usize).copied()).sum();
                sum.normalize_or(own)
            }
        };
    }
    let mut out = m.clone();
    out.set_custom_normals(&normals)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
    }

    #[test]
    fn harden_gives_each_corner_its_face_normal_and_reset_takes_it_away() {
        let c = cube();
        let hard = set_normals(&c, NormalMode::Harden, Elements::Faces, &[]).unwrap();
        assert!(hard.has_custom_normals());
        for f in 0..c.face_count() as u32 {
            for h in c.face_half_edges(f) {
                assert!(hard.custom_normal(h).unwrap().distance(c.face_normal(f)) < 1e-6);
            }
        }
        assert_eq!(hard.positions(), c.positions(), "positions are untouched");
        let back = set_normals(&hard, NormalMode::Reset, Elements::Faces, &[]).unwrap();
        assert!(!back.has_custom_normals(), "all automatic again drops the array");
        assert_eq!(back, c);
    }

    #[test]
    fn average_points_out_of_the_corner_and_only_the_selection_changes() {
        let c = cube();
        let v = 0;
        let avg = set_normals(&c, NormalMode::Average, Elements::Vertices, &[v]).unwrap();
        let p = c.position(v).normalize();
        let mut at_v = 0;
        for h in 0..c.corner_count() as u32 {
            match avg.custom_normal(h) {
                Some(n) => {
                    assert_eq!(c.origin(h), v);
                    assert!(n.distance(p) < 1e-5, "a cube corner averages to the diagonal: {n} vs {p}");
                    at_v += 1;
                }
                None => assert_ne!(c.origin(h), v),
            }
        }
        assert_eq!(at_v, 3);
        // Out-of-range ids reach nothing.
        assert!(!set_normals(&c, NormalMode::Harden, Elements::Vertices, &[999]).unwrap().has_custom_normals());
    }

    #[test]
    fn area_weighting_leans_towards_the_big_face() {
        // A big floor quad and a thin wall strip standing on its edge x = 1.
        let pos = vec![
            Vec3::new(-9.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(-9.0, 0.0, -1.0),
            Vec3::new(1.0, 0.1, 0.0),
            Vec3::new(1.0, 0.1, -1.0),
        ];
        let polys = vec![modelcraft_mesh::Polygon::new(vec![0, 1, 2, 3]), modelcraft_mesh::Polygon::new(vec![1, 4, 5, 2])];
        let m = PolyMesh::build(pos, polys).unwrap().0;
        let shared = 1;
        let plain = set_normals(&m, NormalMode::Average, Elements::Vertices, &[shared]).unwrap();
        let weighted = set_normals(&m, NormalMode::AreaWeighted, Elements::Vertices, &[shared]).unwrap();
        let h = (0..m.corner_count() as u32).find(|h| m.origin(*h) == shared).unwrap();
        let (a, w) = (plain.custom_normal(h).unwrap(), weighted.custom_normal(h).unwrap());
        assert!((a.dot(Vec3::Y) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4, "plain average is halfway: {a}");
        assert!(w.dot(Vec3::Y) > 0.99, "the floor is a hundred times bigger, so it wins: {w}");
    }

    #[test]
    fn edges_reach_the_corners_at_both_ends_and_normals_survive_a_rebuild() {
        let c = cube();
        let e = 0;
        let h = c.edge_half_edge(e);
        let ends = [c.origin(h), c.dest(h)];
        let hard = set_normals(&c, NormalMode::Harden, Elements::Edges, &[e]).unwrap();
        let count = (0..c.corner_count() as u32).filter(|h| hard.custom_normal(*h).is_some()).count();
        assert_eq!(count, 6, "three corners at each end");
        assert!((0..c.corner_count() as u32).all(|h| hard.custom_normal(h).is_none() || ends.contains(&c.origin(h))));
        // Through the polygon list and back (saving, and edits that rebuild every face).
        let again = PolyMesh::build(hard.positions().to_vec(), hard.to_polygons()).unwrap().0;
        assert_eq!(again.corner_normals(), hard.corner_normals());
        // Flipping turns them round with the face.
        let mut polys = hard.to_polygons();
        polys.iter_mut().for_each(modelcraft_mesh::Polygon::reverse);
        let flipped = PolyMesh::build(hard.positions().to_vec(), polys).unwrap().0;
        let sum = |m: &PolyMesh| m.corner_normals().iter().fold(Vec3::ZERO, |s, n| s + *n);
        assert!(sum(&flipped).distance(-sum(&hard)) < 1e-5);
    }

    #[test]
    fn mirroring_reflects_custom_normals_onto_the_other_half() {
        // A cube moved to the +X side, its corners averaged, mirrored across X.
        let c = cube();
        let avg = set_normals(&c, NormalMode::Average, Elements::Faces, &[]).unwrap();
        let mut moved = avg.clone();
        moved.set_positions(&avg.positions().iter().map(|p| *p + Vec3::X * 2.0).collect::<Vec<_>>()).unwrap();
        let both = crate::edit::mirror(&moved, 0, 1e-4).unwrap();
        assert_eq!(both.face_count(), 12);
        assert!(both.has_custom_normals());
        for h in 0..both.corner_count() as u32 {
            let p = both.position(both.origin(h));
            let n = both.custom_normal(h).unwrap();
            let src = (0..c.corner_count() as u32).find(|k| c.position(c.origin(*k)) == Vec3::new(p.x.abs() - 2.0, p.y, p.z)).unwrap();
            let mut want = avg.custom_normal(src).unwrap();
            if p.x < 0.0 {
                want.x = -want.x;
            }
            assert!(n.distance(want) < 1e-5, "at {p}: {n} vs {want}");
        }
    }

    #[test]
    fn hostile_normals_shade_automatically() {
        let mut c = cube();
        let mut ns = vec![Vec3::NAN; c.corner_count()];
        ns[0] = Vec3::new(0.0, 3.0, 0.0);
        c.set_custom_normals(&ns).unwrap();
        assert_eq!(c.custom_normal(0), Some(Vec3::Y), "normalized");
        assert!((1..c.corner_count() as u32).all(|h| c.custom_normal(h).is_none()));
        assert!(c.validate().is_ok());
        assert!(c.set_custom_normals(&[Vec3::Y]).is_err(), "one normal per corner");
    }
}
