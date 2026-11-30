//! Rotate, Elastic Move and Scrape, and radial symmetry.

use glam::{Mat3, Vec3};
use modelcraft_ops::primitives::Primitive;

use crate::brush::{MAX_RADIAL, Symmetry};
use crate::{BrushKind, BrushSettings, Dab, SculptMesh, Stroke, StrokeUndo};

fn ball(seg: u32) -> SculptMesh {
    SculptMesh::new(&Primitive::RoundCube { radius: 1.0, segments: seg }.build().unwrap(), None, None)
}

fn volume(s: &SculptMesh) -> f32 {
    s.triangles().iter().map(|t| s.positions[t[0] as usize].dot(s.positions[t[1] as usize].cross(s.positions[t[2] as usize])) / 6.0).sum()
}

/// A stroke of `steps` dabs from `at`; with `travel` the centre goes along with `delta`.
fn stroke(s: &mut SculptMesh, b: BrushSettings, at: Vec3, view: Vec3, delta: Vec3, steps: usize, travel: bool) -> (StrokeUndo, Stroke) {
    s.begin_stroke(b);
    let mut c = at;
    for _ in 0..steps {
        if travel {
            c += delta;
        }
        s.dab(Dab { center: c, view_dir: view, pressure: 1.0, grab_delta: delta, scale: 1.0 });
    }
    s.end_stroke().unwrap()
}

fn from_axis(p: Vec3) -> f32 {
    Vec3::new(p.x, 0.0, p.z).length()
}

#[test]
fn rotate_turns_what_it_caught_around_the_view_direction() {
    let mut s = ball(24);
    let before = s.positions.clone();
    let v0 = volume(&s);
    // Looking down at the top; the pointer moves sideways (for this view, sideways is Z).
    let (view, delta) = (-Vec3::Y, Vec3::new(0.0, 0.0, 0.05));
    let (u, recorded) = stroke(&mut s, BrushSettings::new(BrushKind::Rotate, 0.6), Vec3::Y, view, delta, 8, false);
    let after = s.positions.clone();
    assert!(u.indices.len() > 10);
    for v in &u.indices {
        let (p, q) = (before[*v as usize], after[*v as usize]);
        // A turn around the axis through the brush centre: height and distance to the axis stay.
        assert!((p.y - q.y).abs() < 1e-5, "height changed");
        assert!((from_axis(p) - from_axis(q)).abs() < 1e-4, "distance to the axis changed");
    }
    assert!((volume(&s) - v0).abs() < 1e-3, "a turn in place keeps the volume");
    // Replay gives the same surface; undo puts it back.
    let mut again = ball(24);
    again.replay(&recorded);
    assert_eq!(again.positions, after);
    s.apply_undo(&u, false);
    assert_eq!(s.positions, before);
    // Inverting turns the other way.
    let mut inv = BrushSettings::new(BrushKind::Rotate, 0.6);
    inv.invert = true;
    let mut t = ball(24);
    stroke(&mut t, inv, Vec3::Y, view, delta, 8, false);
    let v = u.indices.iter().copied().find(|v| from_axis(before[*v as usize]) > 0.2).unwrap() as usize;
    let cross = |a: Vec3, b: Vec3| a.x * b.z - a.z * b.x;
    assert!(cross(before[v], after[v]) * cross(before[v], t.positions[v]) < 0.0);
}

