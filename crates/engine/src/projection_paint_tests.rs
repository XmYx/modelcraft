//! Projection painting through the document: a checker projected from above lands on a plane's
//! texels where expected, stencil strokes mask the brush, each projection is one undo step,
//! journal replay is bit for bit, images survive save and open, and hostile input is refused.

use std::sync::Arc;

use glam::Vec3;
use modelcraft_ops::texpaint::project::{ImageBytes, Overlay, PaintImage, ProjectMode, Projection};
use modelcraft_ops::texpaint::{Channel, TexturePaint};
use modelcraft_scene::ObjectId;

use super::*;
use crate::texture_paint::TexturePaintCommand as T;

/// The default plane: 4 × 4 at y = 0 facing up, u = (x + 2) / 4, v = (z + 2) / 4.
fn plane(d: &mut Document) -> ObjectId {
    d.execute(Command::AddPrimitive { kind: "plane".into(), name: None, parent: None }).unwrap().created[0]
}

fn paint(d: &Document, id: ObjectId) -> Arc<TexturePaint> {
    d.scene.paint(id).cloned().unwrap()
}

/// 16 × 16 pixels in squares of 4: white where the square's column plus row is even.
fn checker_pixels() -> Vec<u8> {
    let mut px = Vec::new();
    for y in 0..16u32 {
        for x in 0..16u32 {
            px.extend(if (x / 4 + y / 4).is_multiple_of(2) { [255u8, 255, 255, 255] } else { [0, 0, 0, 255] });
        }
    }
    px
}

fn add_checker(d: &mut Document) -> u64 {
    let px = Arc::new(checker_pixels());
    let id = PaintImage::new("Checker", 16, 16, px.clone()).unwrap().id;
    d.execute(Command::TexturePaint(T::AddImage { name: "Checker".into(), width: 16, height: 16, rgba: ImageBytes(px) })).unwrap();
    id
}

/// Looking straight down, 4 units across a 400-unit view: a point lands at
/// ((x + 2) × 100, (z + 2) × 100); the checker at 25 units per pixel covers the plane.
fn from_above(image: u64, mode: ProjectMode) -> Projection {
    let view = glam::camera::rh::view::look_at_mat4(Vec3::new(0.0, 5.0, 0.0), Vec3::ZERO, Vec3::NEG_Z);
    let clip = glam::camera::rh::proj::directx::orthographic(-2.0, 2.0, -2.0, 2.0, 0.1, 10.0) * view;
    Projection {
        image,
        clip: clip.to_cols_array(),
        viewport: [400.0, 400.0],
        overlay: Overlay { center: [200.0, 200.0], scale: 25.0, rotation: 0.0 },
        mode,
        occlude: true,
    }
}

fn set_up(d: &mut Document, id: ObjectId) -> u64 {
    d.execute(Command::TexturePaint(T::Setup { id, size: Some(64) })).unwrap();
    paint(d, id).layers(Channel::BaseColor)[0].id
}

fn project(id: ObjectId, layer: u64, projection: Projection) -> Command {
    Command::TexturePaint(T::Project { id, channel: Channel::BaseColor, layer, projection, strength: 1.0, value: [1.0; 3] })
}

/// A stroke of one dab at the plane's centre that reaches all of it.
fn stencil_stroke(id: ObjectId, layer: u64, projection: Projection, value: [f32; 3]) -> Command {
    Command::TexturePaint(T::ProjectStroke {
        id,
        channel: Channel::BaseColor,
        layer,
        projection,
        points: vec![Vec3::ZERO],
        normals: vec![Vec3::Y],
        pressure: vec![],
        radius: 3.0,
        strength: 1.0,
        falloff: modelcraft_sculpt::brush::Falloff::Constant,
        value,
    })
}

/// The texel in the middle of the checker's square (column `i`, row `j`) on the plane.
fn square(i: u32, j: u32) -> (u32, u32) {
    (16 * i + 8, 16 * (3 - j) + 8)
}

