//! NURBS against shapes whose answers are known: exact circles, cylinders and spheres, straight
//! lines; knot insertion keeping the shape; derivatives against differences; tessellation within
//! its tolerance; hostile input refused.

use glam::DVec3;

use super::*;

const X: DVec3 = DVec3::X;
const Y: DVec3 = DVec3::Y;
const Z: DVec3 = DVec3::Z;

fn unit_circle() -> Curve {
    Curve::circle(DVec3::ZERO, X, Y, 2.0).unwrap()
}

#[test]
fn a_rational_circle_is_exact_and_its_tangent_is_right() {
    let c = unit_circle();
    for k in 0..=200 {
        let u = k as f64 / 200.0;
        let (p, d) = c.eval(u);
        assert!((p.length() - 2.0).abs() < 1e-12, "u {u}: radius {}", p.length());
        assert!(p.z.abs() < 1e-12);
        // The tangent is at right angles to the radius, and matches a central difference.
        assert!(p.dot(d).abs() < 1e-9 * d.length().max(1.0), "u {u}");
        if k > 0 && k < 200 {
            let h = 1e-6;
            let fd = (c.point(u + h) - c.point(u - h)) / (2.0 * h);
            assert!((fd - d).length() < 1e-4 * d.length().max(1.0), "u {u}: {fd} against {d}");
        }
    }
    assert!((c.point(0.0) - DVec3::new(2.0, 0.0, 0.0)).length() < 1e-12);
    assert!((c.point(0.25) - DVec3::new(0.0, 2.0, 0.0)).length() < 1e-12);
}

#[test]
fn basis_functions_sum_to_one_and_clamped_curves_hit_their_ends() {
    let pts: Vec<DVec3> = (0..7).map(|i| DVec3::new(i as f64, ((i * 3) % 5) as f64, 0.0)).collect();
    for degree in 1..=5 {
        let c = Curve::from_points(pts.clone(), degree).unwrap();
        let n = c.points().len();
        for k in 0..=50 {
            let u = k as f64 / 50.0;
            let span = find_span(c.knots(), n, c.degree(), u);
            let sum: f64 = basis(c.knots(), span, u, c.degree()).iter().sum();
            assert!((sum - 1.0).abs() < 1e-12, "degree {degree} u {u}: {sum}");
        }
        assert!((c.point(0.0) - pts[0]).length() < 1e-12);
        assert!((c.point(1.0) - pts[6]).length() < 1e-12);
    }
    // A line is straight and evenly parametrised.
    let l = Curve::line(DVec3::ZERO, DVec3::new(4.0, 0.0, 0.0)).unwrap();
    assert!((l.point(0.25) - DVec3::new(1.0, 0.0, 0.0)).length() < 1e-12);
}

#[test]
fn inserting_knots_keeps_the_shape() {
    let c = unit_circle();
    let pts: Vec<DVec3> = (0..6).map(|i| DVec3::new(i as f64, (i as f64).sin(), (i as f64 * 0.7).cos())).collect();
    let b = Curve::from_points(pts, 3).unwrap();
    for curve in [&c, &b] {
        for (u, times) in [(0.3, 1), (0.61, 2), (0.61, 5)] {
            let more = curve.insert_knot(u, times).unwrap();
            let added = more.points().len() - curve.points().len();
            assert!(added >= 1 && added <= curve.degree(), "{added}");
            for k in 0..=100 {
                let t = k as f64 / 100.0;
                assert!((more.point(t) - curve.point(t)).length() < 1e-10, "u {u} t {t}");
            }
        }
    }
    assert!(c.insert_knot(0.0, 1).is_err() && c.insert_knot(f64::NAN, 1).is_err());
}

