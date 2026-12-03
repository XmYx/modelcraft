use glam::Vec3;

use super::*;
use crate::primitives::Primitive;

fn prim(kind: &str) -> PolyMesh {
    Primitive::default_of(kind).unwrap().build().unwrap()
}

fn opts(target: u32) -> QuadRemeshOptions {
    QuadRemeshOptions { target_faces: target, ..QuadRemeshOptions::default() }
}

/// Largest distance from a vertex of `from` to the surface of `to`.
fn one_sided(from: &PolyMesh, to: &PolyMesh) -> f32 {
    let bvh = TriBvh::from_mesh(to, glam::Mat4::IDENTITY);
    from.positions().iter().map(|p| bvh.closest(*p).unwrap().distance).fold(0.0, f32::max)
}

/// A latitude–longitude sphere of triangles; returns it and the edges of latitude ring `ring`.
fn uv_sphere(rings: u32, segs: u32, ring: u32) -> (PolyMesh, Vec<u32>) {
    let mut pos = vec![Vec3::Y];
    for r in 1..rings {
        let t = std::f32::consts::PI * r as f32 / rings as f32;
        for s in 0..segs {
            let f = std::f32::consts::TAU * s as f32 / segs as f32;
            pos.push(Vec3::new(t.sin() * f.cos(), t.cos(), -t.sin() * f.sin()));
        }
    }
    pos.push(-Vec3::Y);
    let south = pos.len() as u32 - 1;
    let at = |r: u32, s: u32| 1 + (r - 1) * segs + s % segs;
    let mut faces: Vec<Vec<u32>> = Vec::new();
    for s in 0..segs {
        faces.push(vec![0, at(1, s), at(1, s + 1)]);
        faces.push(vec![south, at(rings - 1, s + 1), at(rings - 1, s)]);
        for r in 1..rings - 1 {
            faces.push(vec![at(r, s), at(r + 1, s), at(r + 1, s + 1)]);
            faces.push(vec![at(r, s), at(r + 1, s + 1), at(r, s + 1)]);
        }
    }
    let m = PolyMesh::from_faces(pos, &faces).unwrap();
    let guides = (0..segs).filter_map(|s| m.find_edge(at(ring, s), at(ring, s + 1))).collect();
    (m, guides)
}

#[test]
fn a_sphere_becomes_quads_near_the_target_count_on_the_surface() {
    let s = prim("sphere");
    let target = 600;
    let (r, rep) = quad_remesh(&s, &opts(target)).unwrap();
    eprintln!("{rep:?} {:.1}% quads", rep.quad_percent());
    assert!(r.validate().is_ok());
    assert!((0..r.edge_count() as u32).all(|e| !r.is_boundary_edge(e)), "closed");
    assert!(rep.quad_percent() >= 90.0, "{rep:?}");
    assert!(rep.valence4 >= 0.8, "{rep:?}");
    let f = rep.faces as f32;
    assert!((f - target as f32).abs() <= 0.25 * target as f32, "{} faces for {target}", rep.faces);
    // On the input surface: the vertices lie on it, and the input is within a fifth of an edge.
    assert!(one_sided(&r, &s) < 1e-3, "{}", one_sided(&r, &s));
    assert!(one_sided(&s, &r) < 0.2 * rep.edge_length, "{} vs {}", one_sided(&s, &r), rep.edge_length);
}

#[test]
fn an_edge_length_sets_the_density() {
    let s = prim("sphere");
    let (a, ra) = quad_remesh(&s, &QuadRemeshOptions { target_faces: 0, edge_length: 0.2, ..QuadRemeshOptions::default() }).unwrap();
    let (b, _) = quad_remesh(&s, &QuadRemeshOptions { target_faces: 0, edge_length: 0.1, ..QuadRemeshOptions::default() }).unwrap();
    assert!((ra.edge_length - 0.2).abs() < 1e-6);
    let ratio = b.face_count() as f32 / a.face_count() as f32;
    assert!((3.0..5.0).contains(&ratio), "half the edge, about four times the faces: {ratio}");
}

