//! The coil primitive: a round tube wound around the Y axis, like a spring.
//!
//! The centre line climbs from `-height / 2` to `height / 2` while it turns `turns` times at
//! `radius` from the axis; a circle of `sides` points is swept along it with a frame whose normal
//! points away from the axis, so the tube does not twist. The ends are closed with flat caps
//! when `caps` is on. UVs: the wall fills the upper part of the sheet (around the tube across,
//! along the path up), the two caps sit side by side below it.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use crate::Polygon;
use crate::primitives_more::Parts;

/// Most points along the path of one coil (turns times segments per turn).
pub const MAX_PATH: u32 = 65_536;
/// Most wall faces of one coil (path steps times sides); the path is shortened to fit.
pub const MAX_FACES: u32 = 4_000_000;
/// Most turns.
pub const MAX_TURNS: f32 = 1_000.0;

/// The number of path steps for `turns` turns of `segments` steps each with `sides` around,
/// capped by [`MAX_PATH`] and [`MAX_FACES`].
pub fn path_steps(turns: f32, segments: u32, sides: u32) -> u32 {
    let want = (segments as f32 * turns).ceil() as u32;
    want.min(MAX_FACES / sides.max(1)).clamp(3, MAX_PATH)
}

/// The tube radius actually used: at most nine tenths of the radius, and at most just under half
/// of the rise per turn, so the coils never cut into the axis or into each other.
pub fn fit_tube(radius: f32, tube: f32, height: f32, turns: f32) -> f32 {
    let pitch = height / turns.max(1e-3);
    tube.min(radius * 0.9).min(pitch * 0.49).max(1e-4)
}

