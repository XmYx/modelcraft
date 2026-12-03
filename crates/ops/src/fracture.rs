//! Voronoi fracture: break a closed mesh into pieces around seeded points.
//!
//! Seed points are drawn inside the mesh (rejection sampling in its bounds against the even-odd
//! inside test of [`TriBvh::contains`]). Each piece is the mesh cut down to the Voronoi cell of
//! one seed: for every other seed, [`trim_plane`] removes what lies past the plane halfway
//! between the two, and caps the cut, so every piece is closed. `gap` pulls each cut back from
//! the halfway plane by half its width, leaving a gap between neighbours. Pieces are joined into
//! one mesh, each with its own patch (piece `i` is patch `i`), so they can be told apart.
//!
//! Bounded before any work: at most [`MAX_PIECES`] seeds, a seed search of at most
//! [`SEED_TRIES`] tries per seed, and at most [`MAX_WORK`] face-cuts in all (pieces times
//! pieces times faces).

use glam::Vec3;

use crate::bvh::TriBvh;
use crate::trim::trim_plane;
use crate::{OpError, OpResult, PolyMesh, Polygon, rebuild};

/// Most pieces one fracture makes.
pub const MAX_PIECES: u32 = 256;
/// Tries per seed when looking for a point inside the mesh.
pub const SEED_TRIES: u32 = 64;
/// Most face-cuts one fracture does (pieces × (pieces − 1) × faces).
pub const MAX_WORK: usize = 200_000_000;

/// A small seeded generator (SplitMix64), the same on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Up to `count` points inside the closed mesh behind `bvh`, seeded. Fewer come back when the
/// mesh is thin or open and few tries land inside.
pub fn seeds(bvh: &TriBvh, count: u32, seed: u32) -> Vec<Vec3> {
    let Some((lo, hi)) = bvh.bounds() else { return Vec::new() };
    let count = count.min(MAX_PIECES);
    let mut rng = Rng(u64::from(seed).wrapping_mul(0xD1B5_4A32_D192_ED03) ^ 0x5851_F42D_4C95_7F2D);
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count.saturating_mul(SEED_TRIES) {
        if out.len() >= count as usize {
            break;
        }
        let p = lo + (hi - lo) * Vec3::new(rng.next(), rng.next(), rng.next());
        if bvh.contains(p) {
            out.push(p);
        }
    }
    out
}

/// The pieces of `m` around `pieces` seeded points, joined, with patch `i` for piece `i`.
/// Returns the mesh and how many pieces it has.
pub fn fracture(m: &PolyMesh, pieces: u32, seed: u32, gap: f32) -> Result<(PolyMesh, usize), OpError> {
    let pieces = pieces.clamp(1, MAX_PIECES);
    check_work(pieces as usize, m)?;
    let bvh = TriBvh::from_mesh(m, glam::Mat4::IDENTITY);
    let points = seeds(&bvh, pieces, seed);
    if points.is_empty() {
        return Err(OpError::Invalid("no point inside the mesh was found: fracture needs a closed mesh".into()));
    }
    cut(m, &points, gap)
}

/// The pieces of `m` around the given seed points (the first [`MAX_PIECES`] finite ones, a point
/// given twice counted once), joined, with patch `i` for piece `i`. A seed outside the mesh makes
/// no piece unless its cell reaches into it.
pub fn fracture_at(m: &PolyMesh, points: &[Vec3], gap: f32) -> Result<(PolyMesh, usize), OpError> {
    let mut seeds: Vec<Vec3> = Vec::new();
    for p in points.iter().filter(|p| p.is_finite()) {
        if seeds.len() >= MAX_PIECES as usize {
            break;
        }
        if !seeds.iter().any(|s| (*s - *p).length_squared() < 1e-12) {
            seeds.push(*p);
        }
    }
    if seeds.is_empty() {
        return Err(OpError::Invalid("there are no seed points: the points object inside has no points".into()));
    }
    check_work(seeds.len(), m)?;
    cut(m, &seeds, gap)
}

fn check_work(pieces: usize, m: &PolyMesh) -> Result<(), OpError> {
    let work = pieces.saturating_mul(pieces.saturating_sub(1)).saturating_mul(m.face_count());
    if work > MAX_WORK {
        return Err(OpError::Invalid(format!(
            "{pieces} pieces of a mesh of {} faces is more cutting than allowed ({MAX_WORK} face-cuts): use fewer pieces or fewer faces",
            m.face_count()
        )));
    }
    Ok(())
}

