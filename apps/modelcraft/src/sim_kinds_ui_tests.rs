//! Keyboard and accessibility-tree tests of liquids, ropes, smoke, fire and particle colours in
//! the Simulation panel (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::simulation::SimKind;
use modelcraft_engine::simulation::particles::ColorBy;

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

fn kind(h: &Harness<'static, ModelApp>, id: ObjectId) -> SimKind {
    match &h.state().doc.scene.get(id).unwrap().kind {
        ObjectKind::Sim { sim } => sim.kind.clone(),
        _ => panic!("not a simulation"),
    }
}

/// Add `object`, then the simulation `action` on it from the palette, and show the panel.
fn add(object: &str, action: &str) -> (Harness<'static, ModelApp>, ObjectId) {
    let mut h = harness();
    h.run();
    palette(&mut h, object);
    palette(&mut h, action);
    let sim = *h.state().selection.first().expect("the simulation is selected");
    assert!(matches!(h.state().doc.scene.get(sim).unwrap().kind, ObjectKind::Sim { .. }), "{}", h.state().status);
    palette(&mut h, "Simulation Panel");
    h.run();
    (h, sim)
}

/// Focus a check box and press Space.
fn toggle(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
}

#[test]
fn a_liquid_is_added_from_the_palette_and_its_settings_are_named_and_undone() {
    let (mut h, sim) = add("Add Cube", "Add Liquid");
    let SimKind::Liquid(before) = kind(&h, sim) else { panic!("not a liquid") };
    h.get_by_role_and_label(Role::ComboBox, "Liquid comes from");
    for name in ["Particle spacing", "Most particles", "Viscosity", "Swirl", "Iterations per substep", "Domain size"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::CheckBox, "Ground plane");
    h.get_by_role_and_label(Role::Button, "Bake Simulation");
    // Space on the named check box switches the surface; one undo step takes it back.
    toggle(&mut h, "Show as a surface");
    let SimKind::Liquid(after) = kind(&h, sim) else { panic!("not a liquid") };
    assert_eq!(after.surface, !before.surface);
    h.get_by_role_and_label(Role::SpinButton, "Viscosity").set_value_accesskit(0.25);
    h.run();
    h.run();
    let SimKind::Liquid(l) = kind(&h, sim) else { panic!("not a liquid") };
    assert_eq!(l.viscosity, 0.25);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    let SimKind::Liquid(l) = kind(&h, sim) else { panic!("not a liquid") };
    assert_eq!((l.surface, l.viscosity), (before.surface, before.viscosity));
}

#[test]
fn a_rope_is_added_to_a_spline_and_its_settings_are_named() {
    let (mut h, sim) = add("Add Arc Spline", "Add Rope");
    let SimKind::Rope(before) = kind(&h, sim) else { panic!("not a rope") };
    for name in ["Stretch stiffness", "Bend stiffness", "Damping", "Thickness", "Friction", "Gravity Y"] {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::CheckBox, "Pin the end");
    toggle(&mut h, "Pin the start");
    let SimKind::Rope(r) = kind(&h, sim) else { panic!("not a rope") };
    assert_eq!(r.pin_start, !before.pin_start);
    h.get_by_role_and_label(Role::SpinButton, "Thickness").set_value_accesskit(0.05);
    h.run();
    h.run();
    let SimKind::Rope(r) = kind(&h, sim) else { panic!("not a rope") };
    assert_eq!(r.thickness, 0.05);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    let SimKind::Rope(r) = kind(&h, sim) else { panic!("not a rope") };
    assert_eq!(r.thickness, before.thickness);
}

