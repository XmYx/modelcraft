//! Sparse volumes checked against closed forms: the distance to a sphere and a box, booleans that
//! join or pierce, smoothing that keeps the volume, the caps.

use glam::{Mat4, Vec3};

use crate::PolyMesh;
use crate::implicit::Blend;
use crate::primitives::Primitive;
use crate::remesh::volume;
use crate::sparse_volume::*;
use crate::testutil::{closed, euler};

fn sphere(radius: f32) -> PolyMesh {
    Primitive::Sphere { radius, segments: 64, rings: 32 }.build().unwrap()
}

/// A mesh moved so the middle of its box is at `at`.
fn centred(mut m: PolyMesh, at: Vec3) -> PolyMesh {
    let (lo, hi) = m.bounds();
    let shift = at - (lo + hi) * 0.5;
    m.map_positions(|_, p| p + shift);
    m
}

fn sdf(m: &PolyMesh, voxel: f32) -> SparseGrid {
    from_mesh(m, GridClass::Sdf, voxel, DEFAULT_BAND, true).unwrap()
}

/// Every stored voxel with its position.
fn voxels(g: &SparseGrid) -> Vec<(Vec3, f32)> {
    let mut out = Vec::new();
    for (key, leaf) in g.leaves() {
        for (n, v) in leaf.iter().enumerate() {
            let (x, y, z) = ((n % 8) as i32, ((n / 8) % 8) as i32, (n / 64) as i32);
            out.push((g.local([key[0] * 8 + x, key[1] * 8 + y, key[2] * 8 + z]), *v));
        }
    }
    out
}

#[test]
fn a_sphere_mesh_gives_its_signed_distance_within_half_a_voxel() {
    let voxel = 0.1;
    let g = sdf(&sphere(1.0), voxel);
    assert_eq!(g.class(), GridClass::Sdf);
    assert!((g.background() - 0.3).abs() < 1e-6);
    let mut checked = 0;
    for (p, v) in voxels(&g) {
        let exact = p.length() - 1.0;
        if exact.abs() < g.background() - voxel {
            assert!((v - exact).abs() < 0.5 * voxel, "at {p}: {v} vs {exact}");
            checked += 1;
        }
        // The sign is right everywhere, the band included.
        if exact < -0.05 {
            assert!(v < 0.0, "inside at {p}: {v}");
        } else if exact > 0.05 {
            assert!(v > 0.0, "outside at {p}: {v}");
        }
    }
    assert!(checked > 1000, "{checked}");
    assert_eq!(g.sample(Vec3::ZERO), -g.background(), "deep inside is the band's inside value");
    assert_eq!(g.sample(Vec3::splat(3.0)), g.background(), "far outside is the background");
    // The interior is stored too, and empty space is not.
    assert!(g.leaf_count() < 27 * 27 * 27 / 8);
}

#[test]
fn a_cube_goes_to_a_volume_and_back_within_a_voxel() {
    let voxel = 0.1;
    let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let cube = centred(cube, Vec3::ZERO);
    let g = sdf(&cube, voxel);
    let (m, cell) = to_mesh(&g, 0.0, 0.0).unwrap();
    assert!((cell - voxel).abs() < 1e-6);
    m.validate().unwrap();
    assert!(closed(&m));
    assert_eq!(euler(&m), 2);
    for p in m.positions() {
        let q = p.abs() - Vec3::ONE;
        let d = q.max(Vec3::ZERO).length() + q.max_element().min(0.0);
        assert!(d.abs() < voxel, "{p} is {d} from the cube");
    }
    let v = volume(&m);
    assert!(v > 0.0 && (v - 8.0).abs() < 0.03 * 8.0, "{v}");
}

