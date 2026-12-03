use super::insert::*;
use super::*;
use glam::{Mat4, Vec3};
use modelcraft_mesh::PolyMesh;
use modelcraft_ops::primitives::Primitive;

fn ball() -> SculptMesh {
    let m = Primitive::RoundCube { radius: 1.0, segments: 12 }.build().unwrap();
    SculptMesh::new(&m, None, None)
}

/// The mesh with the added geometry builds without repair (closed shells, no broken edges).
fn clean(s: &SculptMesh) -> bool {
    let polys = s.triangles().iter().map(|t| modelcraft_mesh::Polygon::new(t.to_vec())).collect();
    let (m, report) = PolyMesh::build(s.positions.clone(), polys).unwrap();
    report.is_clean() && m.face_count() == s.triangle_count()
}

fn closed(p: &Part) -> bool {
    // Every edge is used once in each direction.
    let mut edges = std::collections::HashMap::new();
    for t in &p.tris {
        for c in 0..3 {
            *edges.entry((t[c], t[(c + 1) % 3])).or_insert(0) += 1;
        }
    }
    edges.iter().all(|((a, b), n)| *n == 1 && edges.get(&(*b, *a)) == Some(&1))
}

fn volume(p: &Part) -> f32 {
    let q = |i: u32| p.positions[i as usize];
    p.tris.iter().map(|[a, b, c]| q(*a).dot(q(*b).cross(q(*c)))).sum::<f32>() / 6.0
}

#[test]
fn builtin_parts_are_closed_outward_and_fit_a_unit_box() {
    for shape in PartShape::ALL {
        let p = Part::builtin(shape);
        assert!(!p.tris.is_empty(), "{shape:?}");
        assert!(closed(&p), "{shape:?} is not closed");
        assert!(volume(&p) > 0.0, "{shape:?} faces inward");
        let side = p.positions.iter().fold(0.0f32, |m, v| m.max(v.abs().max_element()));
        assert!((side - 0.5).abs() < 0.02, "{shape:?} side {side}");
    }
}

#[test]
fn inserted_part_lands_on_the_surface_along_the_normal() {
    let mut s = ball();
    let (_, hit, _) = s.raycast(Vec3::new(0.0, 0.0, 5.0), -Vec3::Z).unwrap();
    let place = Placement { point: hit, normal: Vec3::Z, size: 0.4, turn: 30.0, lift: 0.5 };
    let part = Part::builtin(PartShape::Cylinder).transformed(place.matrix(s.max_insert_size()).unwrap());
    let (v0, t0) = (s.vertex_count(), s.triangle_count());
    let u = s.add_geometry(&part, &Symmetry::default()).unwrap();
    assert!(u.topo.is_some() && s.topology_changed());
    assert_eq!(s.vertex_count(), v0 + part.positions.len());
    let added = &s.positions[v0..];
    // The cylinder's axis follows +Z: its base rests on the hit point, its top a size above.
    let (lo, hi) = added.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.z), hi.max(p.z)));
    assert!((lo - hit.z).abs() < 1e-4 && (hi - hit.z - 0.4).abs() < 1e-4, "{lo} {hi}");
    let mid = added.iter().copied().sum::<Vec3>() / added.len() as f32;
    assert!(mid.truncate().distance(hit.truncate()) < 1e-3);
    // One new patch for all of it, and the result is a valid mesh.
    let patches = s.triangle_patches();
    let new_patch = patches[t0];
    assert!(patches[t0..].iter().all(|p| *p == new_patch) && !patches[..t0].contains(&new_patch));
    assert!(clean(&s));
    assert_eq!(s.to_poly_mesh().unwrap().vertex_count(), s.vertex_count());
}

#[test]
fn undo_and_redo_are_exact() {
    let mut s = ball();
    let before = (s.positions.clone(), s.triangles().to_vec());
    let part =
        Part::builtin(PartShape::Torus).transformed(Placement { point: Vec3::Y, normal: Vec3::Y, size: 0.5, turn: 0.0, lift: 0.0 }.matrix(10.0).unwrap());
    let u = s.add_geometry(&part, &Symmetry::default()).unwrap();
    let after = (s.positions.clone(), s.triangles().to_vec());
    s.apply_undo(&u, false);
    assert_eq!((s.positions.clone(), s.triangles().to_vec()), before);
    assert!(!s.topology_changed());
    s.apply_undo(&u, true);
    assert_eq!((s.positions.clone(), s.triangles().to_vec()), after);
}