/// The result's edges with both ends on the segment `a`–`b`, and how much of it they cover.
fn coverage(r: &PolyMesh, a: Vec3, b: Vec3, tol: f32) -> f32 {
    let d = b - a;
    let len = d.length();
    let on = |p: Vec3| {
        let t = ((p - a).dot(d) / (len * len)).clamp(0.0, 1.0);
        (a + d * t - p).length() < tol
    };
    let mut covered = 0.0;
    for e in 0..r.edge_count() as u32 {
        let (u, v) = r.edge_vertices(e);
        let (p, q) = (r.position(u), r.position(v));
        if on(p) && on(q) {
            covered += (q - p).dot(d).abs() / len;
        }
    }
    covered / len
}

#[test]
fn a_cube_keeps_its_twelve_sharp_edges_as_edge_loops() {
    let c = prim("cube");
    let (r, rep) = quad_remesh(&c, &opts(96)).unwrap();
    eprintln!("{rep:?}");
    assert!(rep.quad_percent() >= 95.0, "{rep:?}");
    let corners: Vec<Vec3> =
        (0..8).map(|i| Vec3::new(if i & 1 == 0 { -1.0 } else { 1.0 }, if i & 2 == 0 { -1.0 } else { 1.0 }, if i & 4 == 0 { -1.0 } else { 1.0 })).collect();
    let mut edges = 0;
    for i in 0..8 {
        for j in i + 1..8 {
            if (corners[i] - corners[j]).length() == 2.0 {
                edges += 1;
                let c = coverage(&r, corners[i], corners[j], 1e-3);
                assert!((c - 1.0).abs() < 1e-3, "cube edge {i}-{j} covered {c}");
            }
        }
    }
    assert_eq!(edges, 12);
    // Every corner of the cube is a vertex of the result.
    for c in &corners {
        assert!(r.positions().iter().any(|p| (*p - *c).length() < 1e-3), "corner {c}");
    }
    // Turned off, the edges are not all kept.
    let (soft, _) = quad_remesh(&c, &QuadRemeshOptions { crease_angle: 180.0, ..opts(96) }).unwrap();
    assert!(soft.validate().is_ok());
}

#[test]
fn guide_edges_are_followed() {
    let (s, ring) = uv_sphere(12, 24, 4);
    let lat = (std::f32::consts::PI * 4.0 / 12.0).cos();
    let rad = (1.0 - lat * lat).sqrt();
    // Result edges lying on the guide circle, as a share of its length.
    let along = |r: &PolyMesh, tol: f32| {
        let mut sum = 0.0;
        let on = |p: Vec3| (p.y - lat).abs() < tol && (Vec3::new(p.x, 0.0, p.z).length() - rad).abs() < tol;
        for e in 0..r.edge_count() as u32 {
            let (u, v) = r.edge_vertices(e);
            if on(r.position(u)) && on(r.position(v)) {
                sum += (r.position(u) - r.position(v)).length();
            }
        }
        sum / (std::f32::consts::TAU * rad)
    };
    let (with, rep) = quad_remesh(&s, &QuadRemeshOptions { guides: ring.clone(), ..opts(500) }).unwrap();
    let (without, _) = quad_remesh(&s, &opts(500)).unwrap();
    let tol = 0.05 * rep.edge_length;
    let (a, b) = (along(&with, tol), along(&without, tol));
    eprintln!("guided {a} unguided {b} {rep:?}");
    assert!(a > 0.9, "the guide ring is an edge loop of the result: {a}");
    assert!(b < a, "{b}");
}

#[test]
fn x_symmetry_gives_a_mirror_symmetric_result() {
    // An off-centre, lopsided ball.
    let mut s = prim("round_cube");
    s.map_positions(|_, p| Vec3::new(p.x * 1.2 + 0.2 + 0.15 * p.y * p.y, p.y, p.z * 0.8));
    let (r, rep) = quad_remesh(&s, &QuadRemeshOptions { symmetry_x: true, ..opts(500) }).unwrap();
    eprintln!("{rep:?}");
    assert!(r.validate().is_ok());
    assert!(rep.quad_percent() >= 85.0, "{rep:?}");
    let pts = r.positions();
    for p in pts {
        let m = Vec3::new(-p.x, p.y, p.z);
        assert!(pts.iter().any(|q| (*q - m).length() < 1e-5), "{p} has a mirror twin");
    }
    assert!((0..r.edge_count() as u32).all(|e| !r.is_boundary_edge(e)), "welded along X = 0");
    // An object that does not cross X = 0 is refused.
    let mut off = prim("sphere");
    off.map_positions(|_, p| p + Vec3::X * 3.0);
    assert!(quad_remesh(&off, &QuadRemeshOptions { symmetry_x: true, ..opts(200) }).is_err());
}

