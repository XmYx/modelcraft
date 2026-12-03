use glam::{Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};

use super::brush::{Dab, Mask, Surface, SurfaceError, apply, dabs};
use super::flatten::{coverage, dilate, flatten, height_to_normal, to_rgba8};
use super::*;
use crate::primitives::Primitive;

const SIDE: u32 = 256;

fn cube() -> PolyMesh {
    Primitive::Cube { size: Vec3::splat(2.0), segments: 1 }.build().unwrap()
}

fn linear(x: f32) -> f32 {
    1.0 - x
}

/// The texel box (x0, y0, x1, y1) of the UV cell of the face whose centre is near `c`.
fn face_cell(m: &PolyMesh, c: Vec3) -> (u32, u32, u32, u32) {
    for f in 0..m.face_count() as u32 {
        let hs: Vec<u32> = m.face_half_edges(f).collect();
        let centre = hs.iter().map(|h| m.position(m.origin(*h))).sum::<Vec3>() / hs.len() as f32;
        if centre.distance(c) < 1e-3 {
            let uv: Vec<Vec2> = hs.iter().map(|h| m.uv(*h)).collect();
            let lo = uv.iter().fold(Vec2::splat(9.0), |a, b| a.min(*b));
            let hi = uv.iter().fold(Vec2::splat(-9.0), |a, b| a.max(*b));
            let s = SIDE as f32;
            return ((lo.x * s) as u32, ((1.0 - hi.y) * s) as u32, (hi.x * s) as u32, ((1.0 - lo.y) * s) as u32);
        }
    }
    panic!("no face at {c}");
}

fn inside(cell: (u32, u32, u32, u32), x: u32, y: u32, pad: u32) -> bool {
    x + pad >= cell.0 && x <= cell.2 + pad && y + pad >= cell.1 && y <= cell.3 + pad
}

fn painted(t: &Tiles) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for y in 0..t.side() {
        for x in 0..t.side() {
            if t.get(x, y)[3] > 0 {
                out.push((x, y));
            }
        }
    }
    out
}

fn stroke(m: &PolyMesh, points: &[Vec3], radius: f32) -> Tiles {
    let s = Surface::new(m, SIDE, radius).unwrap();
    let mut mask = Mask::new(SIDE);
    mask.add(&s, &dabs(points, &[], &[], radius, 1.0), &linear).unwrap();
    apply(&Tiles::new(SIDE), &mask, Channel::BaseColor, [1.0, 0.0, 0.0], false).unwrap()
}

#[test]
fn a_dab_paints_the_texels_around_it_in_its_faces_cell_and_nowhere_else() {
    let m = cube();
    let t = stroke(&m, &[Vec3::new(1.0, 0.0, 0.0)], 0.3);
    let cell = face_cell(&m, Vec3::new(1.0, 0.0, 0.0));
    let px = painted(&t);
    assert!(!px.is_empty());
    for (x, y) in &px {
        assert!(inside(cell, *x, *y, 0), "texel {x},{y} outside the +X face's cell {cell:?}");
    }
    // A disc of radius 0.3 on a face 2 units wide that spans a third of the texture across: about
    // pi (0.3 / 2 × 256 / 3)² texels.
    // The cell is a third of the texture wide and half of it high: texels per unit on each axis.
    let (across, down) = ((cell.2 - cell.0) as f32 / 2.0, (cell.3 - cell.1) as f32 / 2.0);
    let expected = std::f32::consts::PI * 0.3 * 0.3 * across * down;
    let n = px.len() as f32;
    assert!((n - expected).abs() < expected * 0.15, "{n} texels, about {expected} expected");
    // The centre is full red (sRGB 255), the rim fades.
    let cx = (cell.0 + cell.2) / 2;
    let cy = (cell.1 + cell.3) / 2;
    let centre = t.get(cx, cy);
    assert!(centre[0] == 255 && centre[1] == 0 && centre[3] > 240, "{centre:?}");
    // Untouched tiles are not even allocated.
    assert!(t.painted().count() < t.tile_count() / 4);
}