/// Cut `m` into the Voronoi cells of `points`.
fn cut(m: &PolyMesh, points: &[Vec3], gap: f32) -> Result<(PolyMesh, usize), OpError> {
    let gap = if gap.is_finite() { gap.clamp(0.0, 100_000.0) } else { 0.0 };
    let mut positions: Vec<Vec3> = Vec::new();
    let mut polygons: Vec<Polygon> = Vec::new();
    let mut made = 0usize;
    for (i, s) in points.iter().enumerate() {
        let mut cell = m.clone();
        let mut gone = false;
        for (j, t) in points.iter().enumerate() {
            if i == j {
                continue;
            }
            let normal = *t - *s;
            if normal.length_squared() < 1e-20 {
                continue;
            }
            let n = normal.normalize();
            let mid = (*s + *t) * 0.5 - n * (gap * 0.5);
            match trim_plane(&cell, mid, n, true) {
                Ok(c) => cell = c,
                // Nothing of this cell is left inside the mesh.
                Err(_) => {
                    gone = true;
                    break;
                }
            }
        }
        if gone || cell.face_count() == 0 {
            continue;
        }
        let first = positions.len() as u32;
        positions.extend_from_slice(cell.positions());
        for mut p in cell.to_polygons() {
            for v in &mut p.verts {
                *v += first;
            }
            p.patch = made as u32;
            polygons.push(p);
        }
        made += 1;
    }
    if made == 0 {
        return Err(OpError::Invalid("no piece was left".into()));
    }
    let out: OpResult = rebuild(positions, polygons);
    out.map(|m| (m, made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    fn cube() -> PolyMesh {
        Primitive::default_of("cube").unwrap().build().unwrap()
    }

    fn volume(m: &PolyMesh) -> f32 {
        let (tris, _) = m.triangulate();
        tris.iter().map(|t| m.position(t[0]).dot(m.position(t[1]).cross(m.position(t[2]))) / 6.0).sum()
    }

    #[test]
    fn given_points_seed_the_pieces_and_bad_points_are_left_out() {
        let m = cube();
        // Two points either side of x = 0 cut the cube in half there.
        let pts = [Vec3::new(-0.2, 0.0, 0.0), Vec3::new(0.2, 0.0, 0.0), Vec3::new(0.2, 0.0, 0.0), Vec3::splat(f32::NAN)];
        let (pieces, n) = fracture_at(&m, &pts, 0.0).unwrap();
        assert_eq!(n, 2, "a repeated point and a broken one make no piece");
        assert!((volume(&pieces) - volume(&m)).abs() < 1e-3 * volume(&m).abs());
        for f in 0..pieces.face_count() as u32 {
            let c = pieces.face_center(f);
            let side = if c.x < -1e-4 {
                0
            } else if c.x > 1e-4 {
                1
            } else {
                pieces.patch(f)
            };
            assert_eq!(pieces.patch(f), side, "piece 0 on the -X side");
        }
        assert!(fracture_at(&m, &[], 0.0).is_err());
        // More points than the cap are cut to it before any work.
        let many: Vec<Vec3> =
            (0..1000).map(|i| Vec3::new((i % 10) as f32 * 0.09 - 0.4, (i / 10 % 10) as f32 * 0.09 - 0.4, (i / 100) as f32 * 0.09 - 0.4)).collect();
        let tiny = Primitive::Cube { size: Vec3::splat(1.0), segments: 1 }.build().unwrap();
        let (_, n) = fracture_at(&tiny, &many, 0.0).unwrap();
        assert!(n <= MAX_PIECES as usize);
    }

    #[test]
    fn a_cube_breaks_into_closed_pieces_that_fill_it() {
        let m = cube();
        let (pieces, n) = fracture(&m, 8, 3, 0.0).unwrap();
        assert_eq!(n, 8);
        pieces.validate().unwrap();
        // Every piece is closed (no border edges) and the pieces fill the cube.
        assert!((0..pieces.edge_count() as u32).all(|e| !pieces.is_boundary_edge(e)), "every piece is capped");
        assert!((volume(&pieces) - volume(&m)).abs() < 1e-3 * volume(&m).abs(), "{} vs {}", volume(&pieces), volume(&m));
        // Each piece has its own patch.
        let patches: std::collections::BTreeSet<u32> = (0..pieces.face_count() as u32).map(|f| pieces.patch(f)).collect();
        assert_eq!(patches.len(), 8);
        // The same seed gives the same pieces; another seed does not.
        assert_eq!(fracture(&m, 8, 3, 0.0).unwrap().0.positions(), pieces.positions());
        assert_ne!(fracture(&m, 8, 4, 0.0).unwrap().0.positions(), pieces.positions());
    }

    #[test]
    fn a_gap_leaves_room_between_the_pieces() {
        let m = cube();
        let (gapped, _) = fracture(&m, 6, 1, 0.1).unwrap();
        assert!(volume(&gapped) < volume(&m) * 0.95, "the gaps take volume away");
        assert!(gapped.positions().iter().all(|p| p.is_finite()));
    }

    #[test]
    fn fracture_is_bounded_and_says_why() {
        let m = cube();
        // One piece is the whole mesh.
        let (one, n) = fracture(&m, 1, 0, 0.0).unwrap();
        assert_eq!(n, 1);
        assert!((volume(&one) - volume(&m)).abs() < 1e-4);
        // Hostile settings are clamped.
        assert!(fracture(&m, u32::MAX, 0, f32::NAN).is_ok());
        // Too much cutting is refused before any work.
        let dense = Primitive::Sphere { radius: 1.0, segments: 256, rings: 128 }.build().unwrap();
        let e = fracture(&dense, MAX_PIECES, 0, 0.0).unwrap_err();
        assert!(e.to_string().contains("face-cuts"), "{e}");
        // An open sheet has no inside.
        let plane = Primitive::default_of("plane").unwrap().build().unwrap();
        assert!(fracture(&plane, 4, 0, 0.0).is_err());
        // The seed search is capped: never more than the pieces asked for.
        let bvh = TriBvh::from_mesh(&m, glam::Mat4::IDENTITY);
        assert!(seeds(&bvh, 10, 0).len() <= 10);
        assert!(seeds(&TriBvh::default(), 10, 0).is_empty());
    }
}
