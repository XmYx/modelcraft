//! kittest tests of the Channels view of the Material Nodes window, by keyboard: the channel
//! list, switching a channel on, editing a number as one undo step, and the preview ball.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectId;

use crate::app::ModelApp;
use crate::args::Cli;
use crate::material_editor::Channel;

// The preview renders on a worker thread and repaints until it is done, so these tests step a
// fixed number of frames (`run_steps`) instead of waiting for the window to settle (`run`).

fn open() -> (Harness<'static, ModelApp>, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let cube = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    app.selection = vec![cube];
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    h.event(egui::Event::Text("Material Nodes".into()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Show the material as Channels").focus();
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    h.run_steps(3);
    (h, cube)
}

#[test]
fn the_channel_list_is_walked_with_the_arrow_keys() {
    let (mut h, _) = open();
    assert_eq!(h.state().materials.view, crate::matgraph_ui::MatView::Channels);
    for c in Channel::ALL {
        h.get_by_role_and_label(Role::ListBoxOption, &c.label());
    }
    let colour = h.get_by_role_and_label(Role::ListBoxOption, "Colour");
    assert_eq!(colour.accesskit_node().is_selected(), Some(true));
    colour.focus();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.run_steps(3);
    assert_eq!(h.state().materials.editor.channel, Channel::Reflectance);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, "Reflectance").accesskit_node().is_focused(), "the focus moves with the choice");
    h.get_by_role_and_label(Role::SpinButton, "Metallic");
    h.get_by_role_and_label(Role::SpinButton, "Roughness");
}

#[test]
fn switching_a_channel_on_and_editing_it_are_one_undo_step_each() {
    let (mut h, cube) = open();
    let undo = h.state().doc.undo.len();
    h.get_by_label("Coat on").focus();
    h.run_steps(3);
    h.key_press(Key::Space);
    h.run_steps(3);
    h.run_steps(3);
    assert_eq!(h.state().doc.scene.get(cube).unwrap().material.coat, 1.0);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    // Down from Colour to Coat shows its settings, which take a typed number.
    h.get_by_role_and_label(Role::ListBoxOption, "Colour").focus();
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.key_press(Key::ArrowDown);
    h.run_steps(3);
    h.run_steps(3);
    assert_eq!(h.state().materials.editor.channel, Channel::Coat);
    h.get_by_role_and_label(Role::SpinButton, "Coat roughness").set_value_accesskit(0.4);
    h.run_steps(3);
    h.run_steps(3);
    assert!((h.state().doc.scene.get(cube).unwrap().material.coat_roughness - 0.4).abs() < 1e-6);
    assert_eq!(h.state().doc.undo.len(), undo + 2);
    // Switching it off sets the coat to nothing; undo brings it back.
    h.get_by_label("Coat on").focus();
    h.run_steps(3);
    h.key_press(Key::Space);
    h.run_steps(3);
    h.run_steps(3);
    assert_eq!(h.state().doc.scene.get(cube).unwrap().material.coat, 0.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(h.state().doc.scene.get(cube).unwrap().material.coat, 1.0);
}

#[test]
fn the_preview_ball_is_rendered_and_follows_the_material() {
    let (mut h, cube) = open();
    let wait = |h: &mut Harness<'static, ModelApp>, done: u32| {
        for _ in 0..600 {
            if h.state().materials.editor.previews_done >= done {
                return;
            }
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("no preview after 12 s");
    };
    wait(&mut h, 1);
    h.step();
    h.get_by_role_and_label(Role::Image, "Preview of the material of Cube");
    // A new colour renders a new ball.
    let mut m = h.state().doc.scene.get(cube).unwrap().material.clone();
    m.base_color = [0.9, 0.1, 0.1, 1.0];
    h.state_mut().run(Command::SetMaterial { id: cube, material: m });
    wait(&mut h, 2);
}