#[test]
fn a_dab_on_an_edge_paints_both_sides_of_the_uv_seam() {
    let m = cube();
    // The edge between +X and +Y.
    let t = stroke(&m, &[Vec3::new(1.0, 1.0, 0.0)], 0.3);
    let px = painted(&t);
    let x_cell = face_cell(&m, Vec3::new(1.0, 0.0, 0.0));
    let y_cell = face_cell(&m, Vec3::new(0.0, 1.0, 0.0));
    let on_x = px.iter().filter(|(x, y)| inside(x_cell, *x, *y, 0)).count();
    let on_y = px.iter().filter(|(x, y)| inside(y_cell, *x, *y, 0)).count();
    assert!(on_x > 50 && on_y > 50, "both faces painted: {on_x} and {on_y}");
    // Close to equal amounts on each side (a quarter disc each side of a straight edge).
    assert!((on_x as f32 / on_y as f32 - 1.0).abs() < 0.25, "{on_x} vs {on_y}");
    // Nothing else.
    let stray: Vec<_> = px.iter().filter(|(x, y)| !inside(x_cell, *x, *y, 1) && !inside(y_cell, *x, *y, 1)).collect();
    assert!(stray.is_empty(), "{x_cell:?} {y_cell:?} {stray:?}");
}

#[test]
fn a_stroke_dab_by_dab_ends_in_the_same_texels_as_all_at_once() {
    let m = cube();
    let points: Vec<Vec3> = (0..12).map(|i| Vec3::new(1.0, -0.6 + i as f32 * 0.1, 0.2 * (i as f32).sin())).collect();
    let s = Surface::new(&m, SIDE, 0.25).unwrap();
    let all = dabs(&points, &[], &[], 0.25, 0.7);
    let mut whole = Mask::new(SIDE);
    whole.add(&s, &all, &linear).unwrap();
    let mut parts = Mask::new(SIDE);
    for d in all.chunks(5) {
        parts.add(&s, d, &linear).unwrap();
    }
    let a = apply(&Tiles::new(SIDE), &whole, Channel::Roughness, [0.2, 0.0, 0.0], false).unwrap();
    let b = apply(&Tiles::new(SIDE), &parts, Channel::Roughness, [0.2, 0.0, 0.0], false).unwrap();
    assert_eq!(a, b);
    assert!(!a.is_empty());
}

#[test]
fn painting_twice_builds_up_and_erasing_takes_coverage_away() {
    let m = cube();
    let s = Surface::new(&m, SIDE, 0.4).unwrap();
    let mut mask = Mask::new(SIDE);
    mask.add(&s, &[Dab { center: Vec3::new(0.0, 0.0, 1.0), normal: Some(Vec3::Z), radius: 0.4, weight: 0.5 }], &|_| 1.0).unwrap();
    let once = apply(&Tiles::new(SIDE), &mask, Channel::BaseColor, [0.0, 0.0, 1.0], false).unwrap();
    let twice = apply(&once, &mask, Channel::BaseColor, [0.0, 0.0, 1.0], false).unwrap();
    let (x, y) = painted(&once)[0];
    assert!((once.get(x, y)[3] as i32 - 128).abs() <= 1);
    assert!((twice.get(x, y)[3] as i32 - 191).abs() <= 1, "{:?}", twice.get(x, y));
    let erased = apply(&twice, &mask, Channel::BaseColor, [0.0; 3], true).unwrap();
    assert!((erased.get(x, y)[3] as i32 - 96).abs() <= 1, "{:?}", erased.get(x, y));
    // The undo of a stroke only needs the tiles it changed.
    assert!(twice.changed_bytes(&once) > 0 && twice.changed_bytes(&once) <= once.painted().count() * TILE_BYTES);
    assert_eq!(once.changed_bytes(&once), 0);
}

#[test]
fn a_dab_does_not_paint_through_to_faces_turned_away() {
    let m = Primitive::Cube { size: Vec3::new(2.0, 2.0, 0.05), segments: 1 }.build().unwrap();
    let s = Surface::new(&m, SIDE, 0.5).unwrap();
    let mut mask = Mask::new(SIDE);
    // On the front of a thin slab, reaching through it.
    mask.add(&s, &[Dab { center: Vec3::new(0.0, 0.0, 0.025), normal: Some(Vec3::Z), radius: 0.5, weight: 1.0 }], &linear).unwrap();
    let t = apply(&Tiles::new(SIDE), &mask, Channel::BaseColor, [1.0; 3], false).unwrap();
    let back = face_cell(&m, Vec3::new(0.0, 0.0, -0.025));
    assert!(!painted(&t).is_empty());
    assert!(painted(&t).iter().all(|(x, y)| !inside(back, *x, *y, 0)), "the back face stays clean");
}