#[test]
fn extrude_and_revolve_make_exact_cylinders_and_spheres() {
    // A circle extruded up is a cylinder.
    let cyl = Surface::extrude(&unit_circle(), Z * 3.0).unwrap();
    for i in 0..=20 {
        for j in 0..=4 {
            let (u, v) = (i as f64 / 20.0, j as f64 / 4.0);
            let p = cyl.point(u, v);
            assert!((DVec3::new(p.x, p.y, 0.0).length() - 2.0).abs() < 1e-12);
            assert!((p.z - 3.0 * v).abs() < 1e-12);
            let n = cyl.normal(u, v);
            assert!((n.length() - 1.0).abs() < 1e-9 && n.z.abs() < 1e-9);
        }
    }
    // A half circle in the XZ plane turned around Z is a sphere, poles included.
    let half = Curve::circle(DVec3::ZERO, Z, X, 1.5).unwrap();
    let half = {
        // The first half of the circle: from +Z over +X to -Z.
        let (pts, w) = (half.points()[..5].to_vec(), half.weights()[..5].to_vec());
        Curve::new(2, vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0], pts, w).unwrap()
    };
    let sphere = Surface::revolve(&half, DVec3::ZERO, Z, std::f64::consts::TAU).unwrap();
    assert_eq!(sphere.counts(), (9, 5));
    for i in 0..=24 {
        for j in 0..=24 {
            let p = sphere.point(i as f64 / 24.0, j as f64 / 24.0);
            assert!((p.length() - 1.5).abs() < 1e-12, "{p}");
        }
    }
    // A partial turn: a quarter of a cylinder from a line.
    let wall =
        Surface::revolve(&Curve::line(DVec3::new(1.0, 0.0, 0.0), DVec3::new(1.0, 0.0, 2.0)).unwrap(), DVec3::ZERO, Z, std::f64::consts::FRAC_PI_2).unwrap();
    let end = wall.point(1.0, 0.0);
    assert!((end - Y).length() < 1e-12, "{end}");
}

#[test]
fn tessellation_stays_within_its_tolerance_and_closes_seams_and_poles() {
    let half = Curve::new(
        2,
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        Curve::circle(DVec3::ZERO, Z, X, 1.0).unwrap().points()[..5].to_vec(),
        Curve::circle(DVec3::ZERO, Z, X, 1.0).unwrap().weights()[..5].to_vec(),
    )
    .unwrap();
    let sphere = Surface::revolve(&half, DVec3::ZERO, Z, std::f64::consts::TAU).unwrap();
    let (su, sv) = sphere.segments_for(1e-3);
    assert!(su >= 16 && sv >= 8, "{su} × {sv}");
    let m = sphere.mesh(su, sv).unwrap();
    m.validate().unwrap();
    // Closed: the seam and both poles are joined, so no edge is a border.
    assert!((0..m.edge_count() as u32).all(|e| !m.is_boundary_edge(e)), "the sphere is closed");
    assert!(m.positions().iter().all(|p| (p.length() - 1.0).abs() < 1e-5));
    // Every face centre is within the tolerance (plus a little for the face's own sag).
    for f in 0..m.face_count() as u32 {
        let c = m.face_center(f);
        assert!((c.length() - 1.0).abs() < 2e-3, "face {f} at {}", c.length());
    }
    assert!(m.has_uvs());
    // A coarser tolerance asks for fewer segments; the curve's polyline follows the same idea.
    let (cu, cv) = sphere.segments_for(1e-1);
    assert!(cu * cv < su * sv);
    let poly = unit_circle().polyline(1e-4);
    assert!(poly.len() > 50 && poly.iter().all(|p| (p.length() - 2.0).abs() < 1e-12));
}