#[test]
fn smoke_and_fire_are_added_from_the_palette_and_their_settings_are_named() {
    let (mut h, smoke) = add("Add Cube", "Add Smoke");
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert_eq!(s.fuel_rate, 0.0, "smoke burns no fuel");
    for name in
        ["Grid resolution", "Smoke rate", "Heat rate", "Fuel rate (fire)", "Buoyancy", "Swirl", "Cooling", "Pressure iterations", "Render density", "Glow"]
    {
        h.get_by_role_and_label(Role::SpinButton, name);
    }
    h.get_by_role_and_label(Role::SpinButton, "Smoke rate").set_value_accesskit(2.0);
    h.run();
    h.run();
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert_eq!(s.smoke_rate, 2.0);
    // How the smoke renders: its density and the glow of its flames.
    h.get_by_role_and_label(Role::SpinButton, "Render density").set_value_accesskit(35.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Glow").set_value_accesskit(9.0);
    h.run();
    h.run();
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert_eq!((s.render_density, s.glow), (35.0, 9.0));
    // A jet: the source blows sideways into room set ahead of it, out through open sides.
    h.get_by_role_and_label(Role::SpinButton, "Jet X").set_value_accesskit(14.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Domain offset X").set_value_accesskit(0.4);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Scatter direction").set_value_accesskit(0.5);
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Open sides").click();
    h.run();
    h.run();
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert_eq!((s.emit_velocity, s.domain_offset[0], s.anisotropy, s.open_sides), ([14.0, 0.0, 0.0], 0.4, 0.5, true));
    // The physical settings of a world-size plume come with the GPU solver and go with it.
    assert!(h.query_by_role_and_label(Role::CheckBox, "World-size plume (metres and kelvin)").is_none());
    toggle(&mut h, "GPU solver");
    toggle(&mut h, "World-size plume (metres and kelvin)");
    h.get_by_role_and_label(Role::SpinButton, "Eddy size (m)").set_value_accesskit(9.0);
    h.run();
    h.run();
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert_eq!(s.plume.expect("a plume").turbulence_size, 9.0);
    // Fuel makes it a fire in kelvin, whose motion can be kept and whose light can be turned off.
    toggle(&mut h, "Burning fuel");
    toggle(&mut h, "Keep motion for blur");
    toggle(&mut h, "Flame lights the scene");
    h.get_by_role_and_label(Role::SpinButton, "Hottest (K)").set_value_accesskit(1800.0);
    h.run();
    h.run();
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    let p = s.plume.expect("a plume");
    assert!(p.keep_motion && !s.lights && p.fire.is_some_and(|f| f.hottest == 1800.0));
    toggle(&mut h, "GPU solver");
    let SimKind::Smoke(s) = kind(&h, smoke) else { panic!("not smoke") };
    assert!(s.plume.is_none(), "the classic solver has no plume");
    // A mesh holds one simulation: on the same cube, Add Fire says so; on a new cube it adds fire.
    palette(&mut h, "Add Fire");
    assert_eq!(h.state().selection, vec![smoke], "{}", h.state().status);
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Fire");
    let fire = *h.state().selection.first().expect("the fire is selected");
    assert_ne!(fire, smoke);
    let SimKind::Smoke(f) = kind(&h, fire) else { panic!("not fire") };
    assert!(f.fuel_rate > 0.0, "fire burns fuel");
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Burn rate");
    h.get_by_role_and_label(Role::SpinButton, "Ignition heat");
}

#[test]
fn particles_are_coloured_by_age_from_a_named_combo_box() {
    let (mut h, sim) = add("Add Cube", "Add Particles");
    let SimKind::Particles(p) = kind(&h, sim) else { panic!("not particles") };
    assert_eq!(p.color_by, ColorBy::None);
    h.get_by_role_and_label(Role::SpinButton, "Size at death");
    // Open the combo box by keyboard and pick Age.
    h.get_by_role_and_label(Role::ComboBox, "Colour by").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Age").click();
    h.run();
    let SimKind::Particles(p) = kind(&h, sim) else { panic!("not particles") };
    assert_eq!(p.color_by, ColorBy::Age);
    // The colours appear: each is a control named like its visible label.
    h.run();
    for name in ["Start colour", "End colour"] {
        assert!(h.query_all_by_label(name).any(|n| n.accesskit_node().role() != Role::Label), "{name} is a control");
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    let SimKind::Particles(p) = kind(&h, sim) else { panic!("not particles") };
    assert_eq!(p.color_by, ColorBy::None);
}

#[test]
fn cloth_tearing_is_a_named_check_box_and_its_stretch_is_typed_and_undone() {
    let (mut h, sim) = add("Add Plane", "Add Cloth");
    let tear = |h: &Harness<'static, ModelApp>| match kind(h, sim) {
        SimKind::Cloth(c) => c.tear,
        other => panic!("not cloth: {other:?}"),
    };
    assert_eq!(tear(&h), 0.0);
    // The stretch field shows only while tearing is on.
    assert!(h.query_by_role_and_label(Role::SpinButton, "Tears at stretch").is_none());
    toggle(&mut h, "Tearing");
    assert_eq!(tear(&h), 2.0, "{}", h.state().status);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Tears at stretch").set_value_accesskit(1.5);
    h.run();
    h.run();
    assert_eq!(tear(&h), 1.5);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(tear(&h), 2.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(tear(&h), 0.0);
}

#[test]
fn pushes_rigid_bodies_is_a_named_check_box_shown_while_the_cloth_collides() {
    let (mut h, sim) = add("Add Plane", "Add Cloth");
    let cloth = |h: &Harness<'static, ModelApp>| match kind(h, sim) {
        SimKind::Cloth(c) => (c.collide, c.push),
        other => panic!("not cloth: {other:?}"),
    };
    assert_eq!(cloth(&h), (true, false));
    toggle(&mut h, "Pushes rigid bodies");
    assert_eq!(cloth(&h), (true, true), "{}", h.state().status);
    // A cloth that collides with nothing pushes nothing: the box goes away with collisions.
    toggle(&mut h, "Collide with other objects");
    assert_eq!(cloth(&h), (false, true));
    assert!(h.query_by_role_and_label(Role::CheckBox, "Pushes rigid bodies").is_none());
    for expected in [(true, true), (true, false)] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(cloth(&h), expected);
    }
}