#[test]
fn an_open_surface_keeps_its_border() {
    let mut p = prim("plane");
    p.map_positions(|_, q| q + Vec3::Y * 0.1 * (q.x * 1.3).sin());
    let (r, rep) = quad_remesh(&p, &opts(64)).unwrap();
    eprintln!("{rep:?}");
    assert!(rep.quad_percent() >= 90.0, "{rep:?}");
    for c in [Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 0.0, 2.0)] {
        let c = Vec3::new(c.x, 0.1 * (c.x * 1.3).sin(), c.z);
        assert!(r.positions().iter().any(|q| (*q - c).length() < 1e-3), "corner {c}");
    }
}

#[test]
fn the_result_is_the_same_every_time() {
    let s = prim("round_cube");
    assert_eq!(quad_remesh(&s, &opts(300)).unwrap().0, quad_remesh(&s, &opts(300)).unwrap().0);
}

#[test]
fn hostile_input_is_refused_or_clamped_never_a_panic() {
    let s = prim("sphere");
    assert!(quad_remesh(&PolyMesh::default(), &opts(100)).is_err());
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, 1e-9, 1e9] {
        assert!(quad_remesh(&s, &QuadRemeshOptions { target_faces: 0, edge_length: bad, ..opts(0) }).is_err(), "{bad}");
    }
    // Absurd targets are clamped to the limits (`targets_past_the_old_limit_are_clamped_and_fit_the_samples`).
    let (tiny, _) = quad_remesh(&s, &opts(1)).unwrap();
    assert!(tiny.face_count() >= 3);
    // Odd crease angles and guides that do not exist.
    for crease in [f32::NAN, -5.0, 1e9] {
        let o = QuadRemeshOptions { crease_angle: crease, guides: vec![u32::MAX, 7, 7, 1_000_000], ..opts(200) };
        assert!(quad_remesh(&s, &o).is_ok());
    }
    // A flat mesh with no area, and a single sliver triangle.
    let flat = PolyMesh::from_faces(vec![Vec3::ZERO, Vec3::X, Vec3::X * 2.0], &[vec![0, 1, 2]]).unwrap();
    assert!(quad_remesh(&flat, &opts(100)).is_err());
    let sliver = PolyMesh::from_faces(vec![Vec3::ZERO, Vec3::X * 100.0, Vec3::new(50.0, 1e-3, 0.0)], &[vec![0, 1, 2]]).unwrap();
    let _ = quad_remesh(&sliver, &opts(50));
    // Huge coordinates.
    let mut big = s.clone();
    big.map_positions(|_, p| p * 1e30);
    let _ = quad_remesh(&big, &opts(100));
    // Two separate pieces, one far smaller than an edge.
    let mut two = prim("cube").to_polygons();
    let mut pos = prim("cube").positions().to_vec();
    let base = pos.len() as u32;
    pos.extend(prim("cube").positions().iter().map(|p| *p * 0.01 + Vec3::X * 5.0));
    two.extend(prim("cube").to_polygons().into_iter().map(|mut p| {
        p.verts.iter_mut().for_each(|v| *v += base);
        p
    }));
    let (two, _) = PolyMesh::build(pos, two).unwrap();
    let (r, _) = quad_remesh(&two, &opts(96)).unwrap();
    assert!(r.validate().is_ok());
}

