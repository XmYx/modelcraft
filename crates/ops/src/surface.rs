//! Surface materials: painting material slots onto the faces of a mesh.
//!
//! Every face carries a slot ([`PolyMesh::material`]): 0 is the object's own material, 1 and up
//! are the object's surface materials in order. A brush stroke is a list of stamp points in the
//! mesh's space; each stamp paints the face nearest to its point (when it lies within the radius)
//! and every face whose centre lies within the radius. Stamping the points in order gives the same
//! faces every time, so a stroke is one history step that replays exactly.
//!
//! Operations that rebuild a mesh keep the slot of every face they keep, and subdivision gives
//! each new face the slot of the face it came from. When an operation drops the slots altogether
//! (it builds its faces anew), [`carry`] gives each new face the slot of the nearest face of the
//! mesh before it.

use std::collections::HashMap;

use glam::{Mat4, Vec3};

use crate::bvh::TriBvh;
use crate::{OpError, OpResult, PolyMesh};

/// Highest slot a face may be painted with (an object has at most this many surface materials
/// besides its own).
pub const MAX_SLOT: u32 = 63;
/// Most stamps in one stroke.
pub const MAX_STAMPS: usize = 100_000;
/// Most faces one stroke may look at in the grid, in the brush's reach or not.
pub const MAX_LOOKS: usize = 200_000_000;

fn check_slot(slot: u32) -> Result<(), OpError> {
    if slot > MAX_SLOT {
        return Err(OpError::Invalid(format!("material slot {slot} is out of range (0 to {MAX_SLOT})")));
    }
    Ok(())
}

/// The slot of every face (all 0 when none is painted).
pub fn slots(m: &PolyMesh) -> Vec<u32> {
    if m.has_materials() { m.face_materials().to_vec() } else { vec![0; m.face_count()] }
}

fn with_slots(m: &PolyMesh, slots: &[u32]) -> OpResult {
    let mut out = m.clone();
    out.set_materials(slots)?;
    Ok(out)
}

/// The faces a stroke paints, in increasing order.
pub fn stroke_faces(m: &PolyMesh, points: &[Vec3], radius: f32) -> Result<Vec<u32>, OpError> {
    if !(radius.is_finite() && radius > 1e-9) {
        return Err(OpError::Invalid("the brush needs a positive radius".into()));
    }
    if points.len() > MAX_STAMPS {
        return Err(OpError::Invalid(format!("a stroke can have at most {MAX_STAMPS} stamps")));
    }
    let nf = m.face_count();
    if nf == 0 || points.is_empty() {
        return Ok(Vec::new());
    }
    let r = radius;
    // A grid of face centres, cells one radius wide.
    let key = |p: Vec3| ((p.x / r).floor().clamp(-1e9, 1e9) as i32, (p.y / r).floor().clamp(-1e9, 1e9) as i32, (p.z / r).floor().clamp(-1e9, 1e9) as i32);
    let centres: Vec<Vec3> = (0..nf as u32).map(|f| m.face_center(f)).collect();
    let mut grid: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
    for (f, c) in centres.iter().enumerate() {
        if c.is_finite() {
            grid.entry(key(*c)).or_default().push(f as u32);
        }
    }
    let (_, owner) = m.triangulate();
    let bvh = TriBvh::from_mesh(m, Mat4::IDENTITY);
    let mut hit = vec![false; nf];
    let mut looked = 0usize;
    for p in points.iter().filter(|p| p.is_finite()) {
        // The face under the stamp.
        if let Some(h) = bvh.closest(*p)
            && h.distance < r
            && let Some(f) = owner.get(h.tri as usize)
            && let Some(s) = hit.get_mut(*f as usize)
        {
            *s = true;
        }
        let (cx, cy, cz) = key(*p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &f in grid.get(&(cx + dx, cy + dy, cz + dz)).into_iter().flatten() {
                        looked += 1;
                        if centres.get(f as usize).is_some_and(|c| c.distance(*p) < r)
                            && let Some(s) = hit.get_mut(f as usize)
                        {
                            *s = true;
                        }
                    }
                }
            }
        }
        if looked > MAX_LOOKS {
            return Err(OpError::Invalid("the stroke covers too much of the mesh; use a smaller brush or Fill Material".into()));
        }
    }
    Ok(hit.iter().enumerate().filter(|(_, h)| **h).map(|(f, _)| f as u32).collect())
}

