//! Wireframe to geometry: a ball on every point of a mesh ("atoms") and a tube along every edge
//! ("bonds"), as one mesh of closed parts.
//!
//! Balls are latitude-longitude spheres with `sides` segments and half as many rings; tubes are
//! `sides`-sided prisms, capped when there are no balls to close them. Balls are patch 0 and tubes
//! patch 1, so each can have its own material. Edges of no length make no tube. The face count is
//! checked against [`MAX_RESULT_FACES`] before anything is built.

use glam::Vec3;

use crate::{MAX_RESULT_FACES, OpError, OpResult, PolyMesh, Polygon, rebuild};

/// Fewest and most sides of a ball or a tube.
pub const MIN_SIDES: u32 = 3;
pub const MAX_SIDES: u32 = 64;

/// What to make from the points and edges of a mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wireframe {
    pub atom_radius: f32,
    pub bond_radius: f32,
    pub sides: u32,
    pub atoms: bool,
    pub bonds: bool,
}

/// Rings of a ball with `sides` segments.
fn rings(sides: u32) -> u32 {
    (sides / 2).max(2)
}

/// The faces `w` makes from a mesh with `points` points and `edges` edges of some length.
pub fn face_count(w: &Wireframe, points: usize, edges: usize) -> usize {
    let sides = w.sides.clamp(MIN_SIDES, MAX_SIDES);
    let ball = sides as usize * rings(sides) as usize;
    let tube = sides as usize + if w.atoms && w.atom_radius > 0.0 { 0 } else { 2 };
    let a = if w.atoms && w.atom_radius > 0.0 { points.saturating_mul(ball) } else { 0 };
    let b = if w.bonds && w.bond_radius > 0.0 { edges.saturating_mul(tube) } else { 0 };
    a.saturating_add(b)
}