#[test]
fn hostile_curves_and_surfaces_are_refused() {
    let p = vec![DVec3::ZERO, X, Y];
    assert!(Curve::new(0, vec![0.0, 1.0, 2.0], p.clone(), vec![1.0; 3]).is_err(), "degree 0");
    assert!(Curve::new(MAX_DEGREE + 1, vec![0.0; 20], p.clone(), vec![1.0; 3]).is_err(), "degree too high");
    assert!(Curve::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0], p.clone(), vec![1.0; 3]).is_err(), "too few knots");
    assert!(Curve::new(2, vec![0.0, 0.0, 1.0, 0.5, 1.0, 1.0], p.clone(), vec![1.0; 3]).is_err(), "decreasing knots");
    assert!(Curve::new(2, vec![0.0; 6], p.clone(), vec![1.0; 3]).is_err(), "no range");
    assert!(Curve::new(2, clamped_knots(3, 2), p.clone(), vec![1.0, 0.0, 1.0]).is_err(), "zero weight");
    assert!(Curve::new(2, clamped_knots(3, 2), vec![DVec3::ZERO, DVec3::NAN, Y], vec![1.0; 3]).is_err(), "NaN point");
    assert!(Curve::new(2, clamped_knots(3, 2), p.clone(), vec![1.0; 2]).is_err(), "weights missing");
    assert!(Curve::circle(DVec3::ZERO, X, Y, 0.0).is_err());
    // 0.5 three times is more than degree + 1 for a degree-1 curve.
    let four = vec![DVec3::ZERO, X, Y, Z];
    assert!(Curve::new(1, vec![0.0, 0.0, 0.5, 0.5, 0.5, 1.0], four.clone(), vec![1.0; 4]).is_err(), "knot repeated too often");
    assert!(Curve::new(1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0], four, vec![1.0; 4]).is_ok(), "degree + 1 is allowed");
    assert!(Surface::new((1, 1), (vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]), (2, 3), vec![DVec3::ZERO; 4], vec![1.0; 4]).is_err());
    assert!(Surface::extrude(&unit_circle(), DVec3::ZERO).is_err());
    assert!(Surface::revolve(&unit_circle(), DVec3::ZERO, DVec3::ZERO, 1.0).is_err());
    assert!(Surface::revolve(&unit_circle(), DVec3::ZERO, Z, f64::NAN).is_err());
    // Parameters outside the range, or not numbers, are clamped, never a panic.
    let c = unit_circle();
    for u in [f64::NAN, f64::INFINITY, -5.0, 5.0] {
        assert!(c.point(u).is_finite());
    }
    // A stored curve is checked when it is read back.
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<Curve>(&json).unwrap(), c);
    let broken = json.replace("\"degree\":2", "\"degree\":7");
    assert!(serde_json::from_str::<Curve>(&broken).is_err());
    let s = Surface::extrude(&c, Z).unwrap();
    assert_eq!(serde_json::from_str::<Surface>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
}

#[test]
fn the_basis_matches_the_closed_form_uniform_cubic() {
    // Uniform knots 0..=7, degree 3, u in the middle of span 3: the four cubic pieces at t = 1/2
    // are (1 - t)³/6, (3t³ - 6t² + 4)/6, (-3t³ + 3t² + 3t + 1)/6 and t³/6.
    let knots: Vec<f64> = (0..8).map(f64::from).collect();
    let n = super::basis(&knots, 3, 3.5, 3);
    let expected = [1.0 / 48.0, 23.0 / 48.0, 23.0 / 48.0, 1.0 / 48.0];
    for (a, b) in n.iter().zip(expected) {
        assert!((a - b).abs() < 1e-12, "{n:?}");
    }
    // At the knot t = 3 the cubic starting there is still zero: 1/6, 2/3, 1/6, 0.
    let at_knot = super::basis(&knots, 3, 3.0, 3);
    for (a, b) in at_knot.iter().zip([1.0 / 6.0, 2.0 / 3.0, 1.0 / 6.0, 0.0]) {
        assert!((a - b).abs() < 1e-12, "{at_knot:?}");
    }
    // A degree-0 basis is just 1.
    assert_eq!(super::basis(&knots, 3, 3.5, 0), vec![1.0]);
}

