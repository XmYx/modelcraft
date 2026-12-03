//! UI tests for the brushes that add geometry: Insert Part by Numbers from the keyboard, the
//! Insert Part tool's click, the Tube tool's stroke, and Tube along Selected Spline.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::app::ModelApp;
use crate::sculpt_groups_ui::RegionTool;
use crate::ui_tests::{harness, palette};

fn sculpting(h: &mut Harness<'static, ModelApp>) {
    palette(h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    assert!(h.state().doc.sculpt.is_some());
}

fn counts(h: &Harness<'static, ModelApp>) -> (usize, usize) {
    let s = &h.state().doc.sculpt.as_ref().expect("sculpting").mesh;
    (s.vertex_count(), s.triangle_count())
}

fn press(h: &mut Harness<'static, ModelApp>, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).scroll_to_me();
    h.run();
    h.get_by_role_and_label(role, label).click();
    h.run();
}

#[test]
fn insert_part_by_numbers_takes_the_focus_and_inserts_in_one_undo_step() {
    let mut h = harness();
    h.run();
    sculpting(&mut h);
    let before = counts(&h);
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Insert Part by Numbers");
    assert!(h.state().sculpt_groups.insert.dialog.is_some());
    assert!(h.get_by_role_and_label(Role::ComboBox, "Part").is_focused(), "the dialog takes the focus");
    h.get_by_role_and_label(Role::SpinButton, "Part size").set_value_accesskit(0.4);
    h.run();
    assert!((h.state().sculpt_groups.insert.size - 0.4).abs() < 1e-6);
    // Nothing was picked yet: the picked point is not offered.
    assert!(h.get_by_role_and_label(Role::RadioButton, "Last picked point").accesskit_node().is_disabled());
    press(&mut h, Role::Button, "Insert");
    assert!(h.state().sculpt_groups.insert.dialog.is_none(), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    let after = counts(&h);
    assert!(after.0 > before.0 && after.1 > before.1);
    assert!(h.state().status.starts_with("Inserted Sphere"), "{}", h.state().status);
    // The new part is a patch of its own, and stands where the middle of the view meets the
    // surface (the front of the sphere, towards the camera).
    {
        let s = &h.state().doc.sculpt.as_ref().unwrap().mesh;
        let added = &s.positions[before.0..];
        let mid = added.iter().copied().sum::<glam::Vec3>() / added.len() as f32;
        assert!((mid.length() - 1.0).abs() < 0.2, "{mid}");
        let p = s.triangle_patches();
        assert!(!p[..before.1].contains(&p[before.1]));
    }
    // Undo by the keyboard takes it away exactly.
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(counts(&h), before);
    // Esc closes the dialog without inserting.
    palette(&mut h, "Insert Part by Numbers");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().sculpt_groups.insert.dialog.is_none());
    assert_eq!(counts(&h), before);
}

#[test]
fn the_insert_tool_inserts_where_clicked_and_symmetry_mirrors_it() {
    let mut h = harness();
    h.run();
    sculpting(&mut h);
    // The tools are in the brush list as well as the palette.
    press(&mut h, Role::Button, "Insert Part");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::InsertPart);
    h.state_mut().brush.symmetry.x = true;
    let before = counts(&h);
    let undo = h.state().doc.undo.len();
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center() + egui::vec2(40.0, 0.0);
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c));
    h.step();
    h.event(button(c, true));
    h.step();
    h.event(button(c, false));
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1, "{}", h.state().status);
    let after = counts(&h);
    let one = after.0 - before.0;
    assert!(one > 0 && one.is_multiple_of(2), "a part and its mirror");
    assert!(h.state().sculpt_groups.insert.picked.is_some());
    let s = &h.state().doc.sculpt.as_ref().unwrap().mesh;
    let (a, b) = s.positions[before.0..].split_at(one / 2);
    let mid = |v: &[glam::Vec3]| v.iter().copied().sum::<glam::Vec3>() / v.len() as f32;
    assert!((mid(a) * glam::Vec3::new(-1.0, 1.0, 1.0)).distance(mid(b)) < 1e-4);
    // Choosing a brush leaves the tool.
    palette(&mut h, "Draw Brush");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::Brush);
}

#[test]
fn the_tube_tool_lays_a_tube_along_the_stroke() {
    let mut h = harness();
    h.run();
    sculpting(&mut h);
    palette(&mut h, "Tube Tool");
    assert_eq!(h.state().sculpt_groups.tool, RegionTool::Tube);
    let before = counts(&h);
    let undo = h.state().doc.undo.len();
    let c = h.get_by_label_contains("Viewport, Perspective").rect().center();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.event(egui::Event::PointerMoved(c - egui::vec2(60.0, 0.0)));
    h.step();
    h.event(button(c - egui::vec2(60.0, 0.0), true));
    h.step();
    for k in 0..=12 {
        h.event(egui::Event::PointerMoved(c + egui::vec2(10.0 * k as f32 - 60.0, 3.0 * k as f32)));
        h.step();
    }
    assert!(h.state().sculpt_groups.insert.drawing());
    h.event(button(c + egui::vec2(60.0, 36.0), false));
    h.run();
    assert!(!h.state().sculpt_groups.insert.drawing());
    assert_eq!(h.state().doc.undo.len(), undo + 1, "{}", h.state().status);
    assert!(counts(&h).0 > before.0);
    // Esc in the middle of a stroke drops it.
    h.event(button(c, true));
    h.step();
    h.event(egui::Event::PointerMoved(c + egui::vec2(30.0, 0.0)));
    h.step();
    h.key_press(Key::Escape);
    h.step();
    assert!(!h.state().sculpt_groups.insert.drawing());
    h.event(button(c + egui::vec2(30.0, 0.0), false));
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}

#[test]
fn tube_along_selected_spline_from_the_palette() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Arc Spline");
    let spline = h.state().selection[0];
    sculpting(&mut h);
    let sculpted = h.state().doc.sculpt.as_ref().unwrap().id;
    // Without a spline selected it says so.
    palette(&mut h, "Tube along Selected Spline");
    assert_eq!(h.state().status, "Select a spline object first");
    h.state_mut().selection = vec![sculpted, spline];
    h.run();
    let before = counts(&h);
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Tube along Selected Spline");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "{}", h.state().status);
    assert_eq!(h.state().status, "Tube along the spline");
    assert!(counts(&h).0 > before.0);
    assert_eq!(h.state().doc.undo.labels().last().map(String::as_str), Some("Tube"));
}
