//! Parts of a mesh: copy a set of faces out as a mesh of its own, and find the connected shells
//! (sets of faces joined by edges). UVs, colours and patches stay with the faces.

use std::collections::HashSet;

use modelcraft_mesh::NONE;

use crate::edit::{compact, polys_of};
use crate::{OpError, OpResult, PolyMesh, clean_selection};

/// Most shells one mesh may be split into.
pub const MAX_SHELLS: usize = 1_000;

/// A mesh of only the listed faces (out-of-range indices are ignored), with the vertices they
/// use renumbered.
pub fn extract_faces(m: &PolyMesh, faces: &[u32]) -> OpResult {
    let keep: HashSet<u32> = clean_selection(faces, m.face_count()).into_iter().collect();
    if keep.is_empty() {
        return Err(OpError::Invalid("there are no faces to take".into()));
    }
    let (pos, polys) = polys_of(m);
    compact(pos, polys.into_iter().enumerate().filter(|(f, _)| keep.contains(&(*f as u32))).map(|(_, p)| p).collect())
}

/// The faces of each connected shell (faces that share an edge belong together), in order of
/// their lowest face. Refused when there would be more than [`MAX_SHELLS`].
pub fn shells(m: &PolyMesh) -> Result<Vec<Vec<u32>>, OpError> {
    let n = m.face_count();
    let mut shell = vec![u32::MAX; n];
    let mut out: Vec<Vec<u32>> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for start in 0..n as u32 {
        if shell.get(start as usize).is_some_and(|s| *s != u32::MAX) {
            continue;
        }
        if out.len() >= MAX_SHELLS {
            return Err(OpError::Invalid(format!("the mesh has more than {MAX_SHELLS} separate parts")));
        }
        let k = out.len() as u32;
        let mut faces = Vec::new();
        stack.clear();
        stack.push(start);
        if let Some(s) = shell.get_mut(start as usize) {
            *s = k;
        }
        // A face is marked when it is pushed, so each face is visited once.
        while let Some(f) = stack.pop() {
            faces.push(f);
            for h in m.face_half_edges(f) {
                let g = m.face_of(m.twin(h));
                if g == NONE {
                    continue;
                }
                if let Some(s) = shell.get_mut(g as usize)
                    && *s == u32::MAX
                {
                    *s = k;
                    stack.push(g);
                }
            }
        }
        faces.sort_unstable();
        out.push(faces);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use glam::{Mat4, Vec3};

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::ONE, segments: 1 }.build().unwrap()
    }

    #[test]
    fn one_face_comes_out_with_its_uvs_and_patch() {
        let m = cube();
        let out = extract_faces(&m, &[2]).unwrap();
        assert_eq!((out.face_count(), out.vertex_count()), (1, 4));
        assert!(out.has_uvs());
        assert_eq!(out.patch(0), m.patch(2));
        assert!(extract_faces(&m, &[]).is_err());
        assert!(extract_faces(&m, &[99]).is_err());
    }

    #[test]
    fn two_cubes_are_two_shells_and_every_face_is_in_one() {
        let (a, b) = (cube(), cube());
        let both = crate::connect::connect(&[(&a, Mat4::IDENTITY), (&b, Mat4::from_translation(Vec3::X * 3.0))], 0.0).unwrap();
        let s = shells(&both).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s.iter().map(Vec::len).sum::<usize>(), 12);
        let all: HashSet<u32> = s.iter().flatten().copied().collect();
        assert_eq!(all.len(), 12);
        assert_eq!(shells(&cube()).unwrap().len(), 1);
        assert!(shells(&PolyMesh::default()).unwrap().is_empty());
    }

    #[test]
    fn too_many_shells_are_refused() {
        let n = MAX_SHELLS + 1;
        let pos: Vec<Vec3> = (0..n)
            .flat_map(|i| [Vec3::new(i as f32 * 2.0, 0.0, 0.0), Vec3::new(i as f32 * 2.0 + 1.0, 0.0, 0.0), Vec3::new(i as f32 * 2.0, 1.0, 0.0)])
            .collect();
        let faces: Vec<Vec<u32>> = (0..n as u32).map(|i| vec![i * 3, i * 3 + 1, i * 3 + 2]).collect();
        let m = PolyMesh::from_faces(pos, &faces).unwrap();
        assert!(shells(&m).is_err());
    }
}
