//! UI tests for imported stamp pictures: an image file becomes a stamp the brush uses, listed in
//! the Stamp box and reachable from the command palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::sculpt::Stamp;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn sculpting() -> Harness<'static, ModelApp> {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    h
}

/// A PNG in a temporary folder: white on the left, black on the right, with a transparent
/// bottom row (transparent counts as black).
fn write_png(name: &str) -> std::path::PathBuf {
    use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, SampleType};
    let dir = std::env::temp_dir().join(format!("mc-alpha-ui-{}-{name}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let (w, h) = (48u32, 32u32);
    let mut raw = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let v = if x < w / 2 { 255 } else { 0 };
            raw.extend_from_slice(&[v, v, v, if y == h - 1 { 0 } else { 255 }]);
        }
    }
    let img = Image::from_raw(w, h, ChannelLayout::Rgba, SampleType::U8, raw).unwrap();
    let path = dir.join(format!("{name}.png"));
    std::fs::write(&path, craft_image_codecs::encode(&img, Format::Png, &EncodeOptions::default()).unwrap()).unwrap();
    path
}

#[test]
fn an_imported_image_becomes_the_brush_stamp_and_sculpts_one_undo_step() {
    let mut h = sculpting();
    let path = write_png("bark");
    let id = crate::sculpt_alpha_ui::import_file(h.state_mut(), &path).expect("imported");
    h.run();
    assert_eq!(h.state().status, "Stamp picture bark imported");
    assert_eq!(h.state().brush.stamp, Stamp::Picture { id, turn: 0.0 });
    let pic = h.state().doc.scene.stamps.iter().find(|p| p.id == id).cloned().unwrap();
    assert_eq!((pic.name.as_str(), pic.side), ("bark", modelcraft_engine::sculpt::alpha::IMPORT_SIDE));
    // Left white, right black, kept in proportion (the top and bottom bands are black).
    let s = pic.side as usize;
    assert_eq!(pic.pixels[s / 2 * s + s / 4], 255);
    assert_eq!(pic.pixels[s / 2 * s + 3 * s / 4], 0);
    assert_eq!(pic.pixels[s / 4], 0, "outside the image");
    // The Stamp box names it and has the turn control.
    let stamp = h.get_by_role_and_label(Role::ComboBox, "Stamp");
    assert!(format!("{:?}", stamp.accesskit_node()).contains("bark"), "the box shows the picture's name");
    h.get_by_role_and_label(Role::Slider, "Stamp turn");
    // Importing it again keeps one copy; one undo step took it in.
    let undo = h.state().doc.undo.len();
    crate::sculpt_alpha_ui::import_file(h.state_mut(), &path).unwrap();
    assert_eq!(h.state().doc.scene.stamps.len(), 1);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "the rename is its own step");
    // A pointer stroke with the picture sculpts, as one undo step.
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let before = h.state().doc.sculpt.as_ref().unwrap().mesh.positions.clone();
    let undo = h.state().doc.undo.len();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c));
    h.step();
    h.event(button(c, true));
    h.step();
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(c + egui::vec2(4.0 * k as f32, 0.0)));
        h.step();
    }
    h.event(button(c + egui::vec2(24.0, 0.0), false));
    h.run();
    assert_ne!(h.state().doc.sculpt.as_ref().unwrap().mesh.positions, before);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_file_that_is_not_an_image_is_reported_and_changes_nothing() {
    let mut h = sculpting();
    let dir = std::env::temp_dir().join(format!("mc-alpha-ui-{}-bad", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("notes.png");
    std::fs::write(&path, b"not a picture").unwrap();
    let stamp = h.state().brush.stamp;
    let undo = h.state().doc.undo.len();
    assert!(crate::sculpt_alpha_ui::import_file(h.state_mut(), &path).is_none());
    assert!(h.state().status.starts_with("Import stamp picture failed"), "{}", h.state().status);
    assert!(crate::sculpt_alpha_ui::import_file(h.state_mut(), &dir.join("missing.png")).is_none());
    assert_eq!(h.state().brush.stamp, stamp);
    assert_eq!(h.state().doc.undo.len(), undo);
    assert!(h.state().doc.scene.stamps.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_import_command_is_in_the_palette_and_the_stamp_box() {
    let mut h = sculpting();
    assert!(crate::actions::all().iter().any(|a| a.id() == "sculpt.import_stamp"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Import Stamp".into()));
    h.run();
    h.get_by_label_contains("Import Stamp Picture…");
    h.key_press(Key::Escape);
    h.run();
    // The Stamp box ends with the import entry.
    h.get_by_role_and_label(Role::ComboBox, "Stamp").click();
    h.run();
    h.run();
    h.get_by_role_and_label(Role::Button, "Import Stamp Picture…");
}