#[test]
fn blend_modes_follow_their_formulas() {
    assert_eq!(Blend::Normal.apply(0.3, 0.8), 0.8);
    assert!((Blend::Multiply.apply(0.5, 0.4) - 0.2).abs() < 1e-6);
    assert_eq!(Blend::Add.apply(0.7, 0.6), 1.0);
    assert!((Blend::Overlay.apply(0.25, 0.5) - 0.25).abs() < 1e-6);
    assert!((Blend::Overlay.apply(0.75, 0.5) - 0.75).abs() < 1e-6);
    assert!((Blend::Overlay.apply(0.75, 1.0) - 1.0).abs() < 1e-6);
}

#[test]
fn flatten_stacks_layers_with_opacity_blend_and_visibility() {
    let mut p = TexturePaint::new(16).unwrap();
    let a = p.add_layer(Channel::Roughness, None).unwrap();
    let b = p.add_layer(Channel::Roughness, Some("Top".into())).unwrap();
    assert_eq!(p.layer(Channel::Roughness, b).unwrap().name, "Top");
    // Nothing painted: nothing to show, the material's number stays.
    assert!(flatten(&p, Channel::Roughness, [0.5; 3], 16).is_none());
    p.layer_mut(Channel::Roughness, a).unwrap().texels.fill([204, 204, 204, 255]); // 0.8
    let flat = flatten(&p, Channel::Roughness, [0.5; 3], 16).unwrap();
    assert!((flat[0][0] - 0.8).abs() < 1e-6);
    {
        let top = p.layer_mut(Channel::Roughness, b).unwrap();
        top.texels.fill([128, 128, 128, 255]); // 0.502
        top.blend = Blend::Multiply;
        top.opacity = 0.5;
    }
    let v = flatten(&p, Channel::Roughness, [0.5; 3], 16).unwrap()[5][0];
    let expected = 0.8 + (0.8 * (128.0 / 255.0) - 0.8) * 0.5;
    assert!((v - expected).abs() < 1e-5, "{v} vs {expected}");
    p.layer_mut(Channel::Roughness, b).unwrap().visible = false;
    assert!((flatten(&p, Channel::Roughness, [0.5; 3], 16).unwrap()[5][0] - 0.8).abs() < 1e-6);
    // A smaller output takes the nearest texels.
    assert_eq!(flatten(&p, Channel::Roughness, [0.5; 3], 4).unwrap().len(), 16);
    // Colour layers are sRGB: a mid-grey byte is linear 0.214.
    let c = p.add_layer(Channel::BaseColor, None).unwrap();
    p.layer_mut(Channel::BaseColor, c).unwrap().texels.fill([128, 128, 128, 255]);
    let g = flatten(&p, Channel::BaseColor, [1.0; 3], 16).unwrap()[0];
    assert!((g[0] - 0.2158).abs() < 1e-3, "{g:?}");
    assert_eq!(to_rgba8(&[g], true)[0], 128);
}

#[test]
fn srgb_codes_round_trip_exactly() {
    for b in 0..=255u8 {
        assert_eq!(linear_to_srgb(srgb_to_linear(b)), b);
    }
    assert_eq!(linear_to_srgb(f32::NAN), 0);
    assert_eq!(linear_to_srgb(7.0), 255);
}

#[test]
fn flat_height_makes_a_flat_normal_and_a_ramp_tilts_it() {
    let flat = vec![[0.5f32; 3]; 64];
    for n in height_to_normal(&flat, 8, 4.0) {
        assert!((n[0] - 0.5).abs() < 1e-6 && (n[1] - 0.5).abs() < 1e-6 && (n[2] - 1.0).abs() < 1e-6);
    }
    // Height rising to the right (+u) tilts the normal towards −u.
    let ramp: Vec<[f32; 3]> = (0..64).map(|i| [(i % 8) as f32 / 8.0; 3]).collect();
    let n = height_to_normal(&ramp, 8, 4.0);
    assert!(n[8 * 3 + 3][0] < 0.5, "{:?}", n[8 * 3 + 3]);
}

