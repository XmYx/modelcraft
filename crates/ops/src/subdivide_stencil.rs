//! Subdivision stencils: every point of a mesh subdivided `levels` times as a fixed weighted sum
//! of the cage's points.
//!
//! The Catmull–Clark rules of [`crate::subdivide`] (borders kept as curves, semi-sharp creases
//! after DeRose, Kass and Truong 1998) are linear in the positions: the weights depend only on the
//! cage's topology and crease sharpness. So the refined points can be written once as sparse rows
//! of weights over the cage points and evaluated again and again as the cage moves (an animated,
//! sculpted or simulated cage) without subdividing anew; the GPU path evaluates them in a compute
//! pass. This module mirrors the rules of one subdivision level for weight rows instead of
//! positions and composes the levels; [`apply`] evaluates the result on the CPU, which is the
//! reference the GPU output is checked against, and the tests check it against
//! [`crate::subdivide::catmull_clark`] point for point.

use glam::Vec3;
use modelcraft_mesh::NONE;

use crate::subdivide::{MAX_LEVELS, catmull_clark, face_count_after};
use crate::{MAX_RESULT_FACES, OpError, PolyMesh};

/// Most stencil entries (weights) one table may hold.
pub const MAX_STENCIL_ENTRIES: usize = 64_000_000;

/// Every refined point as a weighted sum of cage points: point `i` is
/// `Σ weights[k] * cage[indices[k]]` for `k` in `offsets[i]..offsets[i + 1]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stencils {
    pub offsets: Vec<u32>,
    pub indices: Vec<u32>,
    pub weights: Vec<f32>,
    /// Points of the cage the table reads.
    pub cage_points: usize,
}

impl Stencils {
    /// Refined points.
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The weights of point `i`: (cage point, weight).
    pub fn row(&self, i: usize) -> impl Iterator<Item = (u32, f32)> + '_ {
        let (a, b) = (self.offsets.get(i).copied().unwrap_or(0) as usize, self.offsets.get(i + 1).copied().unwrap_or(0) as usize);
        let idx = self.indices.get(a..b).unwrap_or(&[]);
        let w = self.weights.get(a..b).unwrap_or(&[]);
        idx.iter().copied().zip(w.iter().copied())
    }

    fn identity(n: usize) -> Stencils {
        Stencils { offsets: (0..=n as u32).collect(), indices: (0..n as u32).collect(), weights: vec![1.0; n], cage_points: n }
    }

    fn empty(cage_points: usize) -> Stencils {
        Stencils { offsets: vec![0], cage_points, ..Stencils::default() }
    }
}

/// The refined mesh (its topology, edge tags, UVs and patches, with the CPU's positions) and the
/// stencils of its points over the cage `m`.
pub fn stencils(m: &PolyMesh, levels: u32) -> Result<(PolyMesh, Stencils), OpError> {
    let levels = levels.min(MAX_LEVELS);
    // Refuse what the subdivision itself would refuse, before building any table.
    let faces = face_count_after(m, levels);
    if faces > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(faces));
    }
    let mut mesh = m.clone();
    let mut table = Stencils::identity(m.vertex_count());
    for _ in 0..levels {
        table = one_level(&mesh, &table)?;
        mesh = catmull_clark(&mesh, 1)?;
        if table.len() != mesh.vertex_count() {
            return Err(OpError::Invalid(format!("the stencils hold {} points, the subdivided mesh {}", table.len(), mesh.vertex_count())));
        }
    }
    Ok((mesh, table))
}

/// Evaluate `s` for the cage points `cage` (missing points count as the origin).
pub fn apply(s: &Stencils, cage: &[Vec3]) -> Vec<Vec3> {
    (0..s.len()).map(|i| s.row(i).map(|(c, w)| cage.get(c as usize).copied().unwrap_or(Vec3::ZERO) * w).sum()).collect()
}

/// Append to `out` the row `Σ c * table[i]` over `terms`, merging repeated cage points.
fn push(out: &mut Stencils, table: &Stencils, terms: &[(u32, f32)], scratch: &mut Vec<(u32, f32)>) -> Result<(), OpError> {
    scratch.clear();
    for &(i, c) in terms {
        if c == 0.0 {
            continue;
        }
        scratch.extend(table.row(i as usize).map(|(idx, w)| (idx, w * c)));
    }
    scratch.sort_unstable_by_key(|(i, _)| *i);
    let start = out.indices.len();
    for &(i, w) in scratch.iter() {
        if out.indices.len() > start && out.indices.last() == Some(&i) {
            if let Some(last) = out.weights.last_mut() {
                *last += w;
            }
        } else {
            out.indices.push(i);
            out.weights.push(w);
        }
    }
    if out.indices.len() > MAX_STENCIL_ENTRIES {
        return Err(OpError::Invalid(format!("the subdivision stencils would hold more than {MAX_STENCIL_ENTRIES} weights")));
    }
    out.offsets.push(out.indices.len() as u32);
    Ok(())
}

