use super::*;
use proptest::prelude::*;

fn cube() -> PolyMesh {
    let p = vec![
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, -0.5, -0.5),
        Vec3::new(0.5, 0.5, -0.5),
        Vec3::new(-0.5, 0.5, -0.5),
        Vec3::new(-0.5, -0.5, 0.5),
        Vec3::new(0.5, -0.5, 0.5),
        Vec3::new(0.5, 0.5, 0.5),
        Vec3::new(-0.5, 0.5, 0.5),
    ];
    let f: Vec<Vec<u32>> = vec![vec![0, 3, 2, 1], vec![4, 5, 6, 7], vec![0, 1, 5, 4], vec![2, 3, 7, 6], vec![1, 2, 6, 5], vec![3, 0, 4, 7]];
    PolyMesh::from_faces(p, &f).expect("a cube")
}

fn lay(kind: &str, target: Option<&PolyMesh>) -> CloneSet {
    Cloner::default_of(kind).expect("kind").generate(target).expect("layout")
}

fn translation(set: &CloneSet, i: usize) -> Vec3 {
    set.instances[i].matrix.w_axis.truncate()
}

#[test]
fn every_kind_has_a_default_and_names_itself() {
    for k in KINDS {
        let c = Cloner::default_of(k).expect("default");
        assert_eq!(c.kind(), *k);
    }
    assert!(Cloner::default_of("hexagons").is_none());
}

#[test]
fn linear_steps_offset_rotation_and_scale() {
    let c =
        Cloner { layout: Layout::Linear { count: 4, offset: Vec3::new(2.0, 0.0, 0.0), rotation: Vec3::new(0.0, 30.0, 0.0), scale: Vec3::splat(0.5) }, seed: 0 };
    let set = c.generate(None).expect("linear");
    assert_eq!(set.len(), 4);
    assert!((translation(&set, 3) - Vec3::new(6.0, 0.0, 0.0)).length() < 1e-5);
    let (s, r, _) = set.instances[2].matrix.to_scale_rotation_translation();
    assert!((s - Vec3::splat(2.0)).length() < 1e-5);
    assert!((r.to_euler(EulerRot::XYZ).1.to_degrees() - 60.0).abs() < 1e-3);
    assert_eq!(set.instances[0].index, 0);
    assert!(!set.truncated);
}

#[test]
fn radial_full_turn_does_not_repeat_the_first_clone_and_faces_outwards() {
    let set = lay("radial", None);
    assert_eq!(set.len(), 8);
    for i in 0..8 {
        assert!((translation(&set, i).length() - 2.0).abs() < 1e-4, "on the ring");
        // The clone's +X points away from the centre.
        let out = set.instances[i].matrix.transform_vector3(Vec3::X);
        assert!(out.dot(translation(&set, i).normalize()) > 0.999);
    }
    assert!((translation(&set, 0) - translation(&set, 7)).length() > 0.5);
    // Not a full turn: an arc includes both ends.
    let arc = Cloner { layout: Layout::Radial { count: 3, radius: 1.0, axis: Axis::Z, start: 0.0, end: 180.0, align: false }, seed: 0 };
    let set = arc.generate(None).expect("arc");
    assert!((translation(&set, 0) - Vec3::X).length() < 1e-5);
    assert!((translation(&set, 2) + Vec3::X).length() < 1e-4);
    assert!(translation(&set, 1).z.abs() < 1e-5);
}

#[test]
fn grid_is_centred_and_counts_the_product() {
    let c = Cloner { layout: Layout::Grid { count: [3, 2, 2], spacing: Vec3::new(1.0, 2.0, 3.0) }, seed: 0 };
    let set = c.generate(None).expect("grid");
    assert_eq!(set.len(), 12);
    let sum: Vec3 = (0..12).map(|i| translation(&set, i)).sum();
    assert!(sum.length() < 1e-4, "centred on the origin");
    assert!(translation(&set, 0).x < 0.0);
}

#[test]
fn a_layout_past_the_cap_stops_and_says_so() {
    let c = Cloner { layout: Layout::Grid { count: [u32::MAX, u32::MAX, u32::MAX], spacing: Vec3::ONE }, seed: 0 };
    let set = c.generate(None).expect("grid");
    assert_eq!(set.len(), MAX_CLONES);
    assert!(set.truncated);
    let c = Cloner { layout: Layout::Scatter { count: u32::MAX, extent: Vec3::ONE }, seed: 0 };
    let set = c.generate(None).expect("scatter");
    assert_eq!(set.len(), MAX_CLONES);
    assert!(set.truncated);
}