#[test]
fn symmetry_adds_the_mirrored_copy() {
    let mut s = ball();
    let part = Part::builtin(PartShape::Cube)
        .transformed(Placement { point: Vec3::new(0.6, 0.0, 1.0), normal: Vec3::Z, size: 0.2, turn: 0.0, lift: 0.0 }.matrix(10.0).unwrap());
    let v0 = s.vertex_count();
    let sym = Symmetry { x: true, ..Symmetry::default() };
    s.add_geometry(&part, &sym).unwrap();
    let n = part.positions.len();
    assert_eq!(s.vertex_count(), v0 + 2 * n);
    for k in 0..n {
        let (a, b) = (s.positions[v0 + k], s.positions[v0 + n + k]);
        assert_eq!(a * Vec3::new(-1.0, 1.0, 1.0), b);
    }
    // The mirrored copy still faces outward.
    let copy = Part {
        positions: s.positions[v0 + n..].to_vec(),
        tris: s.triangles()[s.triangle_count() - part.tris.len()..].iter().map(|t| t.map(|v| v - (v0 + n) as u32)).collect(),
    };
    assert!(volume(&copy) > 0.0);
    assert!(clean(&s));
}

#[test]
fn tube_follows_the_stroke_at_the_radius_with_closed_caps() {
    let pts: Vec<Vec3> = (0..=10).map(|i| Vec3::new(i as f32 * 0.2 - 1.0, 0.0, 1.0)).collect();
    let spec = TubeSpec { points: pts, pressure: Vec::new(), radius: 0.1, segments: 8, caps: true };
    let p = tube(&spec, 10.0).unwrap();
    assert!(closed(&p) && volume(&p) > 0.0);
    // Every ring point is the radius away from the line (caps' centres are on it).
    for v in &p.positions {
        let d = Vec3::new(0.0, v.y, v.z - 1.0).length();
        assert!(d < 1e-4 || (d - 0.1).abs() < 1e-4, "{v}");
        assert!(v.x >= -1.0 - 1e-4 && v.x <= 1.0 + 1e-4);
    }
    // Open ends without caps; pressure narrows the tube.
    let open = tube(&TubeSpec { caps: false, ..spec.clone() }, 10.0).unwrap();
    assert!(!closed(&open) && open.positions.len() == p.positions.len() - 2);
    let thin = tube(&TubeSpec { pressure: vec![0.5; 11], ..spec.clone() }, 10.0).unwrap();
    let r = thin.positions.iter().map(|v| Vec3::new(0.0, v.y, v.z - 1.0).length()).fold(0.0f32, f32::max);
    assert!((r - 0.05).abs() < 1e-4);
    let mut s = ball();
    s.add_geometry(&p, &Symmetry::default()).unwrap();
    assert!(clean(&s));
}

#[test]
fn tube_on_a_curved_stroke_does_not_twist_and_stays_valid() {
    let pts: Vec<Vec3> = (0..40)
        .map(|i| {
            let a = i as f32 * 0.15;
            Vec3::new(a.cos(), a.sin(), i as f32 * 0.02)
        })
        .collect();
    let p = tube(&TubeSpec { points: pts, pressure: Vec::new(), radius: 0.05, segments: 6, caps: true }, 10.0).unwrap();
    assert!(closed(&p) && volume(&p) > 0.0);
    // Neighbouring rings' first corners stay close: no sudden turn of the frame.
    let ring = 6;
    let rings = (p.positions.len() - 2) / ring;
    for k in 1..rings {
        let (a, b) = (p.positions[(k - 1) * ring], p.positions[k * ring]);
        assert!(a.distance(b) < 0.1, "ring {k} jumps");
    }
}

