//! Projection painting: a checker seen from above lands on a plane's texels where the camera
//! puts it, faces turned away and hidden points are left alone, stencils mask the brush, a
//! stroke's mask limits it, and hostile projections are refused.

use std::sync::Arc;

use glam::{Vec2, Vec3};
use modelcraft_mesh::{PolyMesh, Polygon};

use super::brush::{Mask, Surface, dabs};
use super::project::*;
use super::*;
use crate::primitives::Primitive;

const SIDE: u32 = 64;
const VIEW: f32 = 400.0;

/// The default plane: 4 × 4 at y = 0, facing up, its UVs u = (x + 2) / 4, v = (z + 2) / 4.
fn plane() -> PolyMesh {
    Primitive::Plane { width: 4.0, depth: 4.0, segments: 4 }.build().unwrap()
}

/// Looking straight down (screen right is +x, screen up is −z), 4 units across the view, so a
/// point lands at viewport ((x + 2) × 100, (z + 2) × 100).
fn from_above() -> [f32; 16] {
    let view = glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, 5.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);
    (glam::camera::rh::proj::directx::orthographic(-2.0, 2.0, -2.0, 2.0, 0.1, 10.0) * view).to_cols_array()
}

fn from_below() -> [f32; 16] {
    let view = glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, -5.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);
    (glam::camera::rh::proj::directx::orthographic(-2.0, 2.0, -2.0, 2.0, 0.1, 10.0) * view).to_cols_array()
}

/// 16 × 16 pixels in squares of 4: white where the square's column plus row is even.
fn checker() -> PaintImage {
    let mut px = Vec::new();
    for y in 0..16u32 {
        for x in 0..16u32 {
            px.extend(if (x / 4 + y / 4).is_multiple_of(2) { [255u8, 255, 255, 255] } else { [0, 0, 0, 255] });
        }
    }
    PaintImage::new("checker", 16, 16, Arc::new(px)).unwrap()
}

fn white(w: u32, h: u32) -> PaintImage {
    PaintImage::new("white", w, h, Arc::new(vec![255; (w * h * 4) as usize])).unwrap()
}

/// The checker over the whole view: 25 viewport units per pixel, so each square is one unit of
/// the plane.
fn projection(image: &PaintImage, clip: [f32; 16], mode: ProjectMode) -> Projection {
    Projection { image: image.id, clip, viewport: [VIEW, VIEW], overlay: Overlay { center: [200.0, 200.0], scale: 25.0, rotation: 0.0 }, mode, occlude: false }
}

fn project(mesh: &PolyMesh, image: &PaintImage, p: &Projection, value: [f32; 3]) -> Result<Tiles, crate::OpError> {
    let surface = Surface::new(mesh, SIDE, 1.0).unwrap();
    Projector::new(image, p, &surface, Channel::BaseColor, value)?.paint(&surface, &Tiles::new(SIDE), 1.0, None)
}

/// The texel in the middle of the plane's unit square (column `i`, row `j` of the checker).
fn texel_of_square(i: u32, j: u32) -> (u32, u32) {
    // x + 2 = (tx + 0.5) / 16 and z + 2 = 4 − (ty + 0.5) / 16.
    (16 * i + 8, 16 * (3 - j) + 8)
}

#[test]
fn a_checker_seen_from_above_lands_on_the_plane_where_the_camera_puts_it() {
    let image = checker();
    let out = project(&plane(), &image, &projection(&image, from_above(), ProjectMode::Image), [1.0; 3]).unwrap();
    for i in 0..4 {
        for j in 0..4 {
            let (x, y) = texel_of_square(i, j);
            let px = out.get(x, y);
            assert_eq!(px[3], 255, "square {i},{j} is covered");
            if (i + j).is_multiple_of(2) {
                assert!(px[0] > 250 && px[1] > 250 && px[2] > 250, "square {i},{j} is white: {px:?}");
            } else {
                assert_eq!(&px[..3], &[0, 0, 0], "square {i},{j} is black");
            }
        }
    }
}

#[test]
fn a_turned_image_turns_on_the_surface() {
    // A picture white on its left half, black on its right, turned a quarter clockwise: the
    // white half is then at the top of the view (−z), the plane's far half.
    let mut px = Vec::new();
    for _y in 0..16u32 {
        for x in 0..16u32 {
            px.extend(if x < 8 { [255u8, 255, 255, 255] } else { [0, 0, 0, 255] });
        }
    }
    let image = PaintImage::new("halves", 16, 16, Arc::new(px)).unwrap();
    let mut p = projection(&image, from_above(), ProjectMode::Image);
    p.overlay.rotation = 90.0;
    let out = project(&plane(), &image, &p, [1.0; 3]).unwrap();
    // z = −1.5 (top of the view) is v = 0.125, texel row (1 − v) × 64 = 56; z = +1.5 is row 8.
    assert!(out.get(32, 56)[0] > 250, "top of the view is white: {:?}", out.get(32, 56));
    assert_eq!(out.get(32, 8)[0], 0, "bottom of the view is black");
    // The overlay's corners follow the same turn.
    let c = p.overlay.corners(16, 16);
    assert!((c[0][0] - 400.0).abs() < 1e-3 && (c[0][1]).abs() < 1e-3, "top-left corner goes to the top-right: {c:?}");
    let back = p.overlay.to_image(16, 16, p.overlay.to_view(16, 16, [3.0, 5.0]));
    assert!((back[0] - 3.0).abs() < 1e-3 && (back[1] - 5.0).abs() < 1e-3);
}

