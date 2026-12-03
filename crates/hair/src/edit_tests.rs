use glam::Vec3;

use crate::{GuideEdit, Guides, HairError, LENGTH_FACTOR, Limits, SurfacePoint, edit_guides};

/// Three guides of five points, each a bent line rising from x = 0, 1, 2.
fn three() -> Guides {
    let mut points = Vec::new();
    for g in 0..3 {
        for k in 0..5 {
            let k = k as f32;
            points.push(Vec3::new(g as f32 + 0.1 * k * k, k * 0.5, 0.0));
        }
    }
    let roots = vec![SurfacePoint { tri: 0, bary: [1.0, 0.0, 0.0] }; 3];
    Guides::from_parts(roots, 5, points, &Limits::default()).unwrap()
}

#[test]
fn bending_moves_the_tip_by_the_offset_keeps_the_root_and_leaves_other_guides_alone() {
    let mut g = three();
    let before = g.clone();
    let n = edit_guides(&mut g, &[1, 1], &GuideEdit::Bend { offset: [0.0, 0.0, 2.0] }).unwrap();
    assert_eq!(n, 1, "a repeated number counts once");
    assert_eq!(g.strand(1)[0], before.strand(1)[0], "the root stays");
    assert!((g.strand(1)[4] - before.strand(1)[4] - Vec3::new(0.0, 0.0, 2.0)).length() < 1e-6);
    assert!((g.strand(1)[2].z - 1.0).abs() < 1e-6, "halfway along, half the offset");
    assert_eq!(g.strand(0), before.strand(0));
    assert_eq!(g.strand(2), before.strand(2));
}

#[test]
fn length_scales_about_the_root_and_straighten_keeps_the_length_on_one_line() {
    let mut g = three();
    let before = g.clone();
    edit_guides(&mut g, &[0, 2], &GuideEdit::Length { factor: 2.0 }).unwrap();
    assert!((g.strand_length(0) - 2.0 * before.strand_length(0)).abs() < 1e-4);
    assert_eq!(g.strand(0)[0], before.strand(0)[0]);
    assert_eq!(g.strand(1), before.strand(1));
    let len = g.strand_length(2);
    edit_guides(&mut g, &[2], &GuideEdit::Straighten).unwrap();
    assert!((g.strand_length(2) - len).abs() < 1e-4, "straightening keeps the length");
    let s = g.strand(2);
    let dir = (s[4] - s[0]).normalize();
    for p in s {
        assert!((*p - s[0]).cross(dir).length() < 1e-4, "every point on the root-to-tip line");
    }
}

#[test]
fn bad_numbers_and_values_are_errors_and_change_nothing() {
    let mut g = three();
    let before = g.clone();
    assert!(matches!(edit_guides(&mut g, &[0, 3], &GuideEdit::Straighten), Err(HairError::OutOfRange { .. })));
    assert!(edit_guides(&mut g, &[0], &GuideEdit::Length { factor: f32::NAN }).is_err());
    assert!(edit_guides(&mut g, &[0], &GuideEdit::Length { factor: LENGTH_FACTOR.1 * 2.0 }).is_err());
    assert!(edit_guides(&mut g, &[0], &GuideEdit::Bend { offset: [f32::INFINITY, 0.0, 0.0] }).is_err());
    assert!(edit_guides(&mut g, &[0], &GuideEdit::Bend { offset: [2.0e6, 0.0, 0.0] }).is_err());
    assert_eq!(g, before);
    // Nothing chosen: nothing changes, and that is not an error.
    assert_eq!(edit_guides(&mut g, &[], &GuideEdit::Straighten).unwrap(), 0);
    assert_eq!(g, before);
}

#[test]
fn a_strand_folded_onto_its_root_straightens_along_its_first_segment() {
    let points = vec![Vec3::ZERO, Vec3::X, Vec3::ZERO];
    let mut g = Guides::from_parts(vec![SurfacePoint { tri: 0, bary: [1.0, 0.0, 0.0] }], 3, points, &Limits::default()).unwrap();
    edit_guides(&mut g, &[0], &GuideEdit::Straighten).unwrap();
    assert!((g.strand(0)[2] - Vec3::new(2.0, 0.0, 0.0)).length() < 1e-6, "{:?}", g.strand(0));
}
