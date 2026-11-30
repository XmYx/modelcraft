//! Tests of hair as polygons (cards, tubes) and of instanced fur.

use glam::{Mat4, Vec3};

use crate::{FurAlign, FurSpec, GeometrySpec, HairError, MAX_GEOMETRY_FACES, StrandShape, fur_matrices, strands_to_mesh};

/// `n` straight strands along +Y from roots spread along X, `pps` points each, `length` long.
fn straight(n: usize, pps: usize, length: f32) -> (Vec<Vec3>, Vec<Vec3>) {
    let mut points = Vec::new();
    for s in 0..n {
        for k in 0..pps {
            points.push(Vec3::new(s as f32, length * k as f32 / (pps - 1) as f32, 0.0));
        }
    }
    (points, vec![Vec3::Y; n])
}

/// A strand curling round a helix about +Y, root at the origin.
fn helix(pps: usize) -> Vec<Vec3> {
    (0..pps)
        .map(|k| {
            let a = k as f32 * 0.4;
            Vec3::new(a.cos() - 1.0, k as f32 * 0.05, a.sin())
        })
        .collect()
}

#[test]
fn cards_have_one_quad_per_segment_and_their_width_tapers() {
    let (points, normals) = straight(3, 5, 1.0);
    let spec = GeometrySpec { shape: StrandShape::Card, root_width: 0.2, tip_width: 0.1 };
    let mesh = strands_to_mesh(&points, 5, &normals, &spec).unwrap();
    assert_eq!(mesh.face_count(), 3 * 4);
    assert_eq!(mesh.vertex_count(), 3 * 5 * 2);
    let p = mesh.positions();
    // The root pair of the first strand is 0.2 apart, the tip pair 0.1.
    assert!(((p[1] - p[0]).length() - 0.2).abs() < 1e-5);
    assert!(((p[9] - p[8]).length() - 0.1).abs() < 1e-5);
    assert!(mesh.has_uvs(), "cards carry UVs across and along the strand");
}

#[test]
fn a_card_faces_away_from_the_surface() {
    // A strand lying along +X on a floor whose normal is +Y: the card must lie flat, facing up.
    let points = vec![Vec3::ZERO, Vec3::new(0.5, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)];
    let mesh = strands_to_mesh(&points, 3, &[Vec3::Y], &GeometrySpec::default()).unwrap();
    for f in 0..mesh.face_count() as u32 {
        let n = mesh.face_normal(f);
        assert!(n.dot(Vec3::Y) > 0.99, "face {f} has normal {n}");
    }
}

#[test]
fn a_tube_keeps_its_radius_along_a_curling_strand_and_does_not_twist() {
    let pps = 24;
    let strand = helix(pps);
    let spec = GeometrySpec { shape: StrandShape::Tube { sides: 6 }, root_width: 0.1, tip_width: 0.1 };
    let mesh = strands_to_mesh(&strand, pps, &[Vec3::Y], &spec).unwrap();
    assert_eq!(mesh.face_count(), (pps - 1) * 6);
    let p = mesh.positions();
    for (k, c) in strand.iter().enumerate() {
        for j in 0..6 {
            let r = (p[k * 6 + j] - *c).length();
            assert!((r - 0.05).abs() < 1e-4, "point {k} side {j} is {r} from the strand");
        }
    }
    // Parallel transport: the first ring vertex moves only a little from one ring to the next.
    for k in 1..pps {
        let step = (p[k * 6] - strand[k]).normalize().dot((p[(k - 1) * 6] - strand[k - 1]).normalize());
        assert!(step > 0.8, "the ring turned by acos({step}) between points {} and {k}", k - 1);
    }
    // Every face points outward from the strand.
    for f in 0..mesh.face_count() {
        let k = f / 6;
        let mid = (strand[k] + strand[k + 1]) * 0.5;
        let f = f as u32;
        assert!(mesh.face_normal(f).dot(mesh.face_center(f) - mid) > 0.0, "face {f} points inward");
    }
}

#[test]
fn a_zero_tip_width_still_makes_faces_with_area() {
    let (points, normals) = straight(1, 4, 1.0);
    let spec = GeometrySpec { shape: StrandShape::Tube { sides: 3 }, root_width: 0.1, tip_width: 0.0 };
    let mesh = strands_to_mesh(&points, 4, &normals, &spec).unwrap();
    for f in 0..mesh.face_count() as u32 {
        assert!(mesh.face_normal(f).length() > 0.5, "face {f} collapsed");
    }
}

#[test]
fn the_face_cap_is_checked_before_anything_is_made() {
    // Far more faces than allowed, from a small input: refused by count, before any allocation.
    let spec = GeometrySpec { shape: StrandShape::Tube { sides: 16 }, ..GeometrySpec::default() };
    let strands = MAX_GEOMETRY_FACES / 16 + 1;
    assert!(spec.face_count(strands, 2) > MAX_GEOMETRY_FACES);
    let normals = vec![Vec3::Y; strands];
    let points = vec![Vec3::ZERO; strands * 2];
    assert!(matches!(strands_to_mesh(&points, 2, &normals, &spec), Err(HairError::TooMany { what: "faces", .. })));
}