#[test]
fn the_union_of_two_spheres_meshes_back_to_one_closed_surface() {
    let voxel = 0.08;
    let a = sdf(&sphere(1.0), voxel);
    let u = combine(&a, &a, Mat4::from_translation(Vec3::new(1.2, 0.0, 0.0)), Blend::Union, 0.0).unwrap();
    assert!(u.sample(Vec3::new(2.0, 0.0, 0.0)) < 0.0, "inside the moved sphere");
    let (m, _) = to_mesh(&u, 0.0, 0.0).unwrap();
    assert!(closed(&m));
    assert_eq!(euler(&m), 2, "one shell");
    let one = volume(&to_mesh(&a, 0.0, 0.0).unwrap().0);
    let both = volume(&m);
    assert!(both > one * 1.3 && both < one * 2.0, "{both} vs {one}");
    // A smooth join adds material where they meet.
    let s = combine(&a, &a, Mat4::from_translation(Vec3::new(1.2, 0.0, 0.0)), Blend::Union, 0.2).unwrap();
    assert!(s.sample(Vec3::new(0.6, 0.82, 0.0)) < u.sample(Vec3::new(0.6, 0.82, 0.0)));
    // Intersecting keeps the lens between them.
    let i = combine(&a, &a, Mat4::from_translation(Vec3::new(1.2, 0.0, 0.0)), Blend::Intersect, 0.0).unwrap();
    assert!(i.sample(Vec3::new(0.6, 0.0, 0.0)) < 0.0);
    assert!(i.sample(Vec3::new(-0.6, 0.0, 0.0)) > 0.0);
    assert!(volume(&to_mesh(&i, 0.0, 0.0).unwrap().0) < one * 0.5);
}

#[test]
fn subtracting_a_rod_makes_a_hole_through_a_ball() {
    let voxel = 0.08;
    let ball = sdf(&sphere(1.0), voxel);
    let rod = Primitive::Cylinder { radius: 0.35, height: 3.0, sides: 48, rings: 1, caps: true }.build().unwrap();
    let rod = sdf(&centred(rod, Vec3::ZERO), voxel);
    let holed = combine(&ball, &rod, Mat4::IDENTITY, Blend::Subtract, 0.0).unwrap();
    assert!(holed.sample(Vec3::ZERO) > 0.0, "the middle is empty now");
    assert!(holed.sample(Vec3::new(0.7, 0.0, 0.0)) < 0.0, "the ball around it stays");
    let (m, _) = to_mesh(&holed, 0.0, 0.0).unwrap();
    assert!(closed(&m));
    assert_eq!(euler(&m), 0, "a ring: one hole through it");
    // Fog and a signed distance do not combine.
    let fog = from_mesh(&sphere(1.0), GridClass::Fog, voxel, DEFAULT_BAND, true).unwrap();
    assert!(combine(&ball, &fog, Mat4::IDENTITY, Blend::Union, 0.0).is_err());
}

#[test]
fn smoothing_keeps_the_volume_and_rounds_corners() {
    let voxel = 0.08;
    let g = sdf(&sphere(1.0), voxel);
    let before = volume(&to_mesh(&g, 0.0, 0.0).unwrap().0);
    for filter in [Filter::Gaussian, Filter::Mean] {
        let s = smooth(&g, filter, 2).unwrap();
        let after = volume(&to_mesh(&s, 0.0, 0.0).unwrap().0);
        assert!((after - before).abs() / before < 0.04, "{filter:?}: {after} vs {before}");
    }
    // A cube's corner moves in; its faces stay.
    let cube = sdf(&centred(Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap(), Vec3::ZERO), 0.1);
    let s = smooth(&cube, Filter::Gaussian, 3).unwrap();
    let corner = Vec3::splat(0.95);
    assert!(s.sample(corner) > cube.sample(corner), "{} vs {}", s.sample(corner), cube.sample(corner));
    assert!((s.sample(Vec3::new(1.0, 0.0, 0.0)) - cube.sample(Vec3::new(1.0, 0.0, 0.0))).abs() < 0.02);
    // No passes, no change; the passes are capped.
    assert_eq!(smooth(&g, Filter::Gaussian, 0).unwrap(), g);
}

#[test]
fn dilate_and_erode_move_the_surface_within_the_band() {
    let voxel = 0.1;
    let g = sdf(&sphere(1.0), voxel);
    let grown = offset(&g, 0.15).unwrap();
    assert!((grown.background() - 0.15).abs() < 1e-6, "the band narrows by the move");
    assert!(offset(&grown, 0.12).is_err(), "and the next move must fit what is left");
    let (m, _) = to_mesh(&grown, 0.0, 0.0).unwrap();
    for p in m.positions() {
        assert!((p.length() - 1.15).abs() < voxel, "{p}");
    }
    let shrunk = offset(&g, -0.15).unwrap();
    assert!(volume(&to_mesh(&shrunk, 0.0, 0.0).unwrap().0) < volume(&to_mesh(&g, 0.0, 0.0).unwrap().0));
    // Past the band the distances are not known.
    assert!(offset(&g, 0.5).is_err());
    let fog = from_mesh(&sphere(1.0), GridClass::Fog, voxel, DEFAULT_BAND, true).unwrap();
    assert!(offset(&fog, 0.1).is_err());
}

