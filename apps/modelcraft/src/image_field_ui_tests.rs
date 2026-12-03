//! kittest test of the picture (image) field: added from the palette, its controls named, a
//! picture file loaded into it as one undo step, the displacement it drives.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::field::Shape;
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn shape(h: &Harness<'static, ModelApp>, id: ObjectId) -> Shape {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Field { field } => field.shape.clone(),
        k => panic!("not a field: {k:?}"),
    }
}

/// A PNG that is black on its left half and white on its right, in a temp dir.
fn half_white_png(name: &str) -> std::path::PathBuf {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let (w, h) = (8u32, 8u32);
    let raw: Vec<u8> = (0..w * h).flat_map(|i| if i % w >= w / 2 { [255u8, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let image = Image::from_raw(w, h, ChannelLayout::Rgba, SampleType::U8, raw).unwrap();
    let bytes = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).unwrap();
    let dir = std::env::temp_dir().join(format!("mc-image-field-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("half.png");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_picture_field_loads_an_image_and_drives_a_displacement() {
    let mut h = harness();
    h.run();
    // A plane displaced by its fields: the picture decides how high each point goes.
    palette(&mut h, "Add Plane");
    let plane = h.state().selection[0];
    palette(&mut h, "Add Displace Deformer");
    let displace = h.state().selection[0];
    let mut d = match &h.state().doc.scene.get(displace).unwrap().kind {
        ObjectKind::Deformer { deformer, .. } => deformer.clone(),
        _ => panic!(),
    };
    if let modelcraft_engine::ops::deform::Deformer::Displace { amplitude, source, .. } = &mut d {
        *amplitude = 1.0;
        *source = modelcraft_engine::ops::deform::DisplaceSource::Field;
    }
    h.state_mut().run(modelcraft_engine::Command::SetDeformer { id: displace, deformer: d, limits: None, target: None, clear_target: false });
    palette(&mut h, "Add Picture Falloff Field");
    let field = h.state().selection[0];
    assert!(matches!(shape(&h, field), Shape::Image { side: 2, .. }), "a checker until a picture is loaded");
    h.get_by_role_and_label(Role::Button, "Load Picture…");
    h.get_by_role_and_label(Role::SpinButton, "Picture size");
    h.get_by_label("Repeat the picture");
    // Load the picture (the button opens a file dialog; the test loads the file it would pick).
    let steps = h.state().doc.undo.len();
    let path = half_white_png("load");
    assert!(crate::image_field_ui::load_file(h.state_mut(), field, &path));
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    assert!(matches!(shape(&h, field), Shape::Image { side: 256, .. }));
    h.run();
    h.get_by_label("A 256 by 256 grey picture across the field's X and Y, seen along its Z axis: bright is strong.");
    // The field lies in its XY plane; turn it to face up so it covers the plane (XZ).
    h.state_mut().run(modelcraft_engine::Command::SetTransform {
        id: field,
        transform: modelcraft_engine::scene::Transform {
            rotation: glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            scale: glam::Vec3::splat(1.0),
            ..Default::default()
        },
    });
    let m = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, plane).mesh
    };
    // The picture is 2 wide: at x = 1 (its white right edge) the plane is lifted, at x = -1 (its
    // black left edge) it stays down, and outside the picture (x = ±2) nothing moves.
    let (mut lifted, mut down) = (0, 0);
    for p in m.positions() {
        if (p.x - 1.0).abs() < 1e-3 && p.z.abs() <= 1.0 + 1e-3 {
            assert!(p.y > 0.5, "{p} should be lifted");
            lifted += 1;
        }
        if (p.x + 1.0).abs() < 1e-3 && p.z.abs() <= 1.0 + 1e-3 {
            assert!(p.y.abs() < 0.05, "{p} should stay down");
            down += 1;
        }
        if p.x.abs() > 1.9 {
            assert!(p.y.abs() < 1e-4, "{p} is outside the picture");
        }
    }
    assert!(lifted > 0 && down > 0);
    // A file that is not a picture says so and changes nothing.
    let bad = path.with_file_name("not.png");
    std::fs::write(&bad, b"not an image").unwrap();
    assert!(!crate::image_field_ui::load_file(h.state_mut(), field, &bad));
    assert!(h.state().status.contains("Load picture failed"), "{}", h.state().status);
    // Two undo steps (the turn, then the load) return the checker.
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    assert!(matches!(shape(&h, field), Shape::Image { side: 2, .. }));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
