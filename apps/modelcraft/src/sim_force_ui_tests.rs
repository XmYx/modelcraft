//! Keyboard and accessibility-tree tests of force objects in the Simulation panel (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::forces::{ForceKind, ForceSettings};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn force(h: &Harness<'static, ModelApp>, id: ObjectId) -> ForceSettings {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Sim { sim } => match &sim.kind {
            SimKind::Force(f) => *f,
            other => panic!("not a force: {other:?}"),
        },
        _ => panic!("not a simulation"),
    }
}

#[test]
fn a_wind_force_is_added_from_the_palette_edited_by_name_and_drawn() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Wind Force");
    let wind = *h.state().selection.first().expect("the new force is selected");
    assert_eq!(force(&h, wind).kind, ForceKind::Wind);
    assert!(h.state().status.starts_with("Force added"), "{}", h.state().status);
    h.get_by_role_and_label(Role::TreeItem, "Wind");
    // The viewport draws it: an arrow pair along +X.
    assert!(!crate::sim_ui::force_lines(h.state()).is_empty());
    palette(&mut h, "Simulation Panel");
    h.run();
    // Every setting is named.
    h.get_by_role_and_label(Role::ComboBox, "Force");
    for name in ["Wind speed", "Falloff radius (0: everywhere)", "Gusts", "Feature size", "Change speed"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    for name in ["Acts on particles", "Acts on cloth", "Acts on hair", "Acts on rigid bodies"] {
        h.get_by_role_and_label(Role::CheckBox, name);
    }
    // A force has nothing to bake.
    assert!(h.query_by_role_and_label(Role::Button, "Bake Simulation").is_none());
    // Typing a speed is one command; the keyboard undoes it.
    h.get_by_role_and_label(Role::SpinButton, "Wind speed").set_value_accesskit(12.0);
    h.run();
    h.run();
    assert_eq!(force(&h, wind).strength, 12.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(force(&h, wind).strength, ForceSettings::new(ForceKind::Wind).strength);
    // Leaving out cloth is a check box.
    h.get_by_role_and_label(Role::CheckBox, "Acts on cloth").click();
    h.run();
    assert!(!force(&h, wind).affects.cloth);
}

#[test]
fn every_force_kind_is_in_the_palette_and_the_menu() {
    let mut h = harness();
    h.run();
    for (k, text) in [
        (ForceKind::Gravity, "Add Gravity Force"),
        (ForceKind::Turbulence, "Add Turbulence Force"),
        (ForceKind::Vortex, "Add Vortex Force"),
        (ForceKind::Attract, "Add Attractor Force"),
        (ForceKind::Drag, "Add Drag Force"),
    ] {
        let n = h.state().doc.scene.len();
        palette(&mut h, text);
        assert_eq!(h.state().doc.scene.len(), n + 1, "{text}: {}", h.state().status);
        let id = *h.state().selection.first().unwrap();
        assert_eq!(force(&h, id).kind, k);
        assert!(crate::sim_ui::SimAction::ALL.contains(&crate::sim_ui::SimAction::AddForce(k)));
    }
    assert!(!crate::sim_ui::force_lines(h.state()).is_empty());
}

#[test]
fn a_force_strength_has_a_key_marker_that_keys_it_from_the_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Wind Force");
    let wind = *h.state().selection.first().expect("the new force is selected");
    palette(&mut h, "Simulation Panel");
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::Button, "Wind speed key").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.curve(wind, "force.strength").is_some(), "{}", h.state().status);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
}