#[test]
fn dilation_spreads_island_values_into_the_gutter() {
    let m = cube();
    let s = Surface::new(&m, SIDE, 1.0).unwrap();
    let cov = coverage(&s).unwrap();
    let covered = cov.iter().filter(|c| **c).count();
    // The cube's six cells fill the whole texture.
    assert!(covered as f32 > (SIDE * SIDE) as f32 * 0.98, "{covered}");
    let mut v = vec![[0.0f32; 3]; 16];
    let mut c = vec![false; 16];
    v[5] = [1.0, 0.5, 0.25];
    c[5] = true;
    dilate(&mut v, &c, 4, 1);
    assert_eq!(v[4], [1.0, 0.5, 0.25]);
    assert_eq!(v[6], [1.0, 0.5, 0.25]);
    assert_eq!(v[0], [0.0; 3], "one pass reaches one texel");
}

#[test]
fn hostile_input_is_refused_not_crashed_on() {
    // No UVs.
    let plain = PolyMesh::build(vec![Vec3::ZERO, Vec3::X, Vec3::Y], vec![Polygon::new(vec![0, 1, 2])]).unwrap().0;
    assert!(matches!(Surface::new(&plain, 64, 1.0), Err(SurfaceError::NoUvs)));
    // Sizes.
    assert!(TexturePaint::new(100_000).is_none());
    assert!(TexturePaint::new(0).is_none());
    assert_eq!(Tiles::new(u32::MAX).side(), MAX_SIDE);
    // NaN dabs and radii.
    let m = cube();
    let s = Surface::new(&m, 64, 1.0).unwrap();
    let mut mask = Mask::new(64);
    assert!(mask.add(&s, &[Dab { center: Vec3::NAN, normal: None, radius: 1.0, weight: 1.0 }], &linear).is_err());
    assert!(mask.add(&s, &[Dab { center: Vec3::ZERO, normal: None, radius: f32::INFINITY, weight: 1.0 }], &linear).is_err());
    assert!(mask.add(&s, &[Dab { center: Vec3::X, normal: Some(Vec3::NAN), radius: 0.2, weight: f32::NAN }], &linear).is_err());
    // A falloff that misbehaves cannot write NaN.
    mask.add(&s, &[Dab { center: Vec3::X, normal: None, radius: 0.5, weight: 1.0 }], &|_| f32::NAN).unwrap();
    assert!(mask.is_empty());
    // A mask of another size.
    let mut other = Mask::new(32);
    assert!(other.add(&s, &[], &linear).is_err());
    assert!(apply(&Tiles::new(32), &Mask::new(64), Channel::BaseColor, [1.0; 3], false).is_err());
    // A huge radius on a huge texture is bounded work, not a hang.
    let big = Surface::new(&m, MAX_SIDE, 10.0).unwrap();
    let mut huge = Mask::new(MAX_SIDE);
    let many: Vec<Dab> = (0..50).map(|i| Dab { center: Vec3::new(1.0, 0.0, i as f32 * 1e-3), normal: None, radius: 10.0, weight: 1.0 }).collect();
    assert!(huge.add(&big, &many, &linear).is_err());
    // Bad tiles from a file.
    let mut t = Tiles::new(64);
    assert!(!t.set_tile(0, vec![1; 10]));
    assert!(!t.set_tile(99, vec![1; TILE_BYTES]));
    assert!(t.set_tile(0, vec![0; TILE_BYTES]) && t.is_empty(), "a transparent tile stays unallocated");
    // Repair of file values.
    let mut p = TexturePaint::new(64).unwrap();
    p.add_layer(Channel::Height, None).unwrap();
    p.add_layer(Channel::Height, None).unwrap();
    p.size = 1 << 30;
    p.bump = f32::NAN;
    if let Some(l) = p.layers_mut(Channel::Height) {
        l[1].id = l[0].id;
        l[0].opacity = f32::INFINITY;
    }
    let r = p.repaired();
    assert_eq!(r.size, MAX_SIDE);
    assert_eq!(r.layers(Channel::Height).len(), 1);
    assert_eq!(r.layers(Channel::Height)[0].texels.side(), MAX_SIDE);
    assert!(r.bump == 1.0 && r.layers(Channel::Height)[0].opacity == 1.0);
}

#[test]
fn layers_are_capped_per_channel() {
    let mut p = TexturePaint::new(16).unwrap();
    for _ in 0..MAX_LAYERS {
        p.add_layer(Channel::Metallic, None).unwrap();
    }
    assert!(p.add_layer(Channel::Metallic, None).is_err());
    assert!(p.add_layer(Channel::Emission, None).is_ok());
    assert_eq!(p.channels.iter().map(|c| c.channel).collect::<Vec<_>>(), vec![Channel::Metallic, Channel::Emission]);
}