/// The rows of the points of `m` subdivided once, from the rows of `m`'s own points: the rules of
/// `subdivide::once`, for weights. The new points come in its order: the old points moved, then
/// the edge points, then the face points.
fn one_level(m: &PolyMesh, table: &Stencils) -> Result<Stencils, OpError> {
    let (nv, ne, nf) = (m.vertex_count(), m.edge_count(), m.face_count());
    let tagged = m.has_edge_tags();
    let sharp: Vec<f32> = (0..ne as u32)
        .map(|e| {
            let h = m.edge_half_edge(e);
            if m.face_of(h) == NONE || m.face_of(m.twin(h)) == NONE {
                f32::INFINITY
            } else if tagged {
                m.edge_crease(e)
            } else {
                0.0
            }
        })
        .collect();
    let sharpness = |e: u32| sharp.get(e as usize).copied().unwrap_or(0.0);
    // A face point spelled out over the old points: the mean of the face's corners.
    let face_terms = |f: u32, c: f32, terms: &mut Vec<(u32, f32)>| {
        let k = m.face_len(f).max(1) as f32;
        terms.extend(m.face_vertices(f).map(|v| (v, c / k)));
    };
    let mut out = Stencils::empty(table.cage_points);
    let (mut terms, mut scratch): (Vec<(u32, f32)>, Vec<(u32, f32)>) = (Vec::new(), Vec::new());
    for v in 0..nv as u32 {
        terms.clear();
        let out_edges: Vec<u32> = m.vertex_out(v).collect();
        let k = out_edges.len() as f32;
        let mut ends: Vec<u32> = Vec::new();
        let (mut crease_sum, mut creases) = (0.0f32, 0u32);
        let mut on_border = false;
        for h in &out_edges {
            let s = sharpness(m.edge_of(*h));
            if s.is_infinite() {
                on_border = true;
                ends.push(m.dest(*h));
            } else if s > 0.0 {
                ends.push(m.dest(*h));
                crease_sum += s;
                creases += 1;
            }
        }
        // The smooth rule, (Q/k + 2R/k + (k − 3)P)/k: Q sums the face points around, R the edge
        // midpoints (over the outgoing half-edges, as `once` does).
        let smooth = |terms: &mut Vec<(u32, f32)>, scale: f32| {
            if scale == 0.0 {
                return;
            }
            for h in &out_edges {
                let f = m.face_of(*h);
                if f != NONE {
                    face_terms(f, scale / (k * k), terms);
                }
                terms.push((v, scale / (k * k)));
                terms.push((m.dest(*h), scale / (k * k)));
            }
            terms.push((v, scale * (k - 3.0) / k));
        };
        let sharp_rule = |terms: &mut Vec<(u32, f32)>, scale: f32| match ends.as_slice() {
            [a, b] => terms.extend([(*a, scale / 8.0), (*b, scale / 8.0), (v, scale * 6.0 / 8.0)]),
            _ => terms.push((v, scale)),
        };
        if k == 0.0 {
            terms.push((v, 1.0));
        } else if on_border {
            if ends.len() == 2 {
                sharp_rule(&mut terms, 1.0);
            } else {
                terms.push((v, 1.0));
            }
        } else if ends.len() < 2 {
            smooth(&mut terms, 1.0);
        } else {
            let vs = (crease_sum / creases.max(1) as f32).min(1.0);
            smooth(&mut terms, 1.0 - vs);
            sharp_rule(&mut terms, vs);
        }
        push(&mut out, table, &terms, &mut scratch)?;
    }
    for e in 0..ne as u32 {
        terms.clear();
        let h = m.edge_half_edge(e);
        let (a, b) = (m.origin(h), m.dest(h));
        let (f1, f2) = (m.face_of(h), m.face_of(m.twin(h)));
        let s = sharpness(e);
        if f1 == NONE || f2 == NONE || s >= 1.0 {
            terms.extend([(a, 0.5), (b, 0.5)]);
        } else {
            // The smooth edge point, (a + b + f1 + f2) / 4, blended toward the midpoint by s.
            let s = s.max(0.0);
            let smooth = 1.0 - s;
            terms.extend([(a, 0.25 * smooth + 0.5 * s), (b, 0.25 * smooth + 0.5 * s)]);
            face_terms(f1, 0.25 * smooth, &mut terms);
            face_terms(f2, 0.25 * smooth, &mut terms);
        }
        push(&mut out, table, &terms, &mut scratch)?;
    }
    for f in 0..nf as u32 {
        terms.clear();
        face_terms(f, 1.0, &mut terms);
        push(&mut out, table, &terms, &mut scratch)?;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "subdivide_stencil_tests.rs"]
mod tests;