#[test]
fn elevating_a_curve_keeps_its_shape() {
    let circle = unit_circle();
    let cubic = circle.elevate().unwrap();
    assert_eq!(cubic.degree(), 3);
    let quartic = cubic.elevate().unwrap();
    for c in [&cubic, &quartic] {
        for i in 0..=40 {
            let t = i as f64 / 40.0;
            assert!(c.point(t).distance(circle.normalized().unwrap().point(t)) < 1e-9, "degree {} at {t}", c.degree());
        }
    }
    let line = Curve::line(DVec3::ZERO, X).unwrap().elevate().unwrap();
    assert!((line.point(0.3) - X * 0.3).length() < 1e-12);
    let top = Curve::new(MAX_DEGREE, clamped_knots(MAX_DEGREE + 1, MAX_DEGREE), vec![X; MAX_DEGREE + 1], vec![1.0; MAX_DEGREE + 1]).unwrap();
    assert!(top.elevate().is_err(), "no degree above the limit");
}

#[test]
fn compatible_curves_share_degree_and_knots_and_keep_their_shapes() {
    let curves = [unit_circle(), Curve::line(DVec3::ZERO, X).unwrap(), Curve::from_points(vec![DVec3::ZERO, X, Y, Z, X + Y], 3).unwrap()];
    let same = make_compatible(&curves).unwrap();
    for (c, before) in same.iter().zip(&curves) {
        assert_eq!((c.degree(), c.knots()), (same[0].degree(), same[0].knots()));
        let b = before.normalized().unwrap();
        for i in 0..=30 {
            let t = i as f64 / 30.0;
            assert!(c.point(t).distance(b.point(t)) < 1e-9);
        }
    }
    assert!(make_compatible(&vec![unit_circle(); MAX_SECTIONS + 1]).is_err());
}

#[test]
fn a_loft_passes_through_every_section() {
    let ring = |r: f64, y: f64| Curve::circle(Y * y, X, DVec3::NEG_Z, r).unwrap();
    // Two rings: an exact cylinder.
    let tube = Surface::loft(&[ring(1.0, 0.0), ring(1.0, 2.0)], 3).unwrap();
    assert_eq!(tube.degrees().1, 1, "two sections give a straight loft");
    for (u, v) in [(0.1, 0.2), (0.6, 0.5), (0.9, 0.95)] {
        let p = tube.point(u, v);
        assert!((DVec3::new(p.x, 0.0, p.z).length() - 1.0).abs() < 1e-9, "{p}");
    }
    // Three rings of radius 1, 2, 1: the surface goes through the middle one, and bulges smoothly.
    let vase = Surface::loft(&[ring(1.0, 0.0), ring(2.0, 1.0), ring(1.0, 2.0)], 3).unwrap();
    assert_eq!(vase.degrees().1, 2);
    let ((_, _), (v0, v1)) = vase.domain();
    let mut through_middle = false;
    for i in 0..=200 {
        let p = vase.point(0.3, v0 + (v1 - v0) * i as f64 / 200.0);
        if (p.y - 1.0).abs() < 1e-3 {
            through_middle = true;
            assert!((DVec3::new(p.x, 0.0, p.z).length() - 2.0).abs() < 1e-2, "{p}");
        }
    }
    assert!(through_middle);
    // Sections of different degrees: a square (degree 1) to a circle (degree 2).
    let square = Curve::new(
        1,
        clamped_knots(9, 1),
        (0..9)
            .map(|i| {
                let a = std::f64::consts::FRAC_PI_4 * i as f64;
                DVec3::new(a.cos(), 0.0, -a.sin()) * if i % 2 == 1 { std::f64::consts::SQRT_2 } else { 1.0 }
            })
            .collect(),
        vec![1.0; 9],
    )
    .unwrap();
    let blend = Surface::loft(&[square, ring(1.0, 1.0)], 3).unwrap();
    assert!(blend.mesh(32, 8).is_ok());
}