#[test]
fn elastic_move_carries_the_centre_fades_with_distance_and_keeps_the_volume() {
    let mut s = ball(32);
    let before = s.positions.clone();
    let v0 = volume(&s);
    // Slide the surface sideways at the top: five steps of 0.02.
    let delta = Vec3::new(0.02, 0.0, 0.0);
    let (u, recorded) = stroke(&mut s, BrushSettings::new(BrushKind::ElasticMove, 0.25), Vec3::Y, -Vec3::Y, delta, 5, true);
    let top = (0..before.len()).min_by(|a, b| before[*a].distance(Vec3::Y).total_cmp(&before[*b].distance(Vec3::Y))).unwrap();
    let moved = s.positions[top] - before[top];
    assert!(moved.x > 0.06 && moved.x <= 0.1001, "the centre goes with the pointer: {moved}");
    // Nothing beyond three radii of the path moves, and the pull falls off on the way there.
    let far: Vec<usize> = (0..before.len()).filter(|i| before[*i].distance(Vec3::Y) > 0.25 * 3.0 + 0.1 + 1e-3).collect();
    assert!(!far.is_empty() && far.iter().all(|i| s.positions[*i] == before[*i]));
    let mid = (0..before.len()).find(|i| (before[*i].distance(Vec3::Y) - 0.4).abs() < 0.03).unwrap();
    let m = (s.positions[mid] - before[mid]).length();
    assert!(m > 0.0 && m < moved.length() * 0.7, "{m} against {}", moved.length());
    // Rubber, not clay: the volume stays.
    let dv = (volume(&s) - v0).abs() / v0;
    assert!(dv < 0.002, "{dv}");
    let mut again = ball(32);
    again.replay(&recorded);
    assert_eq!(again.positions, s.positions);
    s.apply_undo(&u, false);
    assert_eq!(s.positions, before);
    // The mask holds a vertex still.
    s.mask_edit(|i, _, _| if i as usize == top { 1.0 } else { 0.0 });
    stroke(&mut s, BrushSettings::new(BrushKind::ElasticMove, 0.25), Vec3::Y, -Vec3::Y, delta, 3, true);
    assert_eq!(s.positions[top], before[top]);
}

#[test]
fn scrape_lowers_what_stands_proud_and_never_raises() {
    let mut s = ball(32);
    // Raise a bump at the top first.
    let mut build = BrushSettings::new(BrushKind::Draw, 0.2);
    build.strength = 1.0;
    stroke(&mut s, build, Vec3::Y, -Vec3::Y, Vec3::ZERO, 12, false);
    let height = |s: &SculptMesh| s.positions.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    let bumped = s.positions.clone();
    let h0 = height(&s);
    assert!(h0 > 1.05, "{h0}");
    // Each pass starts where the pointer now touches the surface and planes a little deeper.
    let mut touched = Vec::new();
    for _ in 0..4 {
        let at = Vec3::new(0.0, height(&s), 0.0);
        let (u, _) = stroke(&mut s, BrushSettings::new(BrushKind::Scrape, 0.35), at, -Vec3::Y, Vec3::ZERO, 6, false);
        touched.extend(u.indices);
    }
    assert!(height(&s) < h0 - 0.04, "{} from {h0}", height(&s));
    for v in &touched {
        assert!(s.positions[*v as usize].y <= bumped[*v as usize].y + 1e-5, "scrape raised a point");
    }
    // Inverted it fills a hollow instead and never lowers.
    let mut t = ball(32);
    let mut hollow = BrushSettings::new(BrushKind::Draw, 0.2);
    hollow.invert = true;
    hollow.strength = 1.0;
    stroke(&mut t, hollow, Vec3::Y, -Vec3::Y, Vec3::ZERO, 12, false);
    let dented = t.positions.clone();
    let low = t.positions.iter().filter(|p| p.y > 0.0 && from_axis(**p) < 0.05).map(|p| p.y).fold(f32::MAX, f32::min);
    let mut fill = BrushSettings::new(BrushKind::Scrape, 0.35);
    fill.invert = true;
    let (u, _) = stroke(&mut t, fill, Vec3::new(0.0, low, 0.0), -Vec3::Y, Vec3::ZERO, 20, false);
    assert!(!u.indices.is_empty());
    for v in &u.indices {
        assert!(t.positions[*v as usize].y >= dented[*v as usize].y - 1e-5, "the fill lowered a point");
    }
}

