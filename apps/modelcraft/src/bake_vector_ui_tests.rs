//! UI test for Bake Vector Displacement: what was sculpted on a detail level, as 3D offsets on the
//! smooth surface's UVs, written as a float EXR.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

use crate::ui_tests::{harness, palette};

#[test]
fn bake_vector_displacement_writes_the_sculpted_offsets_as_a_float_picture() {
    let dir = std::env::temp_dir().join(format!("mc-bake-vector-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    {
        let b = &mut h.state_mut().bake;
        b.options.width = 32;
        b.options.height = 32;
        b.prefix = dir.join("rock").display().to_string();
    }
    // Nothing sculpted yet: it says why.
    palette(&mut h, "Bake Vector Displacement");
    assert!(h.state().status.starts_with("Bake vector displacement failed"), "{}", h.state().status);
    // Sculpt on a detail level with the keyboard and a drag.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    palette(&mut h, "Detail Level Up");
    assert_eq!(h.state().doc.sculpt_layer(h.state().doc.sculpt.as_ref().unwrap().id).map(|l| l.level), Some(1));
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c));
    h.step();
    h.event(button(c, true));
    h.step();
    for k in 1..=8 {
        h.event(egui::Event::PointerMoved(c + egui::vec2(4.0 * k as f32, 0.0)));
        h.step();
    }
    h.event(button(c + egui::vec2(32.0, 0.0), false));
    h.run();
    palette(&mut h, "Bake Vector Displacement");
    let path = dir.join("rock_vector_displacement.exr");
    assert!(h.state().status.starts_with("Vector displacement written"), "{}", h.state().status);
    let (w, hgt, px) = crate::bake_ui::read_linear_rgba(&path).unwrap();
    assert_eq!((w, hgt), (32, 32));
    assert!(px.iter().any(|p| p[2] > 1e-4), "the stroke raised the surface along its normal");
    assert!(px.iter().all(|p| p.iter().all(|v| v.is_finite())));
    // The object-space switch is a checkbox in the Bake Maps window.
    palette(&mut h, "Bake Maps…");
    h.get_by_role_and_label(Role::CheckBox, "Vector displacement in object space").click();
    h.run();
    assert!(h.state().bake.vector_object);
    let _ = std::fs::remove_dir_all(dir);
}