#[test]
fn faces_turned_away_and_points_outside_the_image_are_left_alone() {
    let image = checker();
    let out = project(&plane(), &image, &projection(&image, from_below(), ProjectMode::Image), [1.0; 3]).unwrap();
    assert!(out.is_empty(), "the plane faces away from a camera below it");
    // A small image in the corner of the view reaches only that corner of the plane.
    let mut p = projection(&image, from_above(), ProjectMode::Image);
    p.overlay = Overlay { center: [50.0, 50.0], scale: 100.0 / 16.0, rotation: 0.0 };
    let out = project(&plane(), &image, &p, [1.0; 3]).unwrap();
    assert_eq!(out.get(8, 56)[3], 255, "x = −1.5, z = −1.5 is under the image");
    assert_eq!(out.get(40, 24)[3], 0, "the middle of the plane is not");
}

#[test]
fn stencils_paint_the_brush_value_where_the_image_is_light_or_dark() {
    let image = checker();
    let red = [1.0, 0.0, 0.0];
    let out = project(&plane(), &image, &projection(&image, from_above(), ProjectMode::Stencil), red).unwrap();
    // Light squares: lum = 1 (alpha 255); dark ones: lum = 0.
    let (wx, wy) = texel_of_square(0, 0);
    let (bx, by) = texel_of_square(1, 0);
    assert_eq!(out.get(wx, wy), [255, 0, 0, 255], "light squares take the brush colour");
    assert_eq!(out.get(bx, by), [0; 4], "dark squares are masked");
    let out = project(&plane(), &image, &projection(&image, from_above(), ProjectMode::InvertedStencil), red).unwrap();
    assert_eq!(out.get(wx, wy), [0; 4], "inverted: light squares are masked");
    assert_eq!(out.get(bx, by), [255, 0, 0, 255]);
}

#[test]
fn points_hidden_behind_the_surface_are_skipped_when_asked() {
    // Two quads facing up, one above the other: the lower one lays out on the left half of the
    // texture, the upper one on the right half.
    let quad = |y: f32, u0: f32| {
        let pos = vec![Vec3::new(-1.0, y, -1.0), Vec3::new(-1.0, y, 1.0), Vec3::new(1.0, y, 1.0), Vec3::new(1.0, y, -1.0)];
        let uv = vec![Vec2::new(u0, 0.0), Vec2::new(u0, 1.0), Vec2::new(u0 + 0.5, 1.0), Vec2::new(u0 + 0.5, 0.0)];
        (pos, uv)
    };
    let (mut pos, uv_low) = quad(0.0, 0.0);
    let (high, uv_high) = quad(1.0, 0.5);
    pos.extend(high);
    let polys = vec![Polygon::with_uvs(vec![0, 1, 2, 3], uv_low), Polygon::with_uvs(vec![4, 5, 6, 7], uv_high)];
    let (mesh, _) = PolyMesh::build(pos, polys).unwrap();
    let image = white(4, 4);
    let mut p = projection(&image, from_above(), ProjectMode::Image);
    p.overlay.scale = 100.0;
    let all = project(&mesh, &image, &p, [1.0; 3]).unwrap();
    assert_eq!(all.get(16, 32)[3], 255, "without the test both quads are painted");
    assert_eq!(all.get(48, 32)[3], 255);
    p.occlude = true;
    let seen = project(&mesh, &image, &p, [1.0; 3]).unwrap();
    assert_eq!(seen.get(16, 32)[3], 0, "the lower quad is hidden by the upper one");
    assert_eq!(seen.get(48, 32)[3], 255, "the upper quad is seen");
}

#[test]
fn a_strokes_mask_limits_the_projection_and_kept_tiles_give_the_same_texels() {
    let mesh = plane();
    let image = checker();
    let p = projection(&image, from_above(), ProjectMode::Image);
    let surface = Surface::new(&mesh, SIDE, 0.5).unwrap();
    let mut mask = Mask::new(SIDE);
    mask.add(&surface, &dabs(&[Vec3::new(0.5, 0.0, 0.5)], &[], &[], 0.5, 1.0), &|_| 1.0).unwrap();
    let mut fresh = Projector::new(&image, &p, &surface, Channel::BaseColor, [1.0; 3]).unwrap();
    let once = fresh.paint(&surface, &Tiles::new(SIDE), 1.0, Some(&mask)).unwrap();
    // x = 0.5, z = 0.5: texel (40, 24) is the dab's centre; the far corner is untouched.
    assert_eq!(once.get(40, 24)[3], 255);
    assert_eq!(once.get(2, 2)[3], 0);
    let mut kept = Projector::new(&image, &p, &surface, Channel::BaseColor, [1.0; 3]).unwrap();
    kept.keep_tiles();
    let a = kept.paint(&surface, &Tiles::new(SIDE), 1.0, Some(&mask)).unwrap();
    let b = kept.paint(&surface, &Tiles::new(SIDE), 1.0, Some(&mask)).unwrap();
    assert_eq!(a, once);
    assert_eq!(b, once);
}