#[test]
fn radial_symmetry_repeats_a_dab_around_the_axis() {
    let sym = Symmetry { radial: 6, ..Symmetry::default() };
    let passes = sym.passes();
    assert_eq!(passes.len(), 6);
    assert_eq!(passes[0], Mat3::IDENTITY);
    let p = Vec3::new(1.0, 0.3, 0.0);
    for (k, m) in passes.iter().enumerate() {
        let q = *m * p;
        assert!((q.y - 0.3).abs() < 1e-6 && (q.length() - p.length()).abs() < 1e-6);
        // Turned by k sixths of a circle from the first.
        let cos = Vec3::new(q.x, 0.0, q.z).normalize().dot(Vec3::X);
        assert!((cos - (k as f32 * std::f32::consts::TAU / 6.0).cos()).abs() < 1e-5, "copy {k}");
    }
    // With a mirror too: every combination. The count is capped, and one copy is no copy.
    assert_eq!(Symmetry { x: true, radial: 5, ..Symmetry::default() }.passes().len(), 10);
    assert_eq!(Symmetry { radial: 255, ..Symmetry::default() }.passes().len(), MAX_RADIAL as usize);
    assert_eq!(Symmetry { radial: 1, ..Symmetry::default() }.passes().len(), 1);
    assert_eq!(Symmetry::default().passes(), vec![Mat3::IDENTITY]);
    let z = Symmetry { radial: 4, radial_axis: 2, ..Symmetry::default() }.passes();
    assert!((z[1] * Vec3::Z).distance(Vec3::Z) < 1e-6);
    let unknown = Symmetry { radial: 4, radial_axis: 9, ..Symmetry::default() }.passes();
    assert!((unknown[1] * Vec3::Y).distance(Vec3::Y) < 1e-6, "an unknown axis is Y");
    // A stroke: six bumps around the equator, each as high as a single one.
    let dab = |s: &mut SculptMesh, sym: Symmetry| {
        let mut b = BrushSettings::new(BrushKind::Draw, 0.2);
        b.symmetry = sym;
        b.strength = 1.0;
        stroke(s, b, Vec3::X, -Vec3::X, Vec3::ZERO, 6, false).0
    };
    let (mut one, mut six) = (ball(24), ball(24));
    let (a, b) = (dab(&mut one, Symmetry::default()), dab(&mut six, sym));
    assert!(b.indices.len() > a.indices.len() * 5, "{} against {}", b.indices.len(), a.indices.len());
    let peak = |s: &SculptMesh, dir: Vec3| s.positions.iter().filter(|p| p.normalize().dot(dir) > 0.995).map(|p| p.length()).fold(0.0f32, f32::max);
    let want = peak(&one, Vec3::X);
    assert!(want > 1.02, "{want}");
    for k in 0..6 {
        let angle = k as f32 * std::f32::consts::TAU / 6.0;
        assert!((peak(&six, Vec3::new(angle.cos(), 0.0, angle.sin())) - want).abs() < 0.01, "bump {k}");
    }
    // Old strokes without the new fields read as before, and plain symmetry writes none of them.
    let old: Symmetry = serde_json::from_str(r#"{"x":true,"y":false,"z":false}"#).unwrap();
    assert_eq!(old, Symmetry { x: true, ..Symmetry::default() });
    assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"x":true,"y":false,"z":false}"#);
}

// ---------------------------------------------------------------- curve strokes