#[test]
fn scatter_is_seeded_and_stays_in_its_box() {
    let mut a = Cloner::default_of("scatter").expect("scatter");
    let first = a.generate(None).expect("a");
    assert_eq!(first, a.generate(None).expect("again"), "same seed, same clones");
    a.seed = 2;
    assert_ne!(first, a.generate(None).expect("b"), "another seed, other clones");
    for i in 0..first.len() {
        assert!(translation(&first, i).abs().max_element() <= 2.0 + 1e-5);
    }
    // Spread over the box rather than bunched.
    let mean: Vec3 = (0..first.len()).map(|i| translation(&first, i)).sum::<Vec3>() / first.len() as f32;
    assert!(mean.length() < 1.2);
}

#[test]
fn surface_clones_sit_on_the_target_and_stand_on_it() {
    let cube = cube();
    let set = lay("surface", Some(&cube));
    assert_eq!(set.len(), 60);
    for i in 0..set.len() {
        let p = translation(&set, i);
        assert!((p.abs().max_element() - 0.5).abs() < 1e-4, "on a face of the cube: {p:?}");
        // +Y follows a face normal: one of the axes, towards the side the point is on.
        let up = set.instances[i].matrix.transform_vector3(Vec3::Y);
        let on_face = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().any(|a| (p.dot(a).abs() - 0.5).abs() < 1e-3 && up.dot(a * p.dot(a).signum()) > 0.99);
        assert!(on_face, "clone {i} at {p:?} stands along {up:?}");
    }
}

#[test]
fn clones_on_an_unevenly_scaled_target_follow_the_true_normal() {
    // Rotate first, then stretch: a direction pushed through this matrix would tilt off the
    // surface, a normal moved by the inverse transpose does not.
    let frame = Mat4::from_scale(Vec3::new(3.0, 1.0, 1.0)) * Mat4::from_rotation_z(0.6);
    let normal_matrix = frame.inverse().transpose();
    let cube = cube();
    let set = Cloner::default_of("surface").expect("surface").generate_in(Some(&cube), frame).expect("layout");
    let mut checked = 0;
    for i in &set.instances {
        let local = frame.inverse().transform_point3(i.matrix.w_axis.truncate());
        let faces: Vec<usize> = (0..3).filter(|k| (local[*k].abs() - 0.5).abs() < 1e-3).collect();
        // A point on an edge lies on two faces; either normal is right, so skip those.
        let [k] = faces[..] else { continue };
        let mut n = Vec3::ZERO;
        n[k] = local[k].signum();
        let expect = normal_matrix.transform_vector3(n).normalize();
        let up = i.matrix.transform_vector3(Vec3::Y);
        assert!(up.dot(expect) > 0.999, "stands along {up:?}, the surface normal is {expect:?}");
        checked += 1;
    }
    assert!(checked > 20, "most points are inside a face, got {checked}");
    // Vertices: the vertex normal moves by the inverse transpose too.
    let set = Cloner::default_of("vertices").expect("vertices").generate_in(Some(&cube), frame).expect("layout");
    let normals = cube.vertex_normals();
    for (n, i) in set.instances.iter().enumerate() {
        let expect = normal_matrix.transform_vector3(normals[n]).normalize();
        assert!(i.matrix.transform_vector3(Vec3::Y).dot(expect) > 0.999);
    }
    // A mirroring frame still stands the clones outwards, and a broken frame is ignored.
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let set = Cloner::default_of("surface").expect("surface").generate_in(Some(&cube), mirror).expect("layout");
    for i in &set.instances {
        assert!(i.matrix.transform_vector3(Vec3::Y).dot(i.matrix.w_axis.truncate()) > 0.0, "outwards");
    }
    let plain = Cloner::default_of("surface").expect("surface");
    assert_eq!(plain.generate_in(Some(&cube), Mat4::ZERO), plain.generate(Some(&cube)));
}

#[test]
fn vertices_puts_one_clone_on_each_vertex() {
    let cube = cube();
    let set = lay("vertices", Some(&cube));
    assert_eq!(set.len(), 8);
    for (i, p) in cube.positions().iter().enumerate() {
        assert!((translation(&set, i) - *p).length() < 1e-6);
    }
}

#[test]
fn target_layouts_report_a_missing_or_empty_target() {
    let c = Cloner::default_of("surface").expect("surface");
    assert_eq!(c.generate(None), Err(CloneError::NeedsTarget));
    assert_eq!(c.generate(Some(&PolyMesh::default())), Err(CloneError::EmptyTarget));
    let v = Cloner::default_of("vertices").expect("vertices");
    assert_eq!(v.generate(None), Err(CloneError::NeedsTarget));
    assert_eq!(v.generate(Some(&PolyMesh::default())), Err(CloneError::EmptyTarget));
}

