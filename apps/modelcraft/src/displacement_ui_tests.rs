//! kittest tests of the material's Displacement block in Properties: named controls, set by
//! keyboard, one undo step each.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::scene::displacement::Displacement;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> (Harness<'static, ModelApp>, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let a = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.select_only(a);
    let h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1800.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    (h, a)
}

fn open_material(h: &mut Harness<'static, ModelApp>) {
    let section = h.get_by_label("Material");
    section.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn displacement(h: &Harness<'static, ModelApp>, id: ObjectId) -> Displacement {
    h.state().doc.scene.get(id).unwrap().material.displacement
}

#[test]
fn displacement_block_is_named_and_set_by_keyboard_with_undo() {
    let (mut h, a) = harness();
    h.run();
    open_material(&mut h);
    // Off at first: the numbers are there but cannot be changed.
    let toggle = h.get_by_role_and_label(Role::CheckBox, "Displace at render time");
    toggle.focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::CheckBox, "Displace at render time").is_focused());
    let undo = h.state().doc.undo.len();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(displacement(&h, a).on, "Space switches displacement on");
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Each number takes the focus and the arrow key steps it, one command per step.
    for label in ["Displacement height", "Neutral height", "Edge length in pixels", "Subdivision limit"] {
        let field = h.get_by_role_and_label(Role::SpinButton, label);
        field.focus();
        h.run();
        assert!(h.get_by_role_and_label(Role::SpinButton, label).is_focused(), "{label} has the focus");
        let undo = h.state().doc.undo.len();
        h.key_press(Key::ArrowUp);
        h.run();
        h.run();
        assert_eq!(h.state().doc.undo.len(), undo + 1, "{label}: one step");
    }
    let d = displacement(&h, a);
    let start = Displacement::default();
    assert!(d.scale > start.scale && d.midlevel > start.midlevel && d.edge_pixels > start.edge_pixels, "{d:?}");
    assert_eq!(d.max_level, start.max_level + 1);
    // Undo steps back one field at a time.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!(displacement(&h, a).max_level, start.max_level, "undo restores the limit");
    assert!(displacement(&h, a).edge_pixels > start.edge_pixels, "and only the last step");
}