#[test]
fn noise_displaces_a_distance_and_scales_fog() {
    let voxel = 0.1;
    let g = sdf(&sphere(1.0), voxel);
    let n = noise(&g, 0.1, 2.0, 3, 7).unwrap();
    assert_ne!(n, g);
    assert_eq!(n, noise(&g, 0.1, 2.0, 3, 7).unwrap(), "the same seed, the same noise");
    assert_ne!(n, noise(&g, 0.1, 2.0, 3, 8).unwrap());
    let (m, _) = to_mesh(&n, 0.0, 0.0).unwrap();
    assert!(closed(&m));
    assert_eq!(noise(&g, 0.0, 2.0, 3, 7).unwrap(), g);
    assert!(noise(&g, 0.5, 2.0, 3, 7).is_err(), "more than the band");
    let fog = from_mesh(&sphere(1.0), GridClass::Fog, voxel, DEFAULT_BAND, true).unwrap();
    let f = noise(&fog, 0.8, 3.0, 2, 1).unwrap();
    assert!(voxels(&f).iter().all(|(_, v)| *v >= 0.0));
    assert_ne!(f, fog);
}

#[test]
fn fog_fills_a_mesh_or_makes_a_shell() {
    let voxel = 0.1;
    let filled = from_mesh(&sphere(1.0), GridClass::Fog, voxel, DEFAULT_BAND, true).unwrap();
    assert_eq!(filled.class(), GridClass::Fog);
    assert_eq!(filled.background(), 0.0);
    assert_eq!(filled.sample(Vec3::ZERO), 1.0);
    assert_eq!(filled.sample(Vec3::splat(2.0)), 0.0);
    let shell = from_mesh(&sphere(1.0), GridClass::Fog, voxel, DEFAULT_BAND, false).unwrap();
    assert_eq!(shell.sample(Vec3::ZERO), 0.0);
    assert!(shell.sample(Vec3::new(1.0, 0.0, 0.0)) > 0.8);
    // Its surface at half density is the sphere.
    let (m, _) = to_mesh(&filled, 0.5, 0.0).unwrap();
    for p in m.positions() {
        assert!((p.length() - 1.0).abs() < voxel, "{p}");
    }
    assert!(to_mesh(&filled, 0.0, 0.0).is_err(), "fog needs an iso above zero");
}

#[test]
fn resampling_and_converting_keep_the_shape() {
    let g = sdf(&sphere(1.0), 0.08);
    let one = volume(&to_mesh(&g, 0.0, 0.0).unwrap().0);
    let coarse = resample(&g, 0.16).unwrap();
    assert!((coarse.voxel() - 0.16).abs() < 1e-6);
    assert!((coarse.background() - g.background()).abs() < 1e-6, "the band keeps its width");
    let v = volume(&to_mesh(&coarse, 0.0, 0.0).unwrap().0);
    assert!((v - one).abs() / one < 0.08, "{v} vs {one}");
    let fog = convert(&g, GridClass::Fog, 0.0).unwrap();
    assert_eq!(fog.class(), GridClass::Fog);
    let v = volume(&to_mesh(&fog, 0.5, 0.0).unwrap().0);
    assert!((v - one).abs() / one < 0.05, "{v} vs {one}");
    let back = convert(&fog, GridClass::Sdf, 0.5).unwrap();
    assert_eq!(back.class(), GridClass::Sdf);
    let v = volume(&to_mesh(&back, 0.0, 0.0).unwrap().0);
    assert!((v - one).abs() / one < 0.06, "{v} vs {one}");
    // Adaptivity reduces flat areas.
    let (dense, _) = to_mesh(&g, 0.0, 0.0).unwrap();
    let (fewer, _) = to_mesh(&g, 0.0, 1.0).unwrap();
    assert!(fewer.face_count() < dense.face_count());
}