/// Build the coil parts. Lengths are expected clamped positive and `sides` at least 3.
pub(crate) fn coil(radius: f32, tube: f32, height: f32, turns: f32, segments: u32, sides: u32, caps: bool) -> Parts {
    let turns = if turns.is_finite() { turns.clamp(0.05, MAX_TURNS) } else { 3.0 };
    let tube = fit_tube(radius, tube, height, turns);
    let n = path_steps(turns, segments, sides);
    let mut pos = Vec::with_capacity(((n + 1) * sides) as usize);
    for i in 0..=n {
        let s = i as f32 / n as f32;
        let th = TAU * turns * s;
        let c = Vec3::new(th.cos() * radius, -height / 2.0 + height * s, -th.sin() * radius);
        // The tangent of the centre line, and the outward direction made square to it.
        let t = Vec3::new(-th.sin() * radius * TAU * turns, height, -th.cos() * radius * TAU * turns).normalize_or(Vec3::Y);
        let out = Vec3::new(th.cos(), 0.0, -th.sin());
        let nrm = (out - t * out.dot(t)).normalize_or(Vec3::X);
        let bin = t.cross(nrm);
        for j in 0..sides {
            let phi = TAU * j as f32 / sides as f32;
            pos.push(c + (nrm * phi.cos() + bin * phi.sin()) * tube);
        }
    }
    let at = |i: u32, j: u32| i * sides + j % sides;
    let wall_uv = |i: u32, j: u32| Vec2::new(j as f32 / sides as f32, 0.3 + 0.7 * i as f32 / n as f32);
    let mut polys = Vec::with_capacity((n * sides + 2) as usize);
    for i in 0..n {
        for j in 0..sides {
            // Along the path then around the tube would face inwards (tangent × binormal is minus
            // the normal); around first, then along, faces out.
            polys.push(Polygon::with_uvs(
                vec![at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)],
                vec![wall_uv(i, j), wall_uv(i, j + 1), wall_uv(i + 1, j + 1), wall_uv(i + 1, j)],
            ));
        }
    }
    if caps {
        let cap_uv = |cell: f32, j: u32| {
            let phi = TAU * j as f32 / sides as f32;
            Vec2::new(0.25 + cell * 0.5, 0.15) + Vec2::new(phi.cos(), phi.sin()) * 0.14
        };
        // The start faces back along the path (around reversed), the end faces forward.
        let start: Vec<u32> = (0..sides).rev().map(|j| at(0, j)).collect();
        let start_uv: Vec<Vec2> = (0..sides).rev().map(|j| cap_uv(0.0, j)).collect();
        polys.push(Polygon::with_uvs(start, start_uv));
        let end: Vec<u32> = (0..sides).map(|j| at(n, j)).collect();
        let end_uv: Vec<Vec2> = (0..sides).map(|j| cap_uv(1.0, j)).collect();
        polys.push(Polygon::with_uvs(end, end_uv));
    }
    (pos, polys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::Primitive;
    use crate::testutil::{closed, euler};
    use modelcraft_mesh::PolyMesh;

    fn signed_volume(m: &PolyMesh) -> f32 {
        let (tris, _) = m.triangulate();
        tris.iter().map(|[a, b, c]| m.position(*a).dot(m.position(*b).cross(m.position(*c))) / 6.0).sum()
    }

    #[test]
    fn a_capped_coil_is_a_closed_solid_facing_out() {
        let p = Primitive::default_of("coil").unwrap();
        let m = p.build().unwrap();
        m.validate().unwrap();
        assert!(closed(&m));
        assert_eq!(euler(&m), 2);
        assert!(m.has_uvs());
        let Primitive::Coil { radius, tube, height, turns, sides, .. } = p else { panic!("not a coil") };
        // About the volume of a straight tube of the same length: the cross-section's area times
        // L. The cross-section is a polygon of `sides` corners, (n/2)·r²·sin(2π/n), not π r².
        // (The bounding-box test in `primitives` cannot judge a coil, whose inner wall faces the
        // axis; this signed volume is what shows the faces point out.)
        let length = ((TAU * radius * turns).powi(2) + height * height).sqrt();
        let n = sides as f32;
        let expect = 0.5 * n * (TAU / n).sin() * tube * tube * length;
        let v = signed_volume(&m);
        assert!(v > 0.0, "faces point outwards");
        assert!((v - expect).abs() / expect < 0.05, "{v} vs {expect}");
        for uv in m.corner_uvs() {
            assert!((-1e-4..=1.0001).contains(&uv.x) && (-1e-4..=1.0001).contains(&uv.y), "uv {uv}");
        }
    }

    #[test]
    fn it_climbs_and_turns_as_asked() {
        let p = Primitive::Coil { radius: 2.0, tube: 0.2, height: 6.0, turns: 3.0, segments: 24, sides: 8, caps: false };
        let m = p.build().unwrap();
        let (lo, hi) = m.bounds();
        assert!(hi.y - lo.y > 6.0 && hi.y - lo.y < 6.5, "the height plus some of the tube: {lo} {hi}");
        assert!((hi.x - 2.2).abs() < 0.05, "{hi}");
        assert_eq!(m.face_count(), 3 * 24 * 8);
        assert_eq!((0..m.edge_count() as u32).filter(|e| m.is_boundary_edge(*e)).count(), 16, "two open ends of eight edges");
    }

    #[test]
    fn hostile_numbers_stay_bounded() {
        assert_eq!(path_steps(1e9, 1024, 1), MAX_PATH);
        assert_eq!(path_steps(0.0, 0, 8), 3);
        assert!(path_steps(1e9, 1024, 1024) * 1024 <= MAX_FACES);
        assert!(fit_tube(1.0, 5.0, 1.0, 10.0) < 0.05, "a tube too fat for the coils is thinned");
        for p in [
            Primitive::Coil { radius: f32::NAN, tube: f32::INFINITY, height: -1.0, turns: f32::NAN, segments: 0, sides: 0, caps: true },
            Primitive::Coil { radius: 1.0, tube: 0.1, height: 1.0, turns: 1e9, segments: u32::MAX, sides: u32::MAX, caps: true },
        ] {
            let m = p.build().unwrap();
            m.validate().unwrap();
            assert!(m.face_count() <= MAX_FACES as usize + 2);
        }
    }
}