#[test]
fn hostile_input_is_refused_or_capped() {
    let mut s = ball();
    // NaN and zero normals.
    let bad = Placement { point: Vec3::NAN, normal: Vec3::Z, size: 1.0, turn: 0.0, lift: 0.0 };
    assert_eq!(bad.matrix(10.0), Err(InsertError::NotFinite));
    let flat = Placement { point: Vec3::ZERO, normal: Vec3::ZERO, size: 1.0, turn: 0.0, lift: 0.0 };
    assert_eq!(flat.matrix(10.0), Err(InsertError::BadNormal));
    // A huge size is capped to the most the mesh takes.
    let huge = Placement { point: Vec3::ZERO, normal: Vec3::Y, size: 1e30, turn: 0.0, lift: 0.0 };
    let m = huge.matrix(s.max_insert_size()).unwrap();
    assert!((m.x_axis.length() - s.max_insert_size()).abs() < 1e-3);
    // Empty, one-point and NaN strokes; too many points.
    let spec = |points: Vec<Vec3>| TubeSpec { points, pressure: Vec::new(), radius: 0.1, segments: 8, caps: true };
    assert_eq!(tube(&spec(Vec::new()), 1.0), Err(InsertError::TooShort));
    assert_eq!(tube(&spec(vec![Vec3::ONE; 5]), 1.0), Err(InsertError::TooShort));
    assert_eq!(tube(&spec(vec![Vec3::ZERO, Vec3::NAN]), 1.0), Err(InsertError::NotFinite));
    assert_eq!(tube(&spec(vec![Vec3::ZERO; MAX_TUBE_POINTS + 1]), 1.0), Err(InsertError::TooManyPoints));
    // A huge radius and silly segment counts are capped; NaN pressure counts as full.
    let t = tube(&TubeSpec { radius: 1e20, segments: 100_000, pressure: vec![f32::NAN, -3.0], ..spec(vec![Vec3::ZERO, Vec3::X * 100.0]) }, 2.0).unwrap();
    assert!(t.positions.iter().all(|v| v.is_finite() && Vec3::new(0.0, v.y, v.z).length() <= 2.0 + 1e-3));
    assert_eq!(t.tris.len() % MAX_TUBE_SEGMENTS as usize, 0);
    // A part over the element cap is refused and nothing changes.
    let big = Part { positions: vec![Vec3::ZERO; 3], tris: vec![[0, 1, 2]; MAX_PART_TRIANGLES + 1] };
    let n = s.vertex_count();
    assert!(matches!(s.add_geometry(&big, &Symmetry::default()), Err(InsertError::TooLarge(_))));
    let nan = Part { positions: vec![Vec3::NAN, Vec3::X, Vec3::Y], tris: vec![[0, 1, 2]] };
    assert_eq!(s.add_geometry(&nan, &Symmetry::default()), Err(InsertError::NotFinite));
    assert_eq!(s.add_geometry(&Part::default(), &Symmetry::default()), Err(InsertError::Empty));
    // Broken triangles (out-of-range indices) are refused.
    let broken = Part { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], tris: vec![[0, 1, 7]] };
    assert!(matches!(s.add_geometry(&broken, &Symmetry::default()), Err(InsertError::Topology(_))));
    assert_eq!(s.vertex_count(), n);
    // Not while a stroke is open.
    s.begin_stroke(BrushSettings::new(BrushKind::Draw, 0.2));
    assert_eq!(s.add_geometry(&Part::builtin(PartShape::Cube), &Symmetry::default()), Err(InsertError::InStroke));
}

#[test]
fn any_mesh_becomes_a_part_of_side_one() {
    let m = Primitive::RoundCube { radius: 3.0, segments: 4 }.build().unwrap();
    let mut moved = m.clone();
    moved.map_positions(|_, p| p * Vec3::new(2.0, 1.0, 1.0) + Vec3::splat(7.0));
    let p = Part::from_mesh(&moved).unwrap();
    let (lo, hi) = p.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    assert!((hi - lo).max_element() - 1.0 < 1e-5 && (lo + hi).length() < 1e-4);
    assert_eq!(p.tris.len(), m.triangle_count());
    let _ = Mat4::IDENTITY;
}

#[test]
fn a_part_inserted_into_a_mesh_with_uvs_keeps_the_uvs_and_undoes_exactly() {
    // A cube built as a primitive has UVs; without UVs for the new triangles the insert was refused.
    let cube = Primitive::Cube { size: Vec3::splat(2.0), segments: 2 }.build().unwrap();
    let mut s = SculptMesh::new(&cube, None, None);
    assert!(s.has_uvs());
    let before = (s.positions.clone(), s.triangles().to_vec());
    let place = Placement { point: Vec3::new(0.0, 0.0, 1.0), normal: Vec3::Z, size: 0.4, turn: 0.0, lift: 0.5 };
    let part = Part::builtin(PartShape::Cylinder).transformed(place.matrix(s.max_insert_size()).unwrap());
    let u = s.add_geometry(&part, &Symmetry::default()).unwrap();
    assert!(s.has_uvs(), "every triangle, old and new, has UVs");
    assert!(s.to_poly_mesh().unwrap().has_uvs());
    let after = (s.positions.clone(), s.triangles().to_vec());
    s.apply_undo(&u, false);
    assert_eq!((s.positions.clone(), s.triangles().to_vec()), before);
    assert!(s.has_uvs());
    s.apply_undo(&u, true);
    assert_eq!((s.positions.clone(), s.triangles().to_vec()), after);
    assert!(s.has_uvs());
}