#[test]
fn a_curve_stroke_draws_first_and_dabs_evenly_along_the_smoothed_line_on_finish() {
    use crate::stroke::{DabMaker, MAX_CURVE_POINTS, StrokeMode};
    let mut b = BrushSettings::new(BrushKind::Draw, 0.1);
    b.stroke = StrokeMode::Curve;
    b.spacing = 0.2;
    let mut m = DabMaker::new(&b);
    // A quarter circle of radius 1 drawn with 40 shaky samples: nothing dabs while drawing.
    for i in 0..=40 {
        let a = i as f32 / 40.0 * std::f32::consts::FRAC_PI_2;
        let wobble = if i % 2 == 0 { 0.003 } else { -0.003 };
        let out = m.push(Vec3::new(a.cos() * (1.0 + wobble), a.sin() * (1.0 + wobble), 0.0), -Vec3::Z, 0.5 + i as f32 / 80.0);
        assert!(out.dabs.is_empty() && !out.rewind);
    }
    assert_eq!(m.curve_points().count(), 41);
    let dabs = m.finish().dabs;
    // Arc length π/2 at 0.02 steps: about 79 dabs, evenly spaced, on the arc.
    let n = dabs.len();
    assert!((75..=82).contains(&n), "{n}");
    for w in dabs.windows(2) {
        let d = w[0].center.distance(w[1].center);
        assert!((d - 0.02).abs() < 0.004, "step {d}");
    }
    for d in &dabs {
        assert!((d.center.length() - 1.0).abs() < 0.01, "off the arc: {}", d.center);
        assert!(d.pressure >= 0.5 && d.pressure <= 1.0);
    }
    assert!(dabs.last().unwrap().pressure > dabs[0].pressure, "pressure follows the drawing");
    assert!(m.finish().dabs.is_empty(), "finishing twice adds nothing");
    // A click is one dab; hostile samples are ignored; the point count is capped.
    let mut click = DabMaker::new(&b);
    click.push(Vec3::X, -Vec3::Z, 1.0);
    click.push(Vec3::splat(f32::NAN), -Vec3::Z, 1.0);
    assert_eq!(click.finish().dabs.len(), 1);
    let mut long = DabMaker::new(&b);
    for i in 0..(MAX_CURVE_POINTS + 100) {
        long.push(Vec3::new(i as f32, 0.0, 0.0), -Vec3::Z, 1.0);
    }
    assert_eq!(long.curve_points().count(), MAX_CURVE_POINTS);
    assert!(long.finish().dabs.len() <= crate::stroke::MAX_CURVE_DABS);
    // Other modes have nothing to add when they finish.
    let mut spaced = DabMaker::new(&BrushSettings::new(BrushKind::Draw, 0.1));
    spaced.push(Vec3::X, -Vec3::Z, 1.0);
    assert!(spaced.finish().dabs.is_empty());
}

// ---------------------------------------------------------------- imported stamp pictures

use crate::alpha::{MAX_PICTURE_SIDE, StampPicture};
use crate::{Falloff, Stamp};

#[test]
fn a_picture_fits_its_image_keeps_proportions_and_has_a_stable_id() {
    // A white 40 × 20 image: the middle half of the square rows is white, the rest black.
    let p = StampPicture::from_gray("wide", 40, 20, &[1.0; 800], 16).unwrap();
    assert_eq!((p.side, p.pixels.len()), (16, 256));
    let row = |y: usize| p.pixels[y * 16 + 8];
    assert_eq!(row(0), 0);
    assert_eq!(row(15), 0);
    assert_eq!(row(8), 255);
    assert_eq!(p.pixels.iter().filter(|v| **v == 255).count(), 16 * 8);
    // A small image is spread out, not left with holes.
    let tiny = StampPicture::from_gray("tiny", 2, 2, &[1.0, 0.0, 0.0, 1.0], 16).unwrap();
    assert_eq!(tiny.pixels[0], 255);
    assert_eq!(tiny.pixels[15], 0);
    assert_eq!(tiny.pixels[255], 255);
    // Same values, same id; the name does not count; other values, other id.
    let again = StampPicture::from_gray("other name", 40, 20, &[1.0; 800], 16).unwrap();
    assert_eq!(again.id, p.id);
    assert_ne!(StampPicture::from_gray("x", 40, 20, &[0.5; 800], 16).unwrap().id, p.id);
    // Hostile input.
    assert!(StampPicture::from_gray("x", 0, 5, &[], 16).is_err());
    assert!(StampPicture::from_gray("x", 4, 4, &[1.0; 3], 16).is_err());
    let nan = StampPicture::from_gray("x", 4, 4, &[f32::NAN; 16], 9999).unwrap();
    assert_eq!(nan.side, MAX_PICTURE_SIDE, "the side is clamped");
    assert!(nan.pixels.iter().all(|v| *v == 0));
    assert!(StampPicture::new("x", 3, vec![0; 9]).is_err());
    assert!(StampPicture::new("x", 8, vec![0; 63]).is_err());
    let long = StampPicture::new(&"n\u{7}".repeat(500), 8, vec![0; 64]).unwrap();
    assert_eq!(long.name.chars().count(), crate::alpha::MAX_PICTURE_NAME);
    assert!(!long.name.contains('\u{7}'));
}

