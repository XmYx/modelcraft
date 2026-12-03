//! kittest tests of light linking and light groups: the light's Properties controls by keyboard,
//! and the Rendering menu's linking actions through the command palette.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::stage::{LightData, LinkMode, Pass};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 1400.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn light(h: &Harness<'static, ModelApp>, id: ObjectId) -> LightData {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Light { light } => light.clone(),
        _ => panic!("not a light"),
    }
}

/// A cube, then a point light (selected).
fn cube_and_light() -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let cube = h.state().selection[0];
    palette(&mut h, "Add Point Light");
    let lamp = h.state().selection[0];
    assert_ne!(cube, lamp);
    h.run();
    (h, cube, lamp)
}

#[test]
fn a_lights_group_and_link_mode_are_set_by_keyboard_one_step_each() {
    let (mut h, _cube, lamp) = cube_and_light();
    let steps = h.state().doc.undo.len();
    // The group: type a name and leave the field with Enter.
    h.get_by_role_and_label(Role::TextInput, "Light group").focus();
    h.run();
    assert!(h.get_by_role_and_label(Role::TextInput, "Light group").is_focused());
    h.event(egui::Event::Text("key light".into()));
    h.run();
    assert_eq!(light(&h, lamp).group, "", "nothing changes while typing");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(light(&h, lamp).group, "key_light");
    assert_eq!(h.state().doc.undo.len(), steps + 1, "one undo step");
    // The link mode: open the list, choose an entry, and focus comes back to the list.
    h.get_by_role_and_label(Role::ComboBox, "Light linking").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("All but the listed objects").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(light(&h, lamp).link, LinkMode::Exclude);
    assert_eq!(h.state().doc.undo.len(), steps + 2, "one undo step");
    assert!(h.get_by_role_and_label(Role::ComboBox, "Light linking").is_focused(), "focus returns to the list");
    h.get_by_label("No objects listed yet.");
    // Undo takes back one change at a time.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert_eq!((light(&h, lamp).link, light(&h, lamp).group.as_str()), (LinkMode::All, "key_light"));
}

#[test]
fn the_selection_links_a_light_from_the_palette_and_properties_edit_its_list() {
    let (mut h, cube, lamp) = cube_and_light();
    // Without other objects selected there is nothing to link, and the status says why.
    palette(&mut h, "Keep the Light Off the Selected Objects");
    assert_eq!(light(&h, lamp).link, LinkMode::All);
    // The cube, then the light last (the active object).
    h.state_mut().selection = vec![cube, lamp];
    h.run();
    let steps = h.state().doc.undo.len();
    palette(&mut h, "Keep the Light Off the Selected Objects");
    assert_eq!((light(&h, lamp).link, light(&h, lamp).link_objects.clone()), (LinkMode::Exclude, vec![cube]));
    assert_eq!(h.state().doc.undo.len(), steps + 1);
    palette(&mut h, "Light Only the Selected Objects");
    assert_eq!(light(&h, lamp).link, LinkMode::Include);
    // The list on the light's page names the cube; its Remove button takes it out.
    let name = h.state().doc.scene.get(cube).unwrap().name.clone();
    let remove = format!("Remove {name}");
    h.get_by_role_and_label(Role::Button, &remove).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(light(&h, lamp).link_objects.is_empty());
    assert_eq!(light(&h, lamp).link, LinkMode::Include, "the mode stays");
    // Add Selected Objects puts it back.
    h.get_by_role_and_label(Role::Button, "Add Selected Objects").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(light(&h, lamp).link_objects, vec![cube]);
    palette(&mut h, "Light Every Object");
    assert_eq!((light(&h, lamp).link, light(&h, lamp).link_objects.len()), (LinkMode::All, 0));
    assert!(h.query_by_label("Add Selected Objects").is_none(), "no list when the light reaches everything");
}

#[test]
fn the_light_groups_pass_is_chosen_in_render_settings_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Render Settings");
    h.run();
    h.get_by_role_and_label(Role::Button, "Passes").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    let c = modelcraft_engine::scene::stage::RenderConfig { format: modelcraft_engine::scene::stage::OutputFormat::Exr, ..Default::default() };
    h.state_mut().run(modelcraft_engine::Command::Stage(modelcraft_engine::StageCommand::SetRenderSettings { config: c }));
    h.run();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Light groups").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.render.passes, vec![Pass::LightGroups]);
    assert!(h.get_by_role_and_label(Role::CheckBox, "Light groups").is_focused());
}