#[test]
fn hostile_projections_are_refused_and_never_panic() {
    let mesh = plane();
    let image = checker();
    let good = projection(&image, from_above(), ProjectMode::Image);
    let fails = |p: &Projection, img: &PaintImage| project(&mesh, img, p, [1.0; 3]).is_err();
    let mut p = good.clone();
    p.clip[5] = f32::NAN;
    assert!(fails(&p, &image), "a NaN matrix");
    p.clip = [0.0; 16];
    assert!(fails(&p, &image), "a matrix that cannot be inverted");
    for overlay in [
        Overlay { scale: 0.0, ..good.overlay },
        Overlay { scale: f32::INFINITY, ..good.overlay },
        Overlay { center: [f32::NAN, 0.0], ..good.overlay },
        Overlay { rotation: f32::NAN, ..good.overlay },
        Overlay { center: [1e9, 0.0], ..good.overlay },
    ] {
        let p = Projection { overlay, ..good.clone() };
        assert!(fails(&p, &image), "{overlay:?}");
        assert!(p.overlay.sanitized().is_valid());
    }
    for viewport in [[0.0, 400.0], [400.0, f32::NAN], [1e9, 400.0]] {
        assert!(fails(&Projection { viewport, ..good.clone() }, &image), "{viewport:?}");
    }
    assert!(fails(&Projection { image: image.id ^ 1, ..good.clone() }, &image), "another image");
    let empty = PaintImage { rgba: ImageBytes::default(), ..image.clone() };
    assert!(fails(&good, &empty), "an image without pixels");
    assert!(project(&mesh, &image, &good, [f32::NAN; 3]).is_err());
    // Images: sizes and pixel counts are checked, big ones are made small enough.
    assert_eq!(PaintImage::new("x", 5000, 1, Arc::new(vec![0; 20_000])), Err(ImageError::Size));
    assert_eq!(PaintImage::new("x", 0, 1, Arc::new(Vec::new())), Err(ImageError::Size));
    assert!(matches!(PaintImage::new("x", 2, 2, Arc::new(vec![0; 15])), Err(ImageError::Pixels { .. })));
    let (w, h, px) = fit_image(5000, 10, &vec![200; 5000 * 10 * 4]).unwrap();
    assert!(image_size_ok(w, h) && px.len() == (w * h * 4) as usize && px.iter().all(|v| *v == 200), "{w} × {h}");
    let (w, h, _) = fit_image(3000, 3000, &vec![0; 3000 * 3000 * 4]).unwrap();
    assert!(u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS);
    assert!(fit_image(4, 4, &[0; 10]).is_none());
    assert!(fit_image(0, 4, &[]).is_none());
    assert_eq!(image.sample(-1.0, 3.0), None);
    assert_eq!(image.sample(f32::NAN, 3.0), None);
    assert_eq!(image.sample(17.0, 3.0), None);
    // A layer of another size.
    let surface = Surface::new(&mesh, SIDE, 1.0).unwrap();
    let mut pr = Projector::new(&image, &good, &surface, Channel::BaseColor, [1.0; 3]).unwrap();
    assert!(pr.paint(&surface, &Tiles::new(128), 1.0, None).is_err());
    assert!(pr.paint(&surface, &Tiles::new(SIDE), f32::NAN, None).is_err());
}

#[test]
fn image_pixels_go_through_json_as_base64() {
    for n in 0..8usize {
        let bytes: Vec<u8> = (0..n as u8).map(|i| i.wrapping_mul(97).wrapping_add(3)).collect();
        assert_eq!(base64_decode(&base64_encode(&bytes)).unwrap(), bytes, "{n} bytes");
    }
    assert_eq!(base64_encode(b"Man"), "TWFu");
    assert_eq!(base64_encode(b"Ma"), "TWE=");
    assert_eq!(base64_decode("TQ==").unwrap(), b"M");
    for bad in ["@@@@", "T", "TQ=a", "TQ===", "TWFu=TWFu"] {
        assert!(base64_decode(bad).is_none(), "{bad}");
    }
    let image = checker();
    let json = serde_json::to_string(&image).unwrap();
    let back: PaintImage = serde_json::from_str(&json).unwrap();
    assert_eq!(back, image);
    assert!(serde_json::from_str::<PaintImage>(r#"{"id":1,"name":"x","width":1,"height":1,"rgba":"!!"}"#).is_err());
    assert!(format!("{:?}", image.rgba).contains("1024 bytes"), "Debug does not print every pixel");
}