#[test]
fn oversize_and_hostile_requests_are_refused() {
    let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap();
    let e = from_mesh(&cube, GridClass::Sdf, 1e-4, DEFAULT_BAND, true).unwrap_err();
    assert!(e.to_string().contains("larger voxel size"), "{e}");
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(from_mesh(&cube, GridClass::Sdf, bad, DEFAULT_BAND, true).is_err(), "{bad}");
    }
    let open = Primitive::Plane { width: 2.0, depth: 2.0, segments: 1 }.build().unwrap();
    assert!(from_mesh(&open, GridClass::Sdf, 0.1, DEFAULT_BAND, true).unwrap_err().to_string().contains("not a closed surface"));
    assert!(from_mesh(&PolyMesh::default(), GridClass::Sdf, 0.1, DEFAULT_BAND, true).is_err());
    let g = sdf(&cube, 0.1);
    assert!(resample(&g, 1e-4).is_err());
    assert!(to_mesh(&g, 1.0, 0.0).is_err(), "an iso outside the band");
    assert!(to_mesh(&SparseGrid::default(), 0.0, 0.0).is_err(), "an empty volume");
    assert!(combine(&g, &g, Mat4::from_scale(Vec3::ZERO), Blend::Union, 0.0).is_err());

    // From parts: values are cleaned, repeats and far leaves refused.
    let mut leaf: Leaf = Box::new([f32::NAN; LEAF_VOXELS]);
    leaf[0] = -5.0;
    let p = SparseGrid::from_parts(GridClass::Sdf, 0.1, Vec3::ZERO, 0.3, vec![([0, 0, 0], leaf.clone())]).unwrap();
    assert_eq!(p.get(0, 0, 0), -0.3);
    assert_eq!(p.get(1, 0, 0), 0.3);
    assert!(SparseGrid::from_parts(GridClass::Sdf, 0.1, Vec3::ZERO, 0.3, vec![([0, 0, 0], leaf.clone()), ([0, 0, 0], leaf.clone())]).is_err());
    assert!(SparseGrid::from_parts(GridClass::Sdf, 0.1, Vec3::ZERO, 0.3, vec![([i32::MAX, 0, 0], leaf.clone())]).is_err());
    assert!(SparseGrid::from_parts(GridClass::Sdf, 0.1, Vec3::ZERO, 50.0, Vec::new()).is_err(), "a band wider than the limit");
    assert!(SparseGrid::from_parts(GridClass::Sdf, f32::NAN, Vec3::ZERO, 0.3, Vec::new()).is_err());
    let fog = SparseGrid::from_parts(GridClass::Fog, 0.1, Vec3::ZERO, 9.0, vec![([1, 2, 3], Box::new([-1.0; LEAF_VOXELS]))]).unwrap();
    assert!(fog.is_empty(), "negative fog is empty");
    assert_eq!(fog.background(), 0.0);
}

#[test]
fn gradient_noise_is_smooth_bounded_and_zero_on_the_lattice() {
    use crate::gradient_noise::{billow, noise};
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    for n in 0..4000 {
        let p = Vec3::new(n as f32 * 0.137, (n % 97) as f32 * 0.311, (n % 13) as f32 * 0.71);
        let v = noise(p, 3);
        lo = lo.min(v);
        hi = hi.max(v);
        // Continuous: a tiny step moves it a tiny amount.
        assert!((noise(p + Vec3::splat(1e-3), 3) - v).abs() < 0.01, "{p}");
        assert_eq!(noise(p, 3), v, "deterministic");
    }
    assert!(lo < -0.4 && hi > 0.4 && lo >= -1.0 && hi <= 1.0, "{lo} {hi}");
    assert_eq!(noise(Vec3::new(3.0, -7.0, 11.0), 9), 0.0, "zero at every lattice point");
    assert!((0..50).any(|n| noise(Vec3::splat(0.5 + n as f32), 1) != noise(Vec3::splat(0.5 + n as f32), 2)), "the seed matters");
    assert_eq!(noise(Vec3::NAN, 0), 0.0);
    assert_eq!(noise(Vec3::splat(1e9), 0), 0.0);
    // Billow noise: 0..1, sharp creases where the noise crosses zero.
    for n in 0..500 {
        let b = billow(6, 0.5, 4, |_| Vec3::new(n as f32 * 0.21, 1.3, -0.7));
        assert!((0.0..=1.0).contains(&b));
    }
    assert_eq!(billow(1, 0.5, 0, |_| Vec3::ZERO), 0.0, "the first octave is unshifted: a lattice point");
    assert!(billow(4, 0.5, 0, |_| Vec3::ZERO) > 0.0, "later octaves are shifted off the lattice");
    assert!(billow(3, f32::NAN, 0, |_| Vec3::new(0.3, 0.4, 0.5)).is_finite());
}