#[test]
fn hostile_input_is_an_error() {
    let (mut points, normals) = straight(2, 3, 1.0);
    let spec = GeometrySpec::default();
    assert!(strands_to_mesh(&points, 4, &normals, &spec).is_err(), "point count does not match");
    assert!(strands_to_mesh(&points, 1, &normals, &spec).is_err(), "one point is no strand");
    assert!(strands_to_mesh(&[], 3, &[], &spec).is_err(), "nothing to convert");
    let bad = GeometrySpec { shape: StrandShape::Tube { sides: 2 }, ..spec };
    assert!(strands_to_mesh(&points, 3, &normals, &bad).is_err(), "a tube needs three sides");
    let bad = GeometrySpec { root_width: f32::NAN, ..spec };
    assert!(strands_to_mesh(&points, 3, &normals, &bad).is_err());
    let bad = GeometrySpec { root_width: 0.0, ..spec };
    assert!(strands_to_mesh(&points, 3, &normals, &bad).is_err());
    points[2] = Vec3::new(f32::INFINITY, 0.0, 0.0);
    assert!(strands_to_mesh(&points, 3, &normals, &spec).is_err());
    let (points, _) = straight(2, 3, 1.0);
    assert!(strands_to_mesh(&points, 3, &[Vec3::Y, Vec3::NAN], &spec).is_err());
}

#[test]
fn degenerate_strands_do_not_break_the_mesh() {
    // Every point at the root, and a strand along its own normal: the frame falls back, the mesh builds.
    let points = vec![Vec3::ZERO; 4];
    let tube = GeometrySpec { shape: StrandShape::Tube { sides: 4 }, ..GeometrySpec::default() };
    let mesh = strands_to_mesh(&points, 4, &[Vec3::Y], &tube).unwrap();
    assert!(mesh.positions().iter().all(|p| p.is_finite()));
    let (points, normals) = straight(1, 3, 1.0);
    let mesh = strands_to_mesh(&points, 3, &normals, &GeometrySpec::default()).unwrap();
    assert!(mesh.positions().iter().all(|p| p.is_finite()));
}

#[test]
fn fur_copies_sit_at_the_roots_and_point_along_their_strands() {
    let (points, normals) = straight(4, 3, 2.0);
    let spec = FurSpec { size: 0.5, scale_by_length: true, size_variation: 0.0, random_roll: 0.0, ..FurSpec::default() };
    let m = fur_matrices(&points, 3, &normals, &spec).unwrap();
    assert_eq!(m.len(), 4);
    for (i, mat) in m.iter().enumerate() {
        assert!(mat.transform_point3(Vec3::ZERO).distance(points[i * 3]) < 1e-5);
        // +Y of the copy runs along the strand, scaled by size × length (0.5 × 2).
        let y = mat.transform_vector3(Vec3::Y);
        assert!((y - Vec3::Y).length() < 1e-4, "copy {i} has +Y {y}");
    }
}

#[test]
fn a_feather_lies_with_its_face_toward_the_surface_normal() {
    // A strand combed flat along +X over a floor: the copy's +Z must point up.
    let points = vec![Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)];
    let spec = FurSpec { random_roll: 0.0, size_variation: 0.0, scale_by_length: false, ..FurSpec::default() };
    let m = fur_matrices(&points, 2, &[Vec3::Y], &spec).unwrap();
    assert!(m[0].transform_vector3(Vec3::Z).normalize().dot(Vec3::Y) > 0.999);
    assert!(m[0].transform_vector3(Vec3::Y).normalize().dot(Vec3::X) > 0.999);
    // Aligned to the normal instead, +Y points up.
    let m = fur_matrices(&points, 2, &[Vec3::Y], &FurSpec { align: FurAlign::Normal, ..spec }).unwrap();
    assert!(m[0].transform_vector3(Vec3::Y).normalize().dot(Vec3::Y) > 0.999);
}

#[test]
fn fur_is_seeded_capped_and_skips_broken_strands() {
    let (mut points, normals) = straight(50, 2, 1.0);
    let spec = FurSpec { max_instances: 20, ..FurSpec::default() };
    let a = fur_matrices(&points, 2, &normals, &spec).unwrap();
    let b = fur_matrices(&points, 2, &normals, &spec).unwrap();
    assert_eq!(a.len(), 20, "the cap takes the first strands");
    assert_eq!(a, b, "the same seed places the same copies");
    let c = fur_matrices(&points, 2, &normals, &FurSpec { seed: 2, ..spec }).unwrap();
    assert_ne!(a, c, "another seed rolls them differently");
    points[1] = Vec3::NAN;
    let d = fur_matrices(&points, 2, &normals, &spec).unwrap();
    assert_eq!(d.len(), 19, "the broken strand is left out");
    assert!(d.iter().all(Mat4::is_finite));
    assert!(fur_matrices(&points, 2, &normals, &FurSpec { max_instances: u32::MAX, ..spec }).is_err());
    assert!(fur_matrices(&points, 2, &normals, &FurSpec { size: f32::NAN, ..spec }).is_err());
    let sane = FurSpec { size: f32::NAN, size_variation: 9.0, random_roll: -4.0, max_instances: u32::MAX, ..spec }.sanitized();
    assert!(sane.validate().is_ok());
}
