//! kittest tests of the subsurface controls (stream mc4-render-sss): the Properties fields and
//! colours by keyboard, and the translucent material presets from the command palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::{MaterialPreset, ObjectId};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let a = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    let b = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(a);
    app.selection.push(b);
    let h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1400.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    (h, a, b)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn open_material(h: &mut Harness<'static, ModelApp>, id: ObjectId) {
    h.state_mut().select_only(id);
    h.run();
    let section = h.get_by_label("Material");
    section.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn translucent_presets_from_the_palette_set_the_selection_in_one_undo_step() {
    for preset in [MaterialPreset::Skin, MaterialPreset::Marble, MaterialPreset::Milk, MaterialPreset::JadeWax] {
        let (mut h, a, b) = harness();
        h.run();
        let undo = h.state().doc.undo.len();
        palette(&mut h, &format!("Material Preset: {}", preset.name()));
        h.run();
        let want = preset.material();
        assert!(want.subsurface > 0.0, "{preset:?} scatters inside");
        for id in [a, b] {
            assert_eq!(h.state().doc.scene.get(id).unwrap().material, want, "{preset:?}");
        }
        assert_eq!(h.state().doc.undo.len(), undo + 1, "{preset:?}: one undo step");
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        h.run();
        assert_ne!(h.state().doc.scene.get(a).unwrap().material, want, "{preset:?}: undone");
    }
}

#[test]
fn subsurface_fields_are_named_and_set_by_keyboard() {
    let (mut h, a, _) = harness();
    open_material(&mut h, a);
    for label in ["Subsurface colour", "Distance by colour"] {
        let roles: Vec<Role> = h.get_all_by_label(label).map(|n| n.accesskit_node().role()).collect();
        assert!(roles.contains(&Role::ColorWell), "{label} is a named colour picker: {roles:?}");
    }
    // Each field takes the focus and the arrow key steps it, one command per step.
    for (label, start) in [("Subsurface", 0.0), ("Scatter direction", 0.0), ("Subsurface distance", 0.01)] {
        let field = h.get_by_role_and_label(Role::SpinButton, label);
        assert!((field.accesskit_node().numeric_value().unwrap_or(-1.0) - start).abs() < 1e-6, "{label} starts at {start}");
        field.focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::SpinButton, label).is_focused(), "{label} has the focus");
        let undo = h.state().doc.undo.len();
        h.key_press(Key::ArrowUp);
        h.run();
        h.run();
        assert_eq!(h.state().doc.undo.len(), undo + 1, "{label}: one step");
    }
    let m = &h.state().doc.scene.get(a).unwrap().material;
    assert!(m.subsurface > 0.0 && m.subsurface_anisotropy > 0.0 && m.subsurface_radius > 0.01, "{m:?}");
    // The sliders beside the number fields have names of their own.
    for label in ["Subsurface, slider", "Scatter direction, slider"] {
        assert_eq!(h.get_all_by_label(label).count(), 1, "{label}");
    }
}