/// A round cube of `segments` pushed into lumps, like a rough sculpt (12 · segments² triangles).
fn lumpy(segments: u32) -> PolyMesh {
    let mut m = Primitive::RoundCube { radius: 1.0, segments }.build().unwrap();
    m.map_positions(|_, p| {
        let d = 1.0 + 0.12 * (3.0 * p.x).sin() * (2.5 * p.y).sin() * (2.0 * p.z + 0.5).sin() + 0.04 * (9.0 * p.x + 4.0 * p.y).sin() * (7.0 * p.z).cos();
        p * d
    });
    m
}

/// Times quad remesh on a lumpy 49,152-triangle ball with `MODELCRAFT_QUAD_REMESH_BENCH=1`
/// (`cargo test --release -p modelcraft-ops --lib quad_remesh_timings -- --nocapture`); a
/// small ball otherwise.
#[test]
fn quad_remesh_timings() {
    let segments = if std::env::var_os("MODELCRAFT_QUAD_REMESH_BENCH").is_some() { 64 } else { 12 };
    let m = lumpy(segments);
    for target in [1000u32, 2000, 5000] {
        let start = std::time::Instant::now();
        let (r, rep) = quad_remesh(&m, &opts(target)).unwrap();
        let t = start.elapsed();
        eprintln!(
            "{} triangles, target {target}: {t:?}, {} faces, {:.1}% quads, {:.1}% of inner vertices with four edges, input within {:.3} edge lengths",
            m.triangle_count(),
            rep.faces,
            rep.quad_percent(),
            rep.valence4 * 100.0,
            one_sided(&m, &r) / rep.edge_length
        );
        assert!(rep.quad_percent() > 80.0, "{rep:?}");
    }
}

/// A 4 × 4 plane on y = 0 of 32 × 32 quads.
fn fine_plane() -> PolyMesh {
    Primitive::Plane { width: 4.0, depth: 4.0, segments: 32 }.build().unwrap()
}

fn face_area(r: &PolyMesh, f: u32) -> f32 {
    let v: Vec<Vec3> = r.face_vertices(f).map(|v| r.position(v)).collect();
    let mut a = Vec3::ZERO;
    for i in 1..v.len() - 1 {
        a += (v[i] - v[0]).cross(v[i + 1] - v[0]);
    }
    a.length() * 0.5
}

/// Mean area of the faces whose centre passes `keep`.
fn mean_area(r: &PolyMesh, keep: impl Fn(Vec3) -> bool) -> f32 {
    let (mut sum, mut n) = (0.0f32, 0u32);
    for f in 0..r.face_count() as u32 {
        if keep(r.face_center(f)) {
            sum += face_area(r, f);
            n += 1;
        }
    }
    assert!(n > 0, "no faces in the region");
    sum / n as f32
}

fn weights_spec(weights: Vec<f32>) -> DensitySpec {
    DensitySpec { source: DensitySource::Weights, weights, strength: 1.0, invert: false, range: 1.5 }
}

#[test]
fn a_density_from_weights_makes_smaller_faces_where_it_is_high() {
    let p = fine_plane();
    let weights: Vec<f32> = p.positions().iter().map(|q| if q.x > 0.0 { 1.0 } else { 0.0 }).collect();
    let density = weights_spec(weights.clone()).resolve(&p, None).unwrap();
    let (r, rep) = quad_remesh(&p, &QuadRemeshOptions { density: Some(density.clone()), ..opts(400) }).unwrap();
    assert!(r.validate().is_ok());
    let (fine, coarse) = (mean_area(&r, |c| c.x > 0.5), mean_area(&r, |c| c.x < -0.5));
    eprintln!("dense half {fine}, sparse half {coarse}, {rep:?}");
    // Edges 1.5 and 1 / 1.5 times the base: about five times the area.
    assert!(coarse > 2.5 * fine, "sparse {coarse} dense {fine}");
    assert!((200..=600).contains(&rep.faces), "about the target: {rep:?}");
    // Inverted, the halves swap.
    let (inv, _) = quad_remesh(&p, &QuadRemeshOptions { density: Some(Density { invert: true, ..density.clone() }), ..opts(400) }).unwrap();
    assert!(mean_area(&inv, |c| c.x > 0.5) > 2.5 * mean_area(&inv, |c| c.x < -0.5));
    // Without a density (or with no strength) the halves match.
    for plain in [None, Some(Density { strength: 0.0, ..density })] {
        let (u, _) = quad_remesh(&p, &QuadRemeshOptions { density: plain, ..opts(400) }).unwrap();
        let ratio = mean_area(&u, |c| c.x < -0.5) / mean_area(&u, |c| c.x > 0.5);
        assert!((0.6..1.6).contains(&ratio), "{ratio}");
    }
    // The same every time.
    let again = quad_remesh(&p, &QuadRemeshOptions { density: Some(weights_spec(weights).resolve(&p, None).unwrap()), ..opts(400) }).unwrap().0;
    assert_eq!(again, r);
}