#[test]
fn clones_are_data_not_meshes() {
    let set = Cloner { layout: Layout::Grid { count: [100, 1, 100], spacing: Vec3::ONE }, seed: 0 }.generate(None).expect("grid");
    assert_eq!(set.len(), MAX_CLONES);
    assert!(std::mem::size_of::<CloneInstance>() <= 96);
    assert!(set.len() * std::mem::size_of::<CloneInstance>() < 1_000_000);
}

#[test]
fn cloners_round_trip_through_json() {
    for k in KINDS {
        let c = Cloner::default_of(k).expect("default");
        let json = serde_json::to_string(&c).expect("serialize");
        assert!(json.contains(&format!("\"mode\":\"{k}\"")), "{json}");
        assert_eq!(serde_json::from_str::<Cloner>(&json).expect("parse"), c);
    }
    // A file without a seed still reads.
    let c: Cloner = serde_json::from_str(r#"{"mode":"vertices","align":false}"#).expect("no seed");
    assert_eq!(c.seed, 0);
}

fn any_f32() -> impl Strategy<Value = f32> {
    prop_oneof![proptest::num::f32::ANY, -1000.0f32..1000.0, Just(f32::NAN), Just(f32::INFINITY), Just(0.0)]
}

fn any_vec3() -> impl Strategy<Value = Vec3> {
    (any_f32(), any_f32(), any_f32()).prop_map(|(x, y, z)| Vec3::new(x, y, z))
}

fn any_axis() -> impl Strategy<Value = Axis> {
    prop_oneof![Just(Axis::X), Just(Axis::Y), Just(Axis::Z)]
}

fn any_layout() -> impl Strategy<Value = Layout> {
    prop_oneof![
        (any::<u32>(), any_vec3(), any_vec3(), any_vec3()).prop_map(|(count, offset, rotation, scale)| Layout::Linear { count, offset, rotation, scale }),
        (any::<u32>(), any_f32(), any_axis(), any_f32(), any_f32(), any::<bool>()).prop_map(|(count, radius, axis, start, end, align)| Layout::Radial {
            count,
            radius,
            axis,
            start,
            end,
            align
        }),
        (any::<[u32; 3]>(), any_vec3()).prop_map(|(count, spacing)| Layout::Grid { count, spacing }),
        (any::<u32>(), any_vec3()).prop_map(|(count, extent)| Layout::Scatter { count, extent }),
        (any::<u32>(), any::<bool>()).prop_map(|(count, align)| Layout::Surface { count, align }),
        any::<bool>().prop_map(|align| Layout::Vertices { align }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever the numbers (NaN, infinite, huge, zero): the clones are finite, never more than the
    /// cap, deterministic, and a layout that asked for more says it was cut.
    #[test]
    fn any_layout_gives_finite_bounded_deterministic_clones(layout in any_layout(), seed in any::<u32>()) {
        let c = Cloner { layout, seed };
        let target = cube();
        let a = c.generate(Some(&target)).expect("a cube is a valid target");
        prop_assert!(a.len() <= MAX_CLONES);
        prop_assert!(!a.is_empty());
        prop_assert!(a.instances.iter().all(|i| i.matrix.is_finite() && i.color.iter().all(|c| c.is_finite())));
        prop_assert_eq!(&a, &c.generate(Some(&target)).expect("again"));
        let asked = c.layout.requested(target.vertex_count());
        prop_assert_eq!(a.truncated, asked > a.len() as u64);
        for (n, i) in a.instances.iter().enumerate() {
            prop_assert_eq!(i.index as usize, n);
        }
    }

    /// The scale of a clone never reaches zero, so no clone is singular.
    #[test]
    fn clones_never_collapse(layout in any_layout()) {
        let set = Cloner { layout, seed: 3 }.generate(Some(&cube())).expect("generate");
        for i in &set.instances {
            let (s, _, _) = i.matrix.to_scale_rotation_translation();
            prop_assert!(s.is_finite() && s.min_element() > 0.0);
        }
    }
}

#[test]
fn honeycomb_rows_are_shifted_packed_and_centred() {
    let c = Cloner { layout: Layout::Honeycomb { count: [4, 3], spacing: 2.0, axis: Axis::Y }, seed: 0 };
    let set = c.generate(None).expect("honeycomb");
    assert_eq!(set.len(), 12);
    // In the XZ plane (across Y), rows along Z.
    assert!(set.instances.iter().all(|i| i.matrix.w_axis.y.abs() < 1e-6));
    let row = 2.0 * 3f32.sqrt() / 2.0;
    assert!(((translation(&set, 4) - translation(&set, 0)).x - (row)).abs() < 1e-5, "rows packed sqrt(3)/2 apart");
    // The second row is shifted half a step along Z.
    assert!(((translation(&set, 4) - translation(&set, 0)).z - 1.0).abs() < 1e-5);
    // Every inner clone has six neighbours one spacing away.
    let p = translation(&set, 5);
    let near = (0..12).filter(|j| *j != 5 && ((translation(&set, *j) - p).length() - 2.0).abs() < 1e-4).count();
    assert_eq!(near, 6);
    // Centred on the origin.
    let mean = set.instances.iter().map(|i| i.matrix.w_axis.truncate()).sum::<Vec3>() / 12.0;
    assert!(mean.length() < 1e-4, "{mean}");
    // Capped like a grid.
    let big = Cloner { layout: Layout::Honeycomb { count: [u32::MAX, u32::MAX], spacing: f32::NAN, axis: Axis::Z }, seed: 0 };
    let set = big.generate(None).expect("capped");
    assert_eq!(set.len(), MAX_CLONES);
    assert!(set.truncated);
    assert!(set.instances.iter().all(|i| i.matrix.is_finite()));
}

fn along(layout: Layout, paths: &[Path<'_>], frame: Mat4) -> CloneSet {
    Cloner { layout, seed: 0 }.generate_along(paths, frame).expect("along a spline")
}

#[test]
fn spline_clones_spread_evenly_by_length_and_turn_along_the_curve() {
    // An L: 3 along +X, then 1 along +Z, 4 long in all.
    let pts = [Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 1.0)];
    let set = along(Layout::Spline { count: 5, start: 0.0, end: 1.0, align: true }, &[Path { points: &pts, closed: false }], Mat4::IDENTITY);
    assert_eq!(set.len(), 5);
    let want = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 0.0), Vec3::new(3.0, 0.0, 1.0)];
    for (i, w) in want.iter().enumerate() {
        assert!((translation(&set, i) - *w).length() < 1e-4, "clone {i} at {}", translation(&set, i));
    }
    // +X follows the curve and +Y stays up on a flat curve.
    let m = set.instances[1].matrix;
    assert!(m.transform_vector3(Vec3::X).dot(Vec3::X) > 0.999);
    assert!(m.transform_vector3(Vec3::Y).dot(Vec3::Y) > 0.999);
    let m = set.instances[4].matrix;
    assert!(m.transform_vector3(Vec3::X).dot(Vec3::Z) > 0.999);
    assert!(m.transform_vector3(Vec3::Y).dot(Vec3::Y) > 0.999);
    // Without align the clones keep their own orientation.
    let flat = along(Layout::Spline { count: 5, start: 0.0, end: 1.0, align: false }, &[Path { points: &pts, closed: false }], Mat4::IDENTITY);
    assert!(flat.instances.iter().all(|i| i.matrix.transform_vector3(Vec3::X).dot(Vec3::X) > 0.999));
}

#[test]
fn a_closed_spline_does_not_stack_the_last_clone_on_the_first_and_a_part_range_does() {
    let square = [Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 1.0)];
    let set = along(Layout::Spline { count: 4, start: 0.0, end: 1.0, align: true }, &[Path { points: &square, closed: true }], Mat4::IDENTITY);
    for (i, p) in square.iter().enumerate() {
        assert!((translation(&set, i) - *p).length() < 1e-4, "one clone on each corner");
    }
    // Half the way round, both ends included.
    let half = along(Layout::Spline { count: 3, start: 0.0, end: 0.5, align: true }, &[Path { points: &square, closed: true }], Mat4::IDENTITY);
    assert!((translation(&half, 2) - Vec3::new(1.0, 0.0, 1.0)).length() < 1e-4);
}