#[test]
fn billows_grow_a_ball_into_a_lumpy_cloud_of_fog() {
    let ball = sdf(&sphere(1.0), 0.05);
    let wide = from_mesh(&sphere(1.0), GridClass::Sdf, 0.05, 12.0, true).unwrap();
    let b = Billow { amplitude: 0.3, frequency: 2.0, octaves: 5, roughness: 0.5, edge: 0.1, seed: 3 };
    let cloud = billow(&wide, &b).unwrap();
    assert_eq!(cloud.class(), GridClass::Fog);
    assert!((cloud.sample(Vec3::ZERO) - 1.0).abs() < 1e-6, "dense inside");
    assert_eq!(cloud.sample(Vec3::new(1.5, 0.0, 0.0)), 0.0, "nothing past the tallest billow");
    // Along many directions the edge (density 0.5) lies between the ball and the tallest billow,
    // and at different heights: the surface is lumpy.
    let mut radii = Vec::new();
    for n in 0..200 {
        let t = n as f32 * 2.399_963; // golden angle
        let z = 1.0 - 2.0 * (n as f32 + 0.5) / 200.0;
        let dir = Vec3::new((1.0 - z * z).sqrt() * t.cos(), z, (1.0 - z * z).sqrt() * t.sin());
        let r = (0..400).map(|k| k as f32 * 0.004).find(|r| cloud.sample(dir * *r) < 0.5).unwrap_or(1.6);
        assert!(r > 0.9 && r < 1.0 + 0.3 + 0.1, "{dir} {r}");
        radii.push(r);
    }
    let mean = radii.iter().sum::<f32>() / radii.len() as f32;
    let spread = (radii.iter().map(|r| (r - mean) * (r - mean)).sum::<f32>() / radii.len() as f32).sqrt();
    assert!(mean > 1.03, "the billows grow it: {mean}");
    assert!(spread > 0.02, "the surface is lumpy: {spread}");
    // Deterministic; the seed and the amplitude change it.
    assert_eq!(billow(&wide, &b).unwrap(), cloud);
    assert_ne!(billow(&wide, &Billow { seed: 4, ..b }).unwrap(), cloud);
    let flat = billow(&wide, &Billow { amplitude: 0.0, ..b }).unwrap();
    assert!((flat.sample(Vec3::new(0.0, 0.0, 1.0)) - 0.5).abs() < 0.15, "no billows: the edge sits on the surface");
    // Refused: fog, billows wider than the band, numbers that are not.
    assert!(billow(&cloud, &b).is_err());
    assert!(billow(&ball, &b).is_err(), "a 3-voxel band has no room for 0.3 of billows");
    assert!(billow(&wide, &Billow { frequency: f32::NAN, ..b }).is_err());
    let e = billow(&ball, &b).unwrap_err().to_string();
    assert!(e.contains("wider band"), "{e}");
}

#[test]
fn smooth_joins_leave_empty_space_empty_however_many_are_chained() {
    // A row of balls joined one by one: smoothly the volume holds hardly more leaves than sharply.
    let ball = sdf(&sphere(0.5), 0.05);
    let chain = |k: f32| {
        let mut g = ball.clone();
        for n in 1..8 {
            g = combine(&g, &ball, Mat4::from_translation(Vec3::new(0.6 * n as f32, 0.0, 0.0)), Blend::Union, k).unwrap();
        }
        g
    };
    let (sharp, smooth) = (chain(0.0), chain(0.2));
    assert!(smooth.leaf_count() as f32 <= sharp.leaf_count() as f32 * 1.25, "{} vs {}", smooth.leaf_count(), sharp.leaf_count());
    // Far from every ball the join is the band, as for one ball.
    assert_eq!(smooth.get(0, 400, 0), smooth.background());
    // The join still adds material between neighbours.
    assert!(smooth.sample(Vec3::new(0.3, 0.45, 0.0)) < sharp.sample(Vec3::new(0.3, 0.45, 0.0)));
}