#[test]
fn vertex_colour_lightness_is_a_density_source() {
    let mut s = prim("sphere");
    let colours: Vec<[f32; 4]> = (0..s.corner_count() as u32).map(|h| if s.position(s.origin(h)).y > 0.0 { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }).collect();
    let spec = DensitySpec { source: DensitySource::VertexColor, weights: Vec::new(), strength: 1.0, invert: false, range: 2.0 };
    assert!(spec.resolve(&s, None).is_err(), "no colours yet");
    s.set_colors(&colours).unwrap();
    let d = spec.resolve(&s, None).unwrap();
    assert_eq!(d.values.len(), s.vertex_count());
    assert!(d.values.iter().all(|v| (0.0..=1.0).contains(v)));
    assert!(d.values.iter().any(|v| *v > 0.9) && d.values.iter().any(|v| *v < 0.1));
    let (r, _) = quad_remesh(&s, &QuadRemeshOptions { density: Some(d), ..opts(600) }).unwrap();
    assert!(r.validate().is_ok());
    // The mask source takes the mask given, one value a vertex.
    let mask = DensitySpec { source: DensitySource::Mask, ..spec };
    assert!(mask.resolve(&s, None).is_err(), "no mask");
    assert!(mask.resolve(&s, Some(&[1.0f32, 0.0][..])).is_err(), "a mask of another mesh");
    let m: Vec<f32> = s.positions().iter().map(|p| p.x.max(0.0)).collect();
    assert_eq!(mask.resolve(&s, Some(m.as_slice())).unwrap().values, m);
}

/// A ring of `n` points of radius `rad` about `c` on the y = 0 plane.
fn ring(c: Vec3, rad: f32, n: usize) -> Vec<Vec3> {
    (0..n)
        .map(|k| {
            let t = std::f32::consts::TAU * k as f32 / n as f32;
            c + Vec3::new(rad * t.cos(), 0.0, rad * t.sin())
        })
        .collect()
}