#[test]
fn a_projected_checker_lands_on_the_plane_as_one_undo_step() {
    let mut d = Document::new();
    let id = plane(&mut d);
    let layer = set_up(&mut d, id);
    let image = add_checker(&mut d);
    assert_eq!(d.scene.paint_images.len(), 1);
    let steps = d.undo.len();
    d.execute(project(id, layer, from_above(image, ProjectMode::Image))).unwrap();
    assert_eq!(d.undo.len(), steps + 1, "one undo step");
    let p = paint(&d, id);
    let t = &p.layers(Channel::BaseColor)[0].texels;
    for i in 0..4 {
        for j in 0..4 {
            let (x, y) = square(i, j);
            let px = t.get(x, y);
            assert_eq!(px[3], 255);
            if (i + j).is_multiple_of(2) {
                assert!(px[0] > 250 && px[1] > 250 && px[2] > 250, "square {i},{j} white: {px:?}");
            } else {
                assert_eq!(&px[..3], &[0, 0, 0], "square {i},{j} black");
            }
        }
    }
    // Undo takes the projection back, redo brings the same texels.
    let done = p.clone();
    d.execute(Command::Undo).unwrap();
    assert!(paint(&d, id).layers(Channel::BaseColor)[0].texels.is_empty());
    d.execute(Command::Redo).unwrap();
    assert_eq!(*paint(&d, id), *done);
    // Projecting the same picture again changes nothing: refused with that reason, not as a
    // miss, and the undo history is untouched.
    let msg = |r: Result<Outcome, EngineError>| r.err().map(|e| e.to_string()).unwrap_or_default();
    let steps = d.undo.len();
    let again = msg(d.execute(project(id, layer, from_above(image, ProjectMode::Image))));
    assert!(again.contains("already holds") && !again.contains("does not cover"), "{again}");
    assert_eq!(d.undo.len(), steps);
    // Painting changes the texture, never the object's mesh revision.
    d.execute(Command::Undo).unwrap();
    let rev = d.scene.get(id).unwrap().rev;
    d.execute(project(id, layer, from_above(image, ProjectMode::Image))).unwrap();
    assert_eq!(d.scene.get(id).unwrap().rev, rev);
}

#[test]
fn a_stencil_stroke_paints_the_brush_colour_only_where_the_image_is_light() {
    let mut d = Document::new();
    let id = plane(&mut d);
    let layer = set_up(&mut d, id);
    let image = add_checker(&mut d);
    let red = [1.0, 0.0, 0.0];
    let steps = d.undo.len();
    d.execute(stencil_stroke(id, layer, from_above(image, ProjectMode::Stencil), red)).unwrap();
    assert_eq!(d.undo.len(), steps + 1);
    let t = paint(&d, id).layers(Channel::BaseColor)[0].texels.clone();
    let (lx, ly) = square(0, 0);
    let (dx, dy) = square(1, 0);
    assert_eq!(t.get(lx, ly), [255, 0, 0, 255], "light square painted");
    assert_eq!(t.get(dx, dy), [0; 4], "dark square masked");
    d.execute(Command::Undo).unwrap();
    d.execute(stencil_stroke(id, layer, from_above(image, ProjectMode::InvertedStencil), red)).unwrap();
    let t = paint(&d, id).layers(Channel::BaseColor)[0].texels.clone();
    assert_eq!(t.get(lx, ly), [0; 4], "inverted: light square masked");
    assert_eq!(t.get(dx, dy), [255, 0, 0, 255]);
}

#[test]
fn projection_commands_replay_from_the_journal_bit_for_bit() {
    let mut d = Document::new();
    let id = plane(&mut d);
    let mut log: Vec<String> = Vec::new();
    let mut run = |d: &mut Document, c: Command| {
        log.push(serde_json::to_string(&c).unwrap());
        d.execute(c).unwrap();
    };
    run(&mut d, Command::TexturePaint(T::Setup { id, size: Some(128) }));
    let layer = paint(&d, id).layers(Channel::BaseColor)[0].id;
    let px = Arc::new(checker_pixels());
    let image = PaintImage::new("Checker", 16, 16, px.clone()).unwrap().id;
    run(&mut d, Command::TexturePaint(T::AddImage { name: "Checker".into(), width: 16, height: 16, rgba: ImageBytes(px) }));
    // A turned, off-centre projection from a slanted perspective view.
    let view = glam::camera::rh::view::look_at_mat4(Vec3::new(1.0, 4.0, 3.0), Vec3::ZERO, Vec3::Y);
    let clip = glam::camera::rh::proj::directx::perspective(0.8, 1.5, 0.1, 50.0) * view;
    let slanted = Projection {
        image,
        clip: clip.to_cols_array(),
        viewport: [600.0, 400.0],
        overlay: Overlay { center: [310.0, 190.0], scale: 13.7, rotation: 33.0 },
        mode: ProjectMode::Image,
        occlude: true,
    };
    run(&mut d, Command::TexturePaint(T::Project { id, channel: Channel::BaseColor, layer, projection: slanted.clone(), strength: 0.8, value: [1.0; 3] }));
    let wobble: Vec<Vec3> = (0..30).map(|i| Vec3::new(-1.5 + i as f32 * 0.1, 0.0, 0.4 * (i as f32 * 0.5).sin())).collect();
    run(
        &mut d,
        Command::TexturePaint(T::ProjectStroke {
            id,
            channel: Channel::BaseColor,
            layer,
            projection: Projection { mode: ProjectMode::Stencil, ..slanted },
            points: wobble,
            normals: vec![Vec3::Y; 30],
            pressure: (0..30).map(|i| 0.4 + (i as f32 * 0.31).sin().abs() * 0.6).collect(),
            radius: 0.35,
            strength: 0.9,
            falloff: modelcraft_sculpt::brush::Falloff::Smooth,
            value: [0.2, 0.7, 0.4],
        }),
    );
    let mut e = Document::new();
    assert_eq!(plane(&mut e), id);
    for line in &log {
        e.execute(serde_json::from_str(line).unwrap()).unwrap();
    }
    assert_eq!(*paint(&e, id), *paint(&d, id), "bit for bit");
    assert_eq!(e.scene.paint_images, d.scene.paint_images);
    assert!(!paint(&d, id).layers(Channel::BaseColor)[0].texels.is_empty());
}