#[test]
fn spline_clones_follow_the_target_frame_and_refuse_a_missing_or_empty_curve() {
    let pts = [Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)];
    let frame = Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0));
    let set = along(Layout::Spline { count: 2, start: 0.0, end: 1.0, align: true }, &[Path { points: &pts, closed: false }], frame);
    assert!((translation(&set, 1) - Vec3::new(2.0, 5.0, 0.0)).length() < 1e-4);
    let c = Cloner::default_of("spline").expect("spline");
    assert_eq!(c.generate(None), Err(CloneError::NeedsSpline));
    assert_eq!(c.generate(Some(&cube())), Err(CloneError::NeedsSpline));
    assert_eq!(c.generate_along(&[], Mat4::IDENTITY), Err(CloneError::EmptySpline));
    let dot = [Vec3::ONE, Vec3::ONE];
    assert_eq!(c.generate_along(&[Path { points: &dot, closed: false }], Mat4::IDENTITY), Err(CloneError::EmptySpline));
    // A vertical curve still gets a clean frame.
    let up = [Vec3::ZERO, Vec3::Y];
    let v = c.generate_along(&[Path { points: &up, closed: false }], Mat4::IDENTITY).expect("vertical");
    assert!(v.instances.iter().all(|i| i.matrix.is_finite() && (i.matrix.determinant() - 1.0).abs() < 1e-3));
    // The other layouts ignore paths.
    assert!(Cloner::default_of("linear").expect("linear").generate_along(&[Path { points: &pts, closed: false }], Mat4::IDENTITY).is_ok());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Any curve and any numbers: finite, rigid (no scale), bounded and deterministic clones, or a
    /// clear error.
    #[test]
    fn any_spline_layout_gives_finite_rigid_bounded_clones(
        count in any::<u32>(), start in any_f32(), end in any_f32(), align in any::<bool>(),
        pts in proptest::collection::vec(any_vec3(), 0..40), closed in any::<bool>(),
    ) {
        let c = Cloner { layout: Layout::Spline { count, start, end, align }, seed: 0 };
        let paths = [Path { points: &pts, closed }];
        match c.generate_along(&paths, Mat4::IDENTITY) {
            Ok(set) => {
                prop_assert!(!set.is_empty() && set.len() <= MAX_CLONES);
                prop_assert!(set.instances.iter().all(|i| i.matrix.is_finite() && (i.matrix.determinant() - 1.0).abs() < 1e-2));
                prop_assert_eq!(set.truncated, u64::from(count.max(1)) > set.len() as u64);
                prop_assert_eq!(Ok(set), c.generate_along(&paths, Mat4::IDENTITY));
            }
            Err(e) => prop_assert!(matches!(e, CloneError::EmptySpline)),
        }
    }
}