/// Share of `pts` within `tol` of an edge of `r`.
fn near_edges(r: &PolyMesh, pts: &[Vec3], tol: f32) -> f32 {
    let segs: Vec<(Vec3, Vec3)> = (0..r.edge_count() as u32)
        .map(|e| {
            let (a, b) = r.edge_vertices(e);
            (r.position(a), r.position(b))
        })
        .collect();
    let dist = |p: Vec3, (a, b): (Vec3, Vec3)| {
        let d = b - a;
        let t = if d.length_squared() > 0.0 { ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        (a + d * t - p).length()
    };
    let near = pts.iter().filter(|p| segs.iter().any(|s| dist(**p, *s) < tol)).count();
    near as f32 / pts.len() as f32
}

#[test]
fn a_spline_guide_ring_is_followed() {
    let p = fine_plane();
    let (c, rad) = (Vec3::new(0.1, 0.0, 0.05), 1.2);
    let curve = GuideCurve { points: ring(c, rad, 48).into_iter().map(|q| q.to_array()).collect(), closed: true };
    let check = ring(c, rad, 400);
    let (with, rep) = quad_remesh(&p, &QuadRemeshOptions { guide_curves: vec![curve.clone()], ..opts(256) }).unwrap();
    let (without, rep0) = quad_remesh(&p, &opts(256)).unwrap();
    assert!(with.validate().is_ok());
    let (a, b) = (near_edges(&with, &check, 0.15 * rep.edge_length), near_edges(&without, &check, 0.15 * rep0.edge_length));
    eprintln!("guided {a} unguided {b} {rep:?}");
    // Most of the ring lies on edges; the rest is where lattice singularities leave a triangle
    // or pentagon on it (measured 0.90 guided against 0.52 unguided).
    assert!(a >= 0.85, "the ring is an edge loop of the result: {a}");
    assert!(b < 0.8, "without the guide the edges do not follow it: {b}");
    // Lifted off the surface (within reach) it is projected and still followed.
    let lifted = GuideCurve { points: curve.points.iter().map(|q| [q[0], q[1] + 0.2 * rep.edge_length, q[2]]).collect(), closed: true };
    let (up, rep_up) = quad_remesh(&p, &QuadRemeshOptions { guide_curves: vec![lifted], ..opts(256) }).unwrap();
    assert!(near_edges(&up, &check, 0.15 * rep_up.edge_length) >= 0.85);
    // Far from the surface it is ignored.
    let far = GuideCurve { points: curve.points.iter().map(|q| [q[0], q[1] + 50.0, q[2]]).collect(), closed: true };
    let (ignored, _) = quad_remesh(&p, &QuadRemeshOptions { guide_curves: vec![far], ..opts(256) }).unwrap();
    assert_eq!(ignored, without);
}

#[test]
fn cancelling_stops_the_run_promptly_and_progress_rises_to_the_end() {
    let s = prim("sphere");
    let mut calls = 0;
    let r = quad_remesh_with(&s, &opts(600), &mut |_| {
        calls += 1;
        false
    });
    assert!(matches!(r, Err(OpError::Cancelled)), "{r:?}");
    assert_eq!(calls, 1, "the first check stops it");
    // Stopped half-way, at the first report past it.
    let mut seen = Vec::new();
    let r = quad_remesh_with(&s, &opts(600), &mut |f| {
        seen.push(f);
        f < 0.5
    });
    assert!(matches!(r, Err(OpError::Cancelled)), "{r:?}");
    let last = seen.last().copied().unwrap();
    assert!((0.5..0.6).contains(&last), "{last}");
    // A full run reports a rising share up to the end and makes the same mesh.
    let mut all = Vec::new();
    let (a, _) = quad_remesh_with(&s, &opts(600), &mut |f| {
        all.push(f);
        true
    })
    .unwrap();
    assert!(all.len() > 20, "{}", all.len());
    assert!(all.windows(2).all(|w| w[1] >= w[0] - 1e-5), "{all:?}");
    assert!(all.last().copied().unwrap() > 0.999);
    assert_eq!(a, quad_remesh(&s, &opts(600)).unwrap().0);
}

#[test]
fn hostile_density_and_guide_input_is_refused_or_clamped() {
    let s = prim("sphere");
    let n = s.vertex_count();
    // Weights of another mesh are refused, by the spec and by the remesh.
    assert!(weights_spec(vec![0.5; n - 1]).resolve(&s, None).is_err());
    assert!(weights_spec(vec![0.5; n + 1]).resolve(&s, None).is_err());
    let short = Density { values: vec![0.5; 3], strength: 1.0, invert: false, range: 2.0 };
    assert!(quad_remesh(&s, &QuadRemeshOptions { density: Some(short), ..opts(300) }).is_err());
    // Not-a-number, infinite and out-of-range weights are clamped to 0..1.
    let wild: Vec<f32> = (0..n).map(|i| [f32::NAN, f32::INFINITY, -5.0, 1e9, 0.5][i % 5]).collect();
    let d = weights_spec(wild).resolve(&s, None).unwrap();
    assert!(d.values.iter().all(|v| (0.0..=1.0).contains(v)));
    // Odd strengths and ranges are clamped.
    for (strength, range) in [(f32::NAN, f32::NAN), (-3.0, -3.0), (1e9, 1e9), (f32::INFINITY, 0.0)] {
        let odd = Density { strength, range, ..d.clone() };
        assert!(odd.factors().iter().all(|f| (0.999 / MAX_DENSITY_RANGE..=MAX_DENSITY_RANGE * 1.001).contains(f)), "{strength} {range}");
        let (r, _) = quad_remesh(&s, &QuadRemeshOptions { density: Some(odd), ..opts(300) }).unwrap();
        assert!(r.validate().is_ok());
    }
    // All zero (or all one) is an even density.
    for v in [0.0, 1.0] {
        let even = weights_spec(vec![v; n]).resolve(&s, None).unwrap();
        let (r, rep) = quad_remesh(&s, &QuadRemeshOptions { density: Some(even), ..opts(300) }).unwrap();
        assert!(r.validate().is_ok() && (150..=450).contains(&rep.faces), "{rep:?}");
    }
    // With X symmetry the density follows the cut.
    let half: Vec<f32> = s.positions().iter().map(|p| if p.y > 0.0 { 1.0 } else { 0.0 }).collect();
    let (r, _) = quad_remesh(&s, &QuadRemeshOptions { density: Some(weights_spec(half).resolve(&s, None).unwrap()), symmetry_x: true, ..opts(300) }).unwrap();
    assert!(r.validate().is_ok());
    // Empty, single-point, broken, far-away and enormous curves are skipped, never a panic.
    let curves = vec![
        GuideCurve::default(),
        GuideCurve { points: vec![[0.0; 3]], closed: true },
        GuideCurve { points: vec![[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]], closed: false },
        GuideCurve { points: vec![[100.0, 0.0, 0.0], [200.0, 0.0, 0.0]], closed: false },
        GuideCurve { points: vec![[1e30, 0.0, 0.0], [-1e30, 0.0, 0.0]], closed: true },
        GuideCurve { points: vec![[0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]], closed: false },
    ];
    for symmetry_x in [false, true] {
        let (r, _) = quad_remesh(&s, &QuadRemeshOptions { guide_curves: curves.clone(), symmetry_x, ..opts(300) }).unwrap();
        assert!(r.validate().is_ok());
    }
    // Too many points are refused.
    let huge = GuideCurve { points: vec![[0.0; 3]; MAX_GUIDE_INPUT_POINTS + 1], closed: false };
    assert!(quad_remesh(&s, &QuadRemeshOptions { guide_curves: vec![huge], ..opts(300) }).is_err());
}

/// Target faces of 60,000 and more used to stop with "the edge length is too small": the samples
/// passed their limit. Now the target is clamped and large targets are sampled more coarsely, so
/// every count the field takes splits within the limit.
#[test]
fn targets_past_the_old_limit_are_clamped_and_fit_the_samples() {
    for kind in ["round_cube", "cube", "sphere", "torus"] {
        let m = prim(kind);
        let (tris, _) = m.triangulate();
        let pos = m.positions().to_vec();
        let area: f64 = tris.iter().map(|t| tri_area(&pos, t) as f64).sum();
        let cap = edge_for_target(area, MAX_TARGET_FACES, 1.0);
        for target in [60_000, 100_000, 400_000, u32::MAX] {
            assert_eq!(edge_for_target(area, target, 1.0), cap, "{kind} {target} is clamped");
        }
        let constrained = constrained_edges(&m, default_crease(), &[]);
        let len = sample_length(area, cap);
        assert!(len >= cap / SAMPLES_PER_EDGE, "never finer than before");
        let scale = vec![1.0; pos.len()];
        let (_, stris, _, _) = split_long(pos, tris, constrained, scale, len).unwrap_or_else(|e| panic!("{kind}: {e:?}"));
        assert!(stris.len() <= MAX_SAMPLE_TRIANGLES, "{kind}: {} sample triangles", stris.len());
    }
    // Targets the old sampling already fitted keep it.
    assert!((sample_length(1.0, 0.03) - 0.01).abs() < 1e-6);
}

#[test]
fn the_largest_target_makes_a_mesh() {
    let s = prim("round_cube");
    let (r, rep) = quad_remesh(&s, &opts(400_000)).unwrap();
    assert!(r.face_count() > MAX_TARGET_FACES as usize / 2 && r.face_count() < MAX_TARGET_FACES as usize * 2, "{rep:?}");
}