#[test]
fn every_new_kind_is_in_the_simulation_actions() {
    use crate::sim_ui::SimAction;
    for a in [SimAction::AddLiquid, SimAction::AddRope, SimAction::AddSmoke, SimAction::AddFire] {
        assert!(SimAction::ALL.contains(&a));
    }
}

#[test]
fn particle_trails_are_set_from_named_spin_buttons() {
    let (mut h, sim) = add("Add Cube", "Add Particles");
    let trail = |h: &Harness<'static, ModelApp>| match kind(h, sim) {
        SimKind::Particles(p) => (p.trail_frames, p.trail_width),
        other => panic!("not particles: {other:?}"),
    };
    assert_eq!(trail(&h).0, 0, "no trails by default");
    h.get_by_role_and_label(Role::SpinButton, "Trail length (frames)").set_value_accesskit(12.0);
    h.run();
    h.get_by_role_and_label(Role::SpinButton, "Trail width").set_value_accesskit(0.8);
    h.run();
    h.run();
    let (frames, width) = trail(&h);
    assert_eq!(frames, 12, "{}", h.state().status);
    assert!((width - 0.8).abs() < 1e-6, "{width}");
}

#[test]
fn particles_hit_each_other_from_a_named_check_box_and_undo() {
    let (mut h, sim) = add("Add Cube", "Add Particles");
    let hits = |h: &Harness<'static, ModelApp>| match kind(h, sim) {
        SimKind::Particles(p) => p.self_collide,
        other => panic!("not particles: {other:?}"),
    };
    assert!(!hits(&h), "off by default");
    toggle(&mut h, "Particles hit each other");
    assert!(hits(&h), "{}", h.state().status);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!hits(&h));
}

#[test]
fn particles_are_drawn_as_cards_from_a_named_check_box() {
    let (mut h, sim) = add("Add Cube", "Add Particles");
    let cards = |h: &Harness<'static, ModelApp>| match kind(h, sim) {
        SimKind::Particles(p) => p.sprites,
        other => panic!("not particles: {other:?}"),
    };
    assert!(!cards(&h), "spheres by default");
    toggle(&mut h, "Draw as cards facing the camera");
    assert!(cards(&h), "{}", h.state().status);
    assert!(h.state().doc.scene.draws_cards(sim));
}