#[test]
fn hostile_lofts_are_refused() {
    let c = unit_circle();
    assert!(Surface::loft(std::slice::from_ref(&c), 3).is_err(), "one curve");
    assert!(Surface::loft(&[c.clone(), c.clone()], 3).is_err(), "the same curve twice");
    assert!(Surface::loft(&vec![c.clone(); MAX_SECTIONS + 1], 3).is_err(), "too many");
    let shifted = |y: f64| Curve::circle(Y * y, X, Y.cross(X), 1.0).unwrap();
    assert!(Surface::loft(&[shifted(0.0), shifted(1.0)], usize::MAX).is_ok(), "the cross degree is clamped");
}

fn mesh_area(m: &modelcraft_mesh::PolyMesh) -> f64 {
    let mut area = 0.0;
    for f in 0..m.face_count() as u32 {
        let p: Vec<glam::Vec3> = m.face_vertices(f).map(|i| m.position(i)).collect();
        for k in 1..p.len().saturating_sub(1) {
            area += f64::from((p[k] - p[0]).cross(p[k + 1] - p[0]).length()) * 0.5;
        }
    }
    area
}

#[test]
fn a_planar_surface_fills_a_closed_flat_outline() {
    let disc = Surface::planar(&unit_circle()).unwrap();
    let m = disc.mesh(64, 4).unwrap();
    // `unit_circle` has radius 2: the disc's area is 4π.
    assert!((mesh_area(&m) - 4.0 * std::f64::consts::PI).abs() < 0.04, "area {}", mesh_area(&m));
    let (lo, hi) = m.bounds();
    assert!(lo.z.abs() < 1e-6 && hi.z.abs() < 1e-6, "flat in its plane");
    // A square (degree 1) too.
    let square = polygon(&[DVec3::ZERO, X, X + Y, Y]).unwrap();
    assert!((mesh_area(&Surface::planar(&square).unwrap().mesh(16, 2).unwrap()) - 1.0).abs() < 1e-6);
    // Refused: open, not flat, and a C shape whose centre lies in its notch.
    assert!(Surface::planar(&Curve::line(DVec3::ZERO, X).unwrap()).is_err(), "open");
    let mut bent = unit_circle().points().to_vec();
    bent[2].z = 0.5;
    let bent = Curve::new(2, unit_circle().knots().to_vec(), bent, unit_circle().weights().to_vec()).unwrap();
    assert!(Surface::planar(&bent).is_err(), "not flat");
    let c = [(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (1.0, 1.0), (1.0, 2.0), (3.0, 2.0), (3.0, 3.0), (0.0, 3.0)];
    let c = polygon(&c.map(|(x, y)| DVec3::new(x, y, 0.0))).unwrap();
    assert!(Surface::planar(&c).is_err(), "not star-shaped");
}

#[test]
fn a_birail_carries_its_profile_along_both_rails() {
    // A quarter-round arc from x = 0 to 1 bulging up in y, carried along z by a straight rail at
    // x = 0 and one that spreads to x = 3.
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let arc = Curve::new(2, clamped_knots(3, 2), vec![DVec3::ZERO, DVec3::new(0.5, 0.5, 0.0), X], vec![1.0, s, 1.0]).unwrap();
    let rail_a = Curve::line(DVec3::ZERO, Z * 4.0).unwrap();
    let rail_b = Curve::line(X, DVec3::new(3.0, 0.0, 4.0)).unwrap();
    let sheet = Surface::birail(&arc, &rail_a, &rail_b, 9).unwrap();
    let ((u0, u1), (v0, v1)) = sheet.domain();
    for i in 0..=20 {
        let v = v0 + (v1 - v0) * i as f64 / 20.0;
        let (a, b) = (sheet.point(u0, v), sheet.point(u1, v));
        assert!(a.x.abs() < 1e-9 && a.y.abs() < 1e-9, "on the first rail: {a}");
        assert!(b.y.abs() < 1e-9 && (b.x - (1.0 + b.z * 0.5)).abs() < 1e-6, "on the second rail: {b}");
    }
    // At the start the profile is where it was drawn: the arc's top, not mirrored.
    let top = sheet.point((u0 + u1) * 0.5, v0);
    assert!(top.distance(arc.point(0.5)) < 1e-9, "{top} vs {}", arc.point(0.5));
    // Refused: a profile whose ends meet, and rails that meet.
    assert!(Surface::birail(&unit_circle(), &rail_a, &rail_b, 4).is_err());
    assert!(Surface::birail(&arc, &rail_a, &rail_a, 4).is_err());
}

fn flat_patch() -> Surface {
    let k = vec![0.0, 0.0, 1.0, 1.0];
    let points = vec![DVec3::new(-2.0, 0.0, -2.0), DVec3::new(-2.0, 0.0, 2.0), DVec3::new(2.0, 0.0, -2.0), DVec3::new(2.0, 0.0, 2.0)];
    Surface::new((1, 1), (k.clone(), k), (2, 2), points, vec![1.0; 4]).unwrap()
}

fn unit_sphere() -> Surface {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let half = Curve::new(
        2,
        vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
        vec![-Y, DVec3::new(1.0, -1.0, 0.0), X, DVec3::new(1.0, 1.0, 0.0), Y],
        vec![1.0, s, 1.0, s, 1.0],
    )
    .unwrap();
    Surface::revolve(&half, DVec3::ZERO, Y, std::f64::consts::TAU).unwrap()
}

#[test]
fn interpolation_passes_through_its_points() {
    let pts = [DVec3::ZERO, X, X + Y, Y * 2.0, DVec3::new(-1.0, 1.0, 0.5)];
    let c = interpolate(&pts, 3).unwrap();
    assert_eq!(c.degree(), 3);
    // Every point is on the curve (at its chord-length parameter).
    for p in pts {
        let nearest = (0..=4000).map(|i| c.point(i as f64 / 4000.0).distance(p)).fold(f64::INFINITY, f64::min);
        assert!(nearest < 2e-3, "{p}: {nearest}");
    }
    assert_eq!(c.point(0.0), pts[0]);
    assert!(c.point(1.0).distance(pts[4]) < 1e-12);
    assert_eq!(interpolate(&pts[..2], 3).unwrap().degree(), 1, "the degree is clamped");
    assert!(interpolate(&[X, X, Y], 2).is_err(), "a repeated point");
    assert!(interpolate(&[X], 2).is_err());
}

#[test]
fn the_closest_point_is_found_on_flat_and_curved_surfaces() {
    let patch = flat_patch();
    let (u, v) = patch.closest_param(DVec3::new(0.5, 3.0, -1.0));
    assert!(patch.point(u, v).distance(DVec3::new(0.5, 0.0, -1.0)) < 1e-9);
    let sphere = unit_sphere();
    for p in [DVec3::new(2.0, 1.0, 0.5), DVec3::new(-0.3, -2.0, 1.0), DVec3::new(0.1, 0.2, -3.0)] {
        let (u, v) = sphere.closest_param(p);
        assert!(sphere.point(u, v).distance(p.normalize()) < 1e-7, "{p}");
    }
}

#[test]
fn a_curve_projected_onto_a_surface_lies_on_it() {
    let patch = flat_patch();
    // A circle of radius 0.5 one unit above the patch, dropped straight down.
    let circle = Curve::circle(Y, X, Z, 0.5).unwrap();
    let (on, space) = project_curve(&circle, &patch, Some(-Y), 64).unwrap();
    for i in 0..=50 {
        let s = i as f64 / 50.0;
        let p = on.point(&patch, s);
        assert!(p.y.abs() < 1e-12, "on the patch: {p}");
        assert!((DVec3::new(p.x, 0.0, p.z).length() - 0.5).abs() < 2e-3, "the circle's shadow: {p}");
        let q = space.point(s);
        assert!(q.y.abs() < 1e-9 && (q.length() - 0.5).abs() < 2e-3, "{q}");
    }
    // The same circle to the nearest points gives the same shadow.
    assert!(project_curve(&circle, &patch, None, 64).is_ok());
    // Refused: a curve that misses the surface along the direction, and one around a sphere's seam.
    let far = Curve::circle(DVec3::new(10.0, 1.0, 0.0), X, Z, 0.5).unwrap();
    assert!(project_curve(&far, &patch, Some(-Y), 32).is_err());
    let ring = Curve::circle(DVec3::ZERO, X, Z, 2.0).unwrap();
    assert!(project_curve(&ring, &unit_sphere(), None, 64).is_err(), "around the seam");
}

#[test]
fn rebuilding_keeps_a_polynomial_patch_and_follows_a_sphere() {
    // A bicubic patch with a bump: a 6 × 6 cubic rebuild holds it exactly.
    let k = clamped_knots(4, 3);
    let pts: Vec<DVec3> = (0..16).map(|n| DVec3::new((n / 4) as f64, if n == 5 || n == 10 { 1.5 } else { 0.0 }, (n % 4) as f64)).collect();
    let bump = Surface::new((3, 3), (k.clone(), k), (4, 4), pts, vec![1.0; 16]).unwrap();
    let again = bump.rebuild((3, 3), (6, 6)).unwrap();
    assert_eq!((again.degrees(), again.counts()), ((3, 3), (6, 6)));
    for (u, v) in [(0.1, 0.2), (0.5, 0.5), (0.83, 0.37), (1.0, 0.0)] {
        assert!(again.point(u, v).distance(bump.point(u, v)) < 1e-9, "at {u},{v}");
    }
    // A sphere rebuilt as a plain cubic surface: through every sample, close in between.
    let sphere = unit_sphere();
    let cubic = sphere.rebuild((3, 3), (24, 16)).unwrap();
    assert!(cubic.weights().iter().all(|w| *w == 1.0), "not rational any more");
    let ((u0, u1), (v0, v1)) = sphere.domain();
    for i in 0..24 {
        let (s, t) = (i as f64 / 23.0, (i % 16) as f64 / 15.0);
        assert!(cubic.point(s, t).distance(sphere.point(u0 + (u1 - u0) * s, v0 + (v1 - v0) * t)) < 1e-9, "a sample");
    }
    for i in 0..=40 {
        for j in 0..=40 {
            let p = cubic.point(i as f64 / 40.0, j as f64 / 40.0);
            assert!((p.length() - 1.0).abs() < 1e-2, "{p} is {}", p.length());
        }
    }
    // Counts out of range are refused; degrees are clamped to what the counts allow.
    assert!(sphere.rebuild((3, 3), (1, 5)).is_err());
    assert!(sphere.rebuild((3, 3), (MAX_REBUILD_POINTS + 1, 5)).is_err());
    assert_eq!(sphere.rebuild((9, 9), (3, 3)).unwrap().degrees(), (2, 2));
}

fn linear_patch(x0: f64, x1: f64, y: f64, flip_v: bool) -> Surface {
    let k = vec![0.0, 0.0, 1.0, 1.0];
    let (z0, z1) = if flip_v { (2.0, -2.0) } else { (-2.0, 2.0) };
    let points = vec![DVec3::new(x0, y, z0), DVec3::new(x0, y, z1), DVec3::new(x1, y, z0), DVec3::new(x1, y, z1)];
    Surface::new((1, 1), (k.clone(), k), (2, 2), points, vec![1.0; 4]).unwrap()
}

#[test]
fn a_blend_meets_both_edges_tangent_to_each_surface() {
    // A's far edge (x = 2, height 0) to B's near edge (x = 4, height 2).
    let a = linear_patch(-2.0, 2.0, 0.0, false);
    for flip in [false, true] {
        let b = linear_patch(4.0, 8.0, 2.0, flip);
        let s = blend(&a, Edge::U1, &b, Edge::U0, 1.0, 16).unwrap();
        for i in 0..16 {
            let t = i as f64 / 15.0;
            let (pa, ta) = a.edge_sample(Edge::U1, t);
            let (pb, tb) = b.edge_sample(Edge::U0, if flip { 1.0 - t } else { t });
            let (p0, _, sv0) = s.eval(t, 0.0);
            let (p1, _, sv1) = s.eval(t, 1.0);
            assert!(p0.distance(pa) < 1e-9 && p1.distance(pb) < 1e-9, "on both edges (flip {flip}) at {t}");
            assert!(sv0.normalize().dot(ta.normalize()) > 0.9999, "leaves A along its tangent");
            assert!(sv1.normalize().dot(-tb.normalize()) > 0.9999, "arrives into B along its tangent");
        }
    }
    // Refused: no tension, and edges that touch.
    let b = linear_patch(4.0, 8.0, 2.0, false);
    assert!(blend(&a, Edge::U1, &b, Edge::U0, 0.0, 8).is_err());
    let touching = linear_patch(2.0, 6.0, 0.0, false);
    assert!(blend(&a, Edge::U1, &touching, Edge::U0, 1.0, 8).is_err());
}

fn plane(points: [DVec3; 4]) -> Surface {
    let k = vec![0.0, 0.0, 1.0, 1.0];
    Surface::new((1, 1), (k.clone(), k), (2, 2), points.to_vec(), vec![1.0; 4]).unwrap()
}

#[test]
fn a_rolling_ball_fillet_rounds_a_right_angle_exactly() {
    // A floor (y = 0, its normal down) and a wall (x = 0, its normal along +x) meeting along z.
    let floor = plane([DVec3::new(-2.0, 0.0, -2.0), DVec3::new(-2.0, 0.0, 2.0), DVec3::new(2.0, 0.0, -2.0), DVec3::new(2.0, 0.0, 2.0)]);
    let wall = plane([DVec3::new(0.0, -2.0, -2.0), DVec3::new(0.0, -2.0, 2.0), DVec3::new(0.0, 2.0, -2.0), DVec3::new(0.0, 2.0, 2.0)]);
    let f = fillet(&floor, true, &wall, false, 0.5).unwrap();
    assert!(!f.closed);
    let ((u0, u1), (v0, v1)) = f.surface.domain();
    let mut z = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..=30 {
        for j in 0..=10 {
            let p = f.surface.point(u0 + (u1 - u0) * i as f64 / 30.0, v0 + (v1 - v0) * j as f64 / 10.0);
            let off = ((p.x - 0.5).powi(2) + (p.y - 0.5).powi(2)).sqrt();
            assert!((off - 0.5).abs() < 1e-6, "on the quarter circle round (0.5, 0.5): {p}");
            assert!(p.x <= 0.5 + 1e-9 && p.y <= 0.5 + 1e-9, "the corner's side: {p}");
            z = (z.0.min(p.z), z.1.max(p.z));
        }
    }
    assert!(z.0 < -1.9 && z.1 > 1.9, "along the whole meeting line: {z:?}");
    // The contacts: x = 0.5 on the floor (u = 0.625), y = 0.5 on the wall (u = 0.625).
    assert!(f.contact_a.iter().all(|(u, _)| (u - 0.625).abs() < 1e-6));
    assert!(f.contact_b.iter().all(|(u, _)| (u - 0.625).abs() < 1e-6));
    // Tangent to the floor where it touches it: the fillet runs across horizontally there.
    let (_, _, across) = f.surface.eval(0.5 * (u0 + u1), v0);
    assert!(across.normalize().y.abs() < 1e-6, "{across}");
    // Refused: no radius, and two parallel planes that never meet.
    assert!(fillet(&floor, true, &wall, false, 0.0).is_err());
    let ceiling = plane([DVec3::new(-2.0, 3.0, -2.0), DVec3::new(-2.0, 3.0, 2.0), DVec3::new(2.0, 3.0, -2.0), DVec3::new(2.0, 3.0, 2.0)]);
    assert!(fillet(&floor, true, &ceiling, false, 0.5).is_err());
}