#[test]
fn an_imported_picture_shapes_the_dab_and_replays_the_same() {
    // Left half white, right half black.
    let values: Vec<f32> = (0..64 * 64).map(|i| if i % 64 < 32 { 1.0 } else { 0.0 }).collect();
    let pic = StampPicture::from_gray("half", 64, 64, &values, 64).unwrap();
    let mut b = BrushSettings::new(BrushKind::Draw, 0.6);
    b.falloff = Falloff::Constant;
    b.stamp = Stamp::Picture { id: pic.id, turn: 0.0 };
    let mut s = ball(32);
    s.set_pictures(std::slice::from_ref(&pic));
    let before = s.positions.clone();
    let (_, recorded) = stroke(&mut s, b.clone(), Vec3::Z, -Vec3::Z, Vec3::ZERO, 3, false);
    let moved = |s: &SculptMesh, side: f32| s.positions.iter().zip(&before).filter(|(p, q)| p.distance(**q) > 1e-5 && q.x * side > 0.1).count();
    // Looking down −Z, one side of the brush moved and the other did not.
    let (a, c) = (moved(&s, 1.0), moved(&s, -1.0));
    assert!((a == 0) != (c == 0), "{a} vs {c}");
    // Replaying the recorded stroke on a fresh mesh with the same picture gives the same shape.
    let mut t = ball(32);
    t.set_pictures(std::slice::from_ref(&pic));
    t.replay(&recorded);
    assert_eq!(t.positions, s.positions);
    // Without the picture the stroke works as if it had no stamp: both sides move.
    let mut u = ball(32);
    u.replay(&recorded);
    assert!(moved(&u, 1.0) > 0 && moved(&u, -1.0) > 0);
}

#[test]
fn hostile_picture_lists_are_dropped_not_trusted() {
    // A side whose square overflows 32 bits panicked in debug builds before the area was taken
    // in 64 bits.
    let huge = StampPicture { id: 1, name: "huge".into(), side: 65_536, pixels: Vec::new() };
    let wrong = StampPicture { id: 2, name: "short".into(), side: 8, pixels: vec![0; 10] };
    let good = StampPicture::new("ok", 4, vec![255; 16]).unwrap();
    let forged = StampPicture { id: good.id.wrapping_add(1), ..good.clone() };
    let mut s = ball(8);
    s.set_pictures(&[huge.clone(), wrong.clone(), good.clone()]);
    assert!(s.pictures.get(1).is_none() && s.pictures.get(2).is_none());
    assert!(s.pictures.get(good.id).is_some());
    // Repairing a list read from a file: bad ones go, a forged id is replaced by the real one,
    // a repeat keeps the first, the count is capped.
    let fixed = crate::alpha::repaired(&[huge, wrong, forged, good.clone()]);
    assert_eq!(fixed, vec![good.clone()]);
    let many: Vec<StampPicture> = (0..200u32).map(|k| StampPicture::new("p", 4, k.to_le_bytes().repeat(4)).unwrap()).collect();
    assert_eq!(crate::alpha::repaired(&many).len(), crate::alpha::MAX_PICTURES);
    assert_eq!(crate::alpha::sample(&[], usize::MAX, 0.0, 0.0), 0.0, "a side whose square overflows samples as empty");
}

// ---------------------------------------------------------------- Restore and the morph target