#[test]
fn projection_images_survive_save_and_open_as_blobs() {
    let dir = std::env::temp_dir().join(format!("mc-projpaint-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("p.modelcraft");
    let mut d = Document::new();
    let id = plane(&mut d);
    let layer = set_up(&mut d, id);
    let image = add_checker(&mut d);
    d.execute(project(id, layer, from_above(image, ProjectMode::Image))).unwrap();
    d.save_as(&p).unwrap();
    let bytes = std::fs::read(&p).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(&format!("blobs/paint-image-{image}.png")), "the pixels are a PNG blob");
    let r = Document::open(&p).unwrap();
    assert_eq!(r.scene.paint_images, d.scene.paint_images, "pixels come back exactly");
    assert_eq!(*paint(&r, id), *paint(&d, id));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hostile_projections_are_refused_and_change_nothing() {
    let mut d = Document::new();
    let id = plane(&mut d);
    let layer = set_up(&mut d, id);
    let image = add_checker(&mut d);
    let before = d.scene.clone();
    let msg = |r: Result<Outcome, EngineError>| r.err().map(|e| e.to_string()).unwrap_or_default();
    // An image the document does not have.
    assert!(msg(d.execute(project(id, layer, from_above(image ^ 1, ProjectMode::Image)))).contains("no projection image"));
    // NaN and degenerate views, a zero-sized or NaN overlay, a zero viewport.
    let good = from_above(image, ProjectMode::Image);
    let mut bad = good.clone();
    bad.clip[0] = f32::NAN;
    assert!(d.execute(project(id, layer, bad.clone())).is_err());
    bad.clip = [0.0; 16];
    assert!(d.execute(project(id, layer, bad)).is_err());
    for overlay in [
        Overlay { scale: 0.0, ..good.overlay },
        Overlay { scale: -3.0, ..good.overlay },
        Overlay { center: [f32::NAN, 1.0], ..good.overlay },
        Overlay { rotation: f32::INFINITY, ..good.overlay },
    ] {
        assert!(d.execute(project(id, layer, Projection { overlay, ..good.clone() })).is_err(), "{overlay:?}");
    }
    assert!(d.execute(project(id, layer, Projection { viewport: [0.0, 0.0], ..good.clone() })).is_err());
    assert!(d.execute(project(id, layer, Projection { viewport: [f32::NAN, 400.0], ..good.clone() })).is_err());
    // An image off to the side of the view reaches nothing: refused with a reason.
    let away = Projection { overlay: Overlay { center: [-5000.0, 0.0], ..good.overlay }, ..good.clone() };
    assert!(msg(d.execute(project(id, layer, away))).contains("does not cover"));
    // NaN strength, an unknown layer, a NaN stroke.
    assert!(
        d.execute(Command::TexturePaint(T::Project { id, channel: Channel::BaseColor, layer, projection: good.clone(), strength: f32::NAN, value: [1.0; 3] }))
            .is_err()
    );
    assert!(d.execute(project(id, 999, good.clone())).is_err());
    let mut s = stencil_stroke(id, layer, good.clone(), [1.0; 3]);
    if let Command::TexturePaint(T::ProjectStroke { points, .. }) = &mut s {
        points[0] = Vec3::new(f32::NAN, 0.0, 0.0);
    }
    assert!(d.execute(s).is_err());
    // Images too large, with the wrong number of bytes, or removed twice.
    let add = |w: u32, h: u32, n: usize| Command::TexturePaint(T::AddImage { name: "x".into(), width: w, height: h, rgba: ImageBytes(Arc::new(vec![7; n])) });
    assert!(d.execute(add(100_000, 1, 400_000)).is_err());
    assert!(d.execute(add(4, 4, 63)).is_err());
    assert!(d.execute(add(0, 0, 0)).is_err());
    assert!(d.execute(Command::TexturePaint(T::RemoveImage { image: image ^ 1 })).is_err());
    assert_eq!(d.scene, before, "nothing changed");
    // Garbage JSON does not become a command.
    assert!(serde_json::from_str::<Command>(r#"{"cmd":"texture_paint","op":"add_image","name":"x","width":1,"height":1,"rgba":"%%%"}"#).is_err());
    assert!(serde_json::from_str::<Command>(r#"{"cmd":"texture_paint","op":"project","id":1,"channel":"base_color","layer":1}"#).is_err());
    // Removing the image is one undo step; projections that name it are then refused.
    d.execute(Command::TexturePaint(T::RemoveImage { image })).unwrap();
    assert!(d.scene.paint_images.is_empty());
    assert!(d.execute(project(id, layer, good)).is_err());
    d.execute(Command::Undo).unwrap();
    assert_eq!(d.scene.paint_images.len(), 1);
}