/// The balls and tubes of `m`'s points and edges.
pub fn wireframe(m: &PolyMesh, w: &Wireframe) -> OpResult {
    let sides = w.sides.clamp(MIN_SIDES, MAX_SIDES);
    let (atom_r, bond_r) = (w.atom_radius.abs(), w.bond_radius.abs());
    if !atom_r.is_finite() || !bond_r.is_finite() {
        return Err(OpError::Invalid("the radii must be numbers".into()));
    }
    let atoms = w.atoms && atom_r > 0.0;
    let bonds = w.bonds && bond_r > 0.0;
    if !atoms && !bonds {
        return Err(OpError::Invalid("nothing to make: turn on atoms or bonds, with a radius above zero".into()));
    }
    let edges: Vec<(Vec3, Vec3)> = (0..m.edge_count() as u32)
        .map(|e| {
            let (a, b) = m.edge_vertices(e);
            (m.position(a), m.position(b))
        })
        .filter(|(a, b)| a.distance_squared(*b) > 1e-20)
        .collect();
    let faces = face_count(&Wireframe { atom_radius: atom_r, bond_radius: bond_r, sides, atoms, bonds }, m.vertex_count(), edges.len());
    if faces > MAX_RESULT_FACES {
        return Err(OpError::TooLarge(faces));
    }
    let mut pos: Vec<Vec3> = Vec::new();
    let mut polys: Vec<Polygon> = Vec::with_capacity(faces);
    let face = |verts: Vec<u32>, patch: u32| {
        let mut p = Polygon::new(verts);
        p.patch = patch;
        p
    };
    if atoms {
        let r = rings(sides);
        for &c in m.positions() {
            let top = pos.len() as u32;
            pos.push(c + Vec3::Y * atom_r);
            // Rings 1..r-1 from the top, `sides` points each, then the bottom pole.
            for k in 1..r {
                let phi = std::f32::consts::PI * k as f32 / r as f32;
                for s in 0..sides {
                    let th = std::f32::consts::TAU * s as f32 / sides as f32;
                    pos.push(c + atom_r * Vec3::new(phi.sin() * th.cos(), phi.cos(), phi.sin() * th.sin()));
                }
            }
            let bottom = pos.len() as u32;
            pos.push(c - Vec3::Y * atom_r);
            let at = |k: u32, s: u32| top + 1 + (k - 1) * sides + s % sides;
            for s in 0..sides {
                polys.push(face(vec![top, at(1, s + 1), at(1, s)], 0));
                for k in 1..r - 1 {
                    polys.push(face(vec![at(k, s), at(k, s + 1), at(k + 1, s + 1), at(k + 1, s)], 0));
                }
                polys.push(face(vec![at(r - 1, s), at(r - 1, s + 1), bottom], 0));
            }
        }
    }
    if bonds {
        for (a, b) in &edges {
            let d = (*b - *a).normalize_or_zero();
            let u = d.any_orthonormal_vector();
            let v = d.cross(u);
            let start = pos.len() as u32;
            for end in [*a, *b] {
                for s in 0..sides {
                    let th = std::f32::consts::TAU * s as f32 / sides as f32;
                    pos.push(end + bond_r * (u * th.cos() + v * th.sin()));
                }
            }
            let ra = |s: u32| start + s % sides;
            let rb = |s: u32| start + sides + s % sides;
            for s in 0..sides {
                polys.push(face(vec![ra(s), ra(s + 1), rb(s + 1), rb(s)], 1));
            }
            if !atoms {
                polys.push(face((0..sides).rev().map(ra).collect(), 1));
                polys.push(face((0..sides).map(rb).collect(), 1));
            }
        }
    }
    rebuild(pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;

    /// The volume a closed mesh encloses (positive when its faces point outward).
    fn volume(m: &PolyMesh) -> f32 {
        m.triangulate().0.iter().map(|t| m.position(t[0]).dot(m.position(t[1]).cross(m.position(t[2]))) / 6.0).sum()
    }

    fn cube() -> PolyMesh {
        Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
    }

    fn w(atoms: bool, bonds: bool) -> Wireframe {
        Wireframe { atom_radius: 0.2, bond_radius: 0.05, sides: 8, atoms, bonds }
    }

    #[test]
    fn a_cube_becomes_eight_balls_and_twelve_tubes_facing_outward() {
        let c = cube();
        let out = wireframe(&c, &w(true, true)).unwrap();
        out.validate().unwrap();
        assert_eq!(out.face_count(), face_count(&w(true, true), 8, 12));
        assert_eq!(out.face_count(), 8 * 8 * 4 + 12 * 8);
        // Every part points outward: balls alone and capped tubes alone enclose positive volume.
        let balls = wireframe(&c, &w(true, false)).unwrap();
        let expected = 8.0 * 4.0 / 3.0 * std::f32::consts::PI * 0.2f32.powi(3);
        assert!(volume(&balls) > 0.7 * expected && volume(&balls) < expected, "{} against {expected}", volume(&balls));
        let tubes = wireframe(&c, &w(false, true)).unwrap();
        let expected = 12.0 * 2.0 * std::f32::consts::PI * 0.05f32.powi(2);
        assert!(volume(&tubes) > 0.85 * expected && volume(&tubes) < expected, "{} against {expected}", volume(&tubes));
        assert_eq!(tubes.face_count(), 12 * (8 + 2), "tubes without balls are capped");
        // The balls sit on the points and the tubes along the edges.
        let (lo, hi) = out.bounds();
        assert!((lo - Vec3::splat(-1.2)).abs().max_element() < 1e-4 && (hi - Vec3::splat(1.2)).abs().max_element() < 1e-4, "{lo} {hi}");
        // Balls are one patch, tubes another.
        let patches: std::collections::BTreeSet<u32> = (0..out.face_count() as u32).map(|f| out.patch(f)).collect();
        assert_eq!(patches.into_iter().collect::<Vec<_>>(), vec![0, 1]);
    }

    #[test]
    fn bad_settings_are_refused_or_clamped_and_the_size_is_bounded() {
        let c = cube();
        assert!(wireframe(&c, &w(false, false)).is_err());
        assert!(wireframe(&c, &Wireframe { atom_radius: 0.0, bond_radius: 0.0, ..w(true, true) }).is_err());
        assert!(wireframe(&c, &Wireframe { atom_radius: f32::NAN, ..w(true, true) }).is_err());
        let few = wireframe(&c, &Wireframe { sides: 0, ..w(true, true) }).unwrap();
        assert_eq!(few.face_count(), face_count(&Wireframe { sides: MIN_SIDES, ..w(true, true) }, 8, 12));
        let big = Primitive::Cube { size: Vec3::ONE, segments: 100 }.build().unwrap();
        assert!(matches!(wireframe(&big, &Wireframe { sides: MAX_SIDES, ..w(true, true) }), Err(OpError::TooLarge(_))));
    }
}