#[test]
fn restore_brings_the_surface_back_to_the_morph_target_and_inverted_away() {
    let mut s = ball(24);
    let target = std::sync::Arc::new(s.positions.clone());
    // Sculpt a bump, then restore over it.
    stroke(&mut s, BrushSettings::new(BrushKind::Draw, 0.5), Vec3::Y, -Vec3::Y, Vec3::ZERO, 8, false);
    let far = |s: &SculptMesh| s.positions.iter().zip(target.iter()).map(|(a, b)| a.distance(*b)).fold(0.0f32, f32::max);
    let bumped = far(&s);
    assert!(bumped > 1e-3);
    // Without a target the brush changes nothing.
    let before = s.positions.clone();
    stroke(&mut s, BrushSettings::new(BrushKind::Restore, 0.6), Vec3::Y, -Vec3::Y, Vec3::ZERO, 4, false);
    assert_eq!(s.positions, before);
    // A target of the wrong length is not taken.
    s.set_morph(Some(std::sync::Arc::new(vec![Vec3::ZERO; 3])));
    assert!(!s.has_morph());
    s.set_morph(Some(target.clone()));
    assert!(s.has_morph());
    let mut b = BrushSettings::new(BrushKind::Restore, 0.6);
    b.strength = 1.0;
    stroke(&mut s, b.clone(), Vec3::Y, -Vec3::Y, Vec3::ZERO, 12, false);
    let restored = far(&s);
    assert!(restored < bumped * 0.2, "{restored} vs {bumped}");
    // Inverted, it pushes the difference further.
    stroke(&mut s, BrushSettings::new(BrushKind::Draw, 0.5), Vec3::Y, -Vec3::Y, Vec3::ZERO, 8, false);
    let again = far(&s);
    b.invert = true;
    stroke(&mut s, b, Vec3::Y, -Vec3::Y, Vec3::ZERO, 4, false);
    assert!(far(&s) > again);
    assert!(s.positions.iter().all(|p| p.is_finite()));
}

// ---------------------------------------------------------------- the Cloth brush

#[test]
fn cloth_folds_a_sheet_keeps_its_edges_pins_the_rim_and_replays() {
    let plane = Primitive::Plane { width: 2.0, depth: 2.0, segments: 40 }.build().unwrap();
    let mut s = SculptMesh::new(&plane, None, None);
    let before = s.positions.clone();
    let edge_len = |s: &SculptMesh| -> Vec<f32> {
        let mut out = Vec::new();
        for v in 0..s.vertex_count() as u32 {
            for w in s.neighbors(v) {
                if *w > v {
                    out.push(s.positions[v as usize].distance(s.positions[*w as usize]));
                }
            }
        }
        out
    };
    let rest = edge_len(&s);
    // Push along +X across the middle of the sheet.
    let (u, recorded) = stroke(&mut s, BrushSettings::new(BrushKind::Cloth, 0.3), Vec3::new(-0.3, 0.0, 0.0), -Vec3::Y, Vec3::new(0.02, 0.0, 0.0), 15, true);
    assert!(!u.is_empty());
    // The sheet left its plane: it folded.
    let rise = s.positions.iter().map(|p| p.y.abs()).fold(0.0f32, f32::max);
    assert!(rise > 0.01, "the pushed cloth rose into a fold: {rise}");
    // Edges kept their lengths far better than a plain push would.
    let worst = edge_len(&s).iter().zip(&rest).map(|(a, b)| (a - b).abs() / b).fold(0.0f32, f32::max);
    assert!(worst < 0.25, "edges stretched by {worst}");
    // Far from the stroke nothing moved.
    for (p, q) in s.positions.iter().zip(&before) {
        if q.x < -0.9 || q.x > 0.9 || q.z.abs() > 0.8 {
            assert!(p.distance(*q) < 1e-6, "{q} moved");
        }
    }
    // A replay gives the same bits; a fully masked sheet does not move.
    let mut t = SculptMesh::new(&plane, None, None);
    t.replay(&recorded);
    assert_eq!(t.positions, s.positions);
    let mut masked = SculptMesh::new(&plane, None, Some(&vec![1.0; plane.vertex_count()]));
    masked.replay(&recorded);
    assert_eq!(masked.positions, before);
    assert!(s.positions.iter().all(|p| p.is_finite()));
}
