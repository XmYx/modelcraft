use glam::Vec3;

use super::*;
use crate::primitives::Primitive;

fn plane(n: u32) -> PolyMesh {
    // A 4 × 4 plane in n × n quads, on y = 0, centred at the origin.
    Primitive::Plane { width: 4.0, depth: 4.0, segments: n }.build().unwrap()
}

fn cube() -> PolyMesh {
    Primitive::default_of("cube").unwrap().build().unwrap()
}

#[test]
fn a_stroke_paints_only_the_faces_under_it() {
    let m = plane(8);
    // Cells are 0.5 wide; a stamp at a cell centre with a small radius paints that cell only.
    let c = m.face_center(10);
    let out = stroke(&m, &[c], 0.1, 2).unwrap();
    assert_eq!(out.material(10), 2);
    assert_eq!((0..m.face_count() as u32).filter(|f| out.material(*f) != 0).count(), 1);
    // A wider stamp reaches the neighbours' centres (0.5 away) but not the diagonals (0.71).
    let out = stroke(&m, &[c], 0.6, 1).unwrap();
    let painted: Vec<u32> = (0..m.face_count() as u32).filter(|f| out.material(*f) == 1).collect();
    assert_eq!(painted.len(), 5, "{painted:?}");
    for f in &painted {
        assert!(m.face_center(*f).distance(c) < 0.6);
    }
    // The same stroke twice gives the same faces (replay).
    assert_eq!(stroke(&m, &[c], 0.6, 1).unwrap(), out);
    // A stamp off a face's centre still paints the face it lies on.
    let corner = m.face_center(10) + Vec3::new(0.2, 0.0, 0.2);
    let out = stroke(&m, &[corner], 0.05, 3).unwrap();
    assert_eq!(out.material(10), 3);
}

#[test]
fn fill_region_and_patch() {
    let m = cube();
    let one = fill(&m, &[0, 1], 1).unwrap();
    assert_eq!(slots(&one)[..2], [1, 1]);
    let all = fill(&one, &[], 4).unwrap();
    assert!(slots(&all).iter().all(|s| *s == 4));
    // The region of face 2 (slot 0) is the four faces still at slot 0.
    let r = region(&one, 2);
    assert_eq!(r.len(), 4);
    assert!(r.iter().all(|f| one.material(*f) == 0));
    // Back to slot 0 everywhere: no slots are kept at all.
    let none = fill(&all, &[], 0).unwrap();
    assert!(!none.has_materials());
    assert_eq!(patch_faces(&m, 0), (0..m.face_count() as u32).filter(|f| m.patch(*f) == m.patch(0)).collect::<Vec<_>>());
}

#[test]
fn removing_a_slot_moves_the_ones_above_down() {
    let m = cube();
    let painted = fill(&fill(&fill(&m, &[0], 1).unwrap(), &[1], 2).unwrap(), &[2], 3).unwrap();
    let out = remove_slot(&painted, 2).unwrap();
    assert_eq!(slots(&out)[..4], [1, 0, 2, 0]);
    assert!(remove_slot(&painted, 0).is_err());
}

#[test]
fn subdivision_keeps_slots_and_other_operations_carry_them() {
    let m = fill(&cube(), &[3], 2).unwrap();
    let s = crate::subdivide::catmull_clark(&m, 2).unwrap();
    // Each face becomes 16 faces at two levels: 16 of slot 2.
    assert_eq!(s.face_materials().iter().filter(|x| **x == 2).count(), 16);
    // An output without slots takes them from the nearest face before.
    let mut bare = s.clone();
    bare.clear_materials();
    let back = carry(&s, bare);
    assert_eq!(back.face_materials(), s.face_materials());
    // Triangulating keeps the slot of every face it splits.
    let t = crate::edit::triangulate(&m).unwrap();
    assert_eq!(t.face_materials().iter().filter(|x| **x == 2).count(), 2);
}

#[test]
fn hostile_input_is_refused_without_a_panic() {
    let m = cube();
    assert!(fill(&m, &[0], MAX_SLOT + 1).is_err());
    assert!(fill(&m, &[999], 1).is_err());
    assert!(stroke(&m, &[Vec3::ZERO], f32::NAN, 1).is_err());
    assert!(stroke(&m, &[Vec3::ZERO], -1.0, 1).is_err());
    assert!(stroke(&m, &[Vec3::ZERO], 1.0, u32::MAX).is_err());
    // Points that are not numbers are skipped.
    let out = stroke(&m, &[Vec3::NAN, Vec3::splat(f32::INFINITY)], 0.5, 1).unwrap();
    assert!(!out.has_materials());
    assert!(stroke(&m, &vec![Vec3::ZERO; MAX_STAMPS + 1], 0.5, 1).is_err());
    assert!(region(&m, 999).is_empty());
    assert!(patch_faces(&m, u32::MAX).is_empty());
    assert!(stroke(&PolyMesh::default(), &[Vec3::ZERO], 1.0, 1).is_ok());
}
