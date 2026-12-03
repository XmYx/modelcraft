//! UI tests of texture painting: setup, layers and channels by keyboard and the palette, the
//! Layers list in the accessibility tree, and a brush stroke as one undo step.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::ops::texpaint::{Channel, TexturePaint};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

/// A cube, then the Paint workspace.
fn paint_cube(h: &mut Harness<'static, ModelApp>) {
    h.run();
    palette(h, "Add Cube");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num3);
    h.run();
}

fn paint(h: &Harness<'static, ModelApp>) -> Option<std::sync::Arc<TexturePaint>> {
    let id = *h.state().selection.first()?;
    h.state().doc.scene.paint(id).cloned()
}

#[test]
fn set_up_add_layers_and_fill_by_keyboard() {
    let mut h = harness();
    paint_cube(&mut h);
    palette(&mut h, "Set Up Texture Paint");
    let p = paint(&h).expect("paint set up");
    assert_eq!(p.size, 1024);
    assert_eq!(p.layers(Channel::BaseColor).len(), 1);
    // T switches the brush to texture layers; Shift+N adds a layer to the current channel.
    h.key_press(Key::T);
    h.run();
    assert!(h.state().texpaint.on && h.state().paint.brush);
    h.key_press_modifiers(Modifiers::SHIFT, Key::N);
    h.run();
    assert_eq!(paint(&h).unwrap().layers(Channel::BaseColor).len(), 2);
    // The Layers list: list items named by their visible label, the new layer selected.
    let item = h.get_by_role_and_label(Role::ListItem, "Layer 2, Normal, 100 %, shown");
    assert!(item.accesskit_node().is_selected().unwrap_or(false), "the new layer is selected");
    let _ = h.get_by_role_and_label(Role::ListItem, "Layer 1, Normal, 100 %, shown");
    let _ = h.get_by_role_and_label(Role::List, "Paint layers");
    // The next channel from the palette, then a roughness layer, filled with the roughness value.
    palette(&mut h, "Next Paint Channel");
    assert_eq!(h.state().texpaint.channel, Channel::Roughness);
    h.key_press_modifiers(Modifiers::SHIFT, Key::N);
    h.run();
    let before = h.state().doc.undo.len();
    palette(&mut h, "Fill Paint Layer");
    assert_eq!(h.state().doc.undo.len(), before + 1);
    let p = paint(&h).unwrap();
    let l = &p.layers(Channel::Roughness)[0];
    assert_eq!(l.texels.get(5, 5), [204, 204, 204, 255], "0.8 roughness");
    // Hide it from the palette; the list says so.
    palette(&mut h, "Show or Hide Paint Layer");
    assert!(!paint(&h).unwrap().layers(Channel::Roughness)[0].visible);
    let _ = h.get_by_role_and_label(Role::ListItem, "Layer 1, Normal, 100 %, hidden");
    // Undo takes back one step at a time.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(paint(&h).unwrap().layers(Channel::Roughness)[0].visible);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(paint(&h).unwrap().layers(Channel::Roughness)[0].texels.is_empty());
}

#[test]
fn the_channel_is_a_radio_group_reachable_by_keyboard() {
    let mut h = harness();
    paint_cube(&mut h);
    palette(&mut h, "Set Up Texture Paint");
    h.run();
    let height = h.get_by_role_and_label(Role::RadioButton, "Paint channel: Height");
    height.focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert_eq!(h.state().texpaint.channel, Channel::Height);
    // Height has a value and a bump strength, both named.
    let _ = h.get_by_role_and_label(Role::Slider, "Height value");
    let _ = h.get_by_role_and_label(Role::Slider, "Bump strength");
    for name in ["Add Paint Layer", "Delete Paint Layer", "Move Paint Layer Up", "Move Paint Layer Down", "Fill Paint Layer", "Clear Paint Layer"] {
        let _ = h.get_by_role_and_label(Role::Button, name);
    }
}

#[test]
fn a_brush_stroke_paints_the_layer_as_one_undo_step() {
    let mut h = harness();
    paint_cube(&mut h);
    palette(&mut h, "Set Up Texture Paint");
    h.key_press(Key::T);
    h.run();
    h.state_mut().paint.radius = 0.6;
    let rect = h.get_by_label_contains("Viewport").rect();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let before = h.state().doc.undo.len();
    let (a, b) = (rect.center() - egui::vec2(30.0, 0.0), rect.center() + egui::vec2(30.0, 10.0));
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(button(a, true));
    h.step();
    for k in 1..=6 {
        h.event(egui::Event::PointerMoved(a.lerp(b, k as f32 / 6.0)));
        h.step();
    }
    // While the pointer is down the preview shows the paint, with no undo step yet.
    assert!(!paint(&h).unwrap().layers(Channel::BaseColor)[0].texels.is_empty(), "previewed");
    assert_eq!(h.state().doc.undo.len(), before);
    let preview = paint(&h).unwrap();
    h.event(button(b, false));
    h.step();
    h.step();
    assert_eq!(h.state().doc.undo.len(), before + 1, "{}", h.state().status);
    let done = paint(&h).unwrap();
    assert_eq!(done.layers(Channel::BaseColor)[0].texels, preview.layers(Channel::BaseColor)[0].texels, "the command paints what the preview showed");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(paint(&h).unwrap().layers(Channel::BaseColor)[0].texels.is_empty());
    // Escape in the middle of a stroke takes it back.
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(button(a, true));
    h.step();
    h.event(egui::Event::PointerMoved(b));
    h.step();
    h.key_press(Key::Escape);
    h.step();
    h.event(button(b, false));
    h.step();
    assert!(paint(&h).unwrap().layers(Channel::BaseColor)[0].texels.is_empty(), "Escape cancelled the stroke");
}

#[test]
fn a_mesh_without_uvs_is_refused_with_a_hint() {
    let mut h = harness();
    h.run();
    h.state_mut().run(modelcraft_engine::Command::AddMesh {
        name: None,
        parent: None,
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        faces: vec![vec![0, 1, 2]],
    });
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num3);
    h.run();
    palette(&mut h, "Set Up Texture Paint");
    assert!(paint(&h).is_none());
    assert!(h.state().status.contains("Unwrap"), "{}", h.state().status);
}

#[test]
fn every_texture_paint_command_is_in_the_palette_table_and_the_paint_menu() {
    for o in crate::texture_paint_ui::ALL {
        let a = crate::actions::Action::TexPaint(o);
        assert!(crate::actions::all().contains(&a));
        assert_eq!(a.menu(), "Paint");
    }
    // The palette finds them by their labels.
    let mut h = harness();
    paint_cube(&mut h);
    palette(&mut h, "Paint Texture Layers");
    assert!(h.state().texpaint.on, "the toggle sets texture paint up and switches to it");
    assert!(paint(&h).is_some());
}