/// Flat squares (one patch each) of side 1 at the given lower-left corners: letters of a text.
fn letters(at: &[(f32, f32)]) -> PolyMesh {
    let mut pos = Vec::new();
    let mut polys = Vec::new();
    for (i, (x, y)) in at.iter().enumerate() {
        let b = pos.len() as u32;
        pos.extend([Vec3::new(*x, *y, 0.0), Vec3::new(x + 1.0, *y, 0.0), Vec3::new(x + 1.0, y + 1.0, 0.0), Vec3::new(*x, y + 1.0, 0.0)]);
        polys.push(modelcraft_mesh::Polygon { verts: vec![b, b + 1, b + 2, b + 3], patch: i as u32, ..Default::default() });
    }
    PolyMesh::build(pos, polys).expect("letters").0
}

#[test]
fn pieces_group_by_letter_word_and_line_in_reading_order() {
    // "AB C" on the top line (a word space between B and C), "DE" below.
    let m = letters(&[(0.0, 2.0), (1.1, 2.0), (2.8, 2.0), (0.0, 0.0), (1.1, 0.0)]);
    let pieces = piece_groups(&m, PieceGroup::Piece);
    assert_eq!(pieces.len(), 5);
    assert!((pieces[0].centre - Vec3::new(0.5, 2.5, 0.0)).length() < 1e-5);
    let words = piece_groups(&m, PieceGroup::Word);
    assert_eq!(words.len(), 3, "AB, C, DE");
    assert_eq!(words[0].faces, vec![0, 1]);
    assert_eq!(words[1].faces, vec![2]);
    assert_eq!(words[2].faces, vec![3, 4]);
    let lines = piece_groups(&m, PieceGroup::Line);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].faces, vec![0, 1, 2], "the top line first");
    assert!((lines[1].centre - Vec3::new(1.05, 0.5, 0.0)).length() < 1e-5);
    // The layout itself is laid out from the source, not by generate.
    let c = Cloner::default_of("pieces").expect("pieces");
    assert!(c.moves_pieces());
    assert_eq!(c.generate(None), Err(CloneError::NeedsPieces));
    let back: Cloner = serde_json::from_str(r#"{"mode":"pieces","by":"word"}"#).expect("json");
    assert_eq!(back.layout, Layout::Pieces { by: PieceGroup::Word });
}