/// Paint `slot` on the faces under a stroke.
pub fn stroke(m: &PolyMesh, points: &[Vec3], radius: f32, slot: u32) -> OpResult {
    check_slot(slot)?;
    let faces = stroke_faces(m, points, radius)?;
    // An empty list would mean every face to a fill; a stroke that touched nothing paints nothing.
    if faces.is_empty() {
        return Ok(m.clone());
    }
    fill(m, &faces, slot)
}

/// Give the listed faces (every face when empty) `slot`. Faces out of range are an error.
pub fn fill(m: &PolyMesh, faces: &[u32], slot: u32) -> OpResult {
    check_slot(slot)?;
    let nf = m.face_count();
    if let Some(f) = faces.iter().find(|f| **f as usize >= nf) {
        return Err(OpError::Invalid(format!("face {f} does not exist (the mesh has {nf})")));
    }
    let mut s = slots(m);
    if faces.is_empty() {
        s.iter_mut().for_each(|x| *x = slot);
    } else {
        for f in faces {
            if let Some(x) = s.get_mut(*f as usize) {
                *x = slot;
            }
        }
    }
    with_slots(m, &s)
}

/// The connected faces around `seed` that have its slot (across shared edges): what a bucket
/// fill paints. Empty when the face does not exist.
pub fn region(m: &PolyMesh, seed: u32) -> Vec<u32> {
    let nf = m.face_count();
    if seed as usize >= nf {
        return Vec::new();
    }
    let want = m.material(seed);
    let mut seen = vec![false; nf];
    let mut stack = vec![seed];
    let mut out = Vec::new();
    if let Some(s) = seen.get_mut(seed as usize) {
        *s = true;
    }
    while let Some(f) = stack.pop() {
        out.push(f);
        for h in m.face_half_edges(f) {
            let g = m.face_of(m.twin(h));
            if let Some(s) = seen.get_mut(g as usize)
                && !*s
                && m.material(g) == want
            {
                *s = true;
                stack.push(g);
            }
        }
    }
    out.sort_unstable();
    out
}

/// Every face in the patch of `seed`. Empty when the face does not exist.
pub fn patch_faces(m: &PolyMesh, seed: u32) -> Vec<u32> {
    if seed as usize >= m.face_count() {
        return Vec::new();
    }
    let p = m.patch(seed);
    (0..m.face_count() as u32).filter(|f| m.patch(*f) == p).collect()
}

/// Take slot `removed` out: its faces go back to slot 0 and the slots above it move down one,
/// as the object's list of surface materials does when one is deleted.
pub fn remove_slot(m: &PolyMesh, removed: u32) -> OpResult {
    if removed == 0 || removed > MAX_SLOT {
        return Err(OpError::Invalid(format!("material slot {removed} cannot be removed (1 to {MAX_SLOT})")));
    }
    let s: Vec<u32> = slots(m)
        .into_iter()
        .map(|x| match x.cmp(&removed) {
            std::cmp::Ordering::Less => x,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => x - 1,
        })
        .collect();
    with_slots(m, &s)
}

/// `out` with the slots of `before` where `out` has none: each face takes the slot of the face of
/// `before` nearest to its centre. Returns `out` unchanged when it has slots of its own or
/// `before` has none.
pub fn carry(before: &PolyMesh, out: PolyMesh) -> PolyMesh {
    if !before.has_materials() || out.has_materials() || out.face_count() == 0 {
        return out;
    }
    let (_, owner) = before.triangulate();
    let bvh = TriBvh::from_mesh(before, Mat4::IDENTITY);
    let s: Vec<u32> = (0..out.face_count() as u32)
        .map(|f| {
            let c = out.face_center(f);
            bvh.closest(c).and_then(|h| owner.get(h.tri as usize)).map_or(0, |g| before.material(*g))
        })
        .collect();
    let mut out = out;
    // The list has one slot per face, so this cannot fail; if it did, `out` keeps slot 0.
    let _ = out.set_materials(&s);
    out
}

/// How many faces have each slot, from 0 up to the highest used.
pub fn usage(m: &PolyMesh) -> Vec<usize> {
    let mut out = vec![m.face_count()];
    if !m.has_materials() {
        return out;
    }
    out = Vec::new();
    for s in m.face_materials() {
        let i = (*s).min(MAX_SLOT) as usize;
        if out.len() <= i {
            out.resize(i + 1, 0);
        }
        if let Some(n) = out.get_mut(i) {
            *n += 1;
        }
    }
    out
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
