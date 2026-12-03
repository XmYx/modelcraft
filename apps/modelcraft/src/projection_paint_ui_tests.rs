//! UI tests of projection painting: a picture loaded as one undo step and shown over the view,
//! its place set from named number fields, the projection brush chosen from a radio group by
//! keyboard, Project Image from the palette as one undo step, and a projection brush stroke that
//! paints what its preview showed.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::texpaint::{Channel, TexturePaint};

use crate::app::ModelApp;
use crate::projection_paint_ui::Brush;
use crate::ui_tests::{harness, palette};

/// A plane, then the Paint workspace with texture paint set up.
fn paint_plane(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Plane");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num3);
    h.run();
    palette(h, "Set Up Texture Paint");
    h.run();
}

fn paint(h: &Harness<'static, ModelApp>) -> Option<std::sync::Arc<TexturePaint>> {
    let id = *h.state().selection.first()?;
    h.state().doc.scene.paint(id).cloned()
}

fn base_is_empty(h: &Harness<'static, ModelApp>) -> bool {
    paint(h).is_some_and(|p| p.layers(Channel::BaseColor)[0].texels.is_empty())
}

/// A 32 × 32 PNG in squares of 8, red and white, in a temp dir.
fn checker_png(name: &str) -> std::path::PathBuf {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let side = 32u32;
    let raw: Vec<u8> =
        (0..side * side).flat_map(|i| if ((i % side) / 8 + (i / side) / 8).is_multiple_of(2) { [255u8, 255, 255, 255] } else { [220, 30, 30, 255] }).collect();
    let image = Image::from_raw(side, side, ChannelLayout::Rgba, SampleType::U8, raw).unwrap();
    let bytes = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions::default()).unwrap();
    let dir = std::env::temp_dir().join(format!("mc-projpaint-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("checker.png");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_loaded_picture_is_placed_by_numbers_and_projected_as_one_undo_step() {
    let mut h = harness();
    paint_plane(&mut h);
    assert!(paint(&h).is_some(), "{}", h.state().status);
    // Loading the picture (the button opens a file dialog; the test loads the file it would pick).
    let steps = h.state().doc.undo.len();
    let path = checker_png("project");
    let image = crate::projection_paint_ui::load_file(h.state_mut(), &path).expect("loaded");
    h.run();
    assert_eq!(h.state().doc.undo.len(), steps + 1, "loading is one undo step");
    assert_eq!(h.state().doc.scene.paint_image(image).map(|i| (i.width, i.height)), Some((32, 32)));
    assert!(h.state().projpaint.view.is_some(), "the picture is shown over the active view");
    assert!(!h.state().projpaint.fit_pending, "and fitted to it");
    // The pane: every control named by its label.
    h.get_by_role_and_label(Role::Button, "Load Projection Image…");
    for name in ["Image X", "Image Y", "Image scale", "Image turn", "Image opacity", "Projection strength"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    for name in ["Invert stencil", "Show projection image", "Skip hidden surfaces", "Adjust projection image by dragging"] {
        h.get_by_role_and_label(Role::CheckBox, name);
    }
    for name in ["Projection brush: Off", "Projection brush: Image", "Projection brush: Stencil"] {
        h.get_by_role_and_label(Role::RadioButton, name);
    }
    for name in ["Fit Projection Image to View", "Project Image", "Remove Projection Image"] {
        h.get_by_role_and_label(Role::Button, name);
    }
    // The turn and the opacity are typed, no drag needed.
    h.get_by_role_and_label(Role::SpinButton, "Image turn").set_value_accesskit(90.0);
    h.run();
    assert!((h.state().projpaint.rotation - 90.0).abs() < 1e-3, "{}", h.state().projpaint.rotation);
    h.get_by_role_and_label(Role::SpinButton, "Image opacity").set_value_accesskit(0.25);
    h.run();
    assert!((h.state().projpaint.opacity - 0.25).abs() < 1e-3);
    // Placing the picture is view state: no undo step.
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    // Project Image from the palette: one undo step that paints the layer.
    assert!(base_is_empty(&h));
    palette(&mut h, "Project Image");
    assert_eq!(h.state().doc.undo.len(), steps + 2, "{}", h.state().status);
    assert!(!base_is_empty(&h), "the picture landed on the texture");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(base_is_empty(&h), "undo takes it back");
    // Hiding the picture keeps it in the document.
    palette(&mut h, "Show or Hide Projection Image");
    assert!(!h.state().projpaint.show);
    assert!(h.state().doc.scene.paint_image(image).is_some());
}

#[test]
fn the_projection_brush_is_a_radio_group_and_a_stroke_paints_what_the_preview_showed() {
    let mut h = harness();
    paint_plane(&mut h);
    crate::projection_paint_ui::load_file(h.state_mut(), &checker_png("stroke")).expect("loaded");
    h.run();
    // Choose the Image brush by keyboard: focus the radio button, press Space.
    let radio = h.get_by_role_and_label(Role::RadioButton, "Projection brush: Image");
    radio.focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().projpaint.brush, Brush::Image);
    assert!(h.state().texpaint.on && h.state().paint.brush, "the texture brush is on");
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Projection brush: Image").accesskit_node().role(), Role::RadioButton);
    h.state_mut().paint.radius = 0.8;
    let rect = h.get_by_label_contains("Viewport").rect();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let before = h.state().doc.undo.len();
    let (a, b) = (rect.center() - egui::vec2(40.0, 0.0), rect.center() + egui::vec2(40.0, 10.0));
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(button(a, true));
    h.step();
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(a.lerp(b, k as f32 / 6.0)));
        h.step();
    }
    assert!(!base_is_empty(&h), "previewed");
    assert_eq!(h.state().doc.undo.len(), before);
    let preview = paint(&h).unwrap();
    h.event(button(b, false));
    h.step();
    h.step();
    assert_eq!(h.state().doc.undo.len(), before + 1, "{}", h.state().status);
    let done = paint(&h).unwrap();
    assert_eq!(done.layers(Channel::BaseColor)[0].texels, preview.layers(Channel::BaseColor)[0].texels, "the command paints what the preview showed");
    // The stroke took its colour from the picture: some texels are red, none are the brush colour.
    let t = &done.layers(Channel::BaseColor)[0].texels;
    let side = t.side();
    let mut red = 0;
    for y in 0..side {
        for x in 0..side {
            let px = t.get(x, y);
            if px[3] > 0 && px[0] > 200 && px[1] < 80 {
                red += 1;
            }
        }
    }
    assert!(red > 0, "the picture's red squares were painted");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(base_is_empty(&h));
    // Stencil from the palette; Invert Stencil flips it; the same entry again turns it off.
    palette(&mut h, "Paint through Stencil");
    assert_eq!(h.state().projpaint.brush, Brush::Stencil);
    palette(&mut h, "Invert Stencil");
    assert!(h.state().projpaint.invert);
    palette(&mut h, "Paint through Stencil");
    assert_eq!(h.state().projpaint.brush, Brush::Off);
}

#[test]
fn project_image_without_a_picture_says_what_to_do_and_a_bad_file_is_refused() {
    let mut h = harness();
    paint_plane(&mut h);
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Project Image");
    assert_eq!(h.state().doc.undo.len(), steps);
    assert!(h.state().status.contains("Load a projection image"), "{}", h.state().status);
    // A file that is not a picture.
    let dir = std::env::temp_dir().join(format!("mc-projpaint-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("bad.png");
    std::fs::write(&bad, b"\x89PNG not really").unwrap();
    assert!(crate::projection_paint_ui::load_file(h.state_mut(), &bad).is_none());
    assert!(h.state().status.contains("Load projection image failed"), "{}", h.state().status);
    assert!(h.state().doc.scene.paint_images.is_empty());
    assert_eq!(h.state().doc.undo.len(), steps);
}

#[test]
fn every_projection_command_is_in_the_palette_table_and_the_paint_menu() {
    for o in crate::projection_paint_ui::ALL {
        let a = crate::actions::Action::ProjPaint(o);
        assert!(crate::actions::all().contains(&a));
        assert_eq!(a.menu(), "Paint");
    }
}
