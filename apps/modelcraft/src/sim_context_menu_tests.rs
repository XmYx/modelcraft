//! The simulation and hair entries of the object context menu, by keyboard (Shift+F10 on the
//! view, arrows and Enter): `sim_ui::context_entries` and `hair_ui::context_entries`.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::hair_ui::HairAction;
use crate::sim_ui::SimAction;
use crate::ui_tests::{harness, palette};

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

/// Every name in the view's menu: submenu names and entry labels.
fn names(h: &Harness<'static, ModelApp>) -> Vec<String> {
    crate::view_menu::groups(h.state()).into_iter().flat_map(|(name, items)| name.into_iter().chain(items.into_iter().map(|a| a.label()))).collect()
}

/// Focus the view, open its menu with Shift+F10, press Down to `label` and Enter.
fn run_from_menu(h: &mut Harness<'static, ModelApp>, label: &str) {
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    assert!(h.root().query_all(by()).find(|n| n.is_focused()).is_some_and(|n| n.accesskit_node().role() == Role::Canvas), "the view has the focus");
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "Shift+F10 opens the menu");
    let mut found = false;
    for _ in 0..80 {
        // An entry's name starts with its label; its shortcut follows.
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            found = true;
            break;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    assert!(found, "no entry {label:?} in the menu; focus is on {:?}", focused_label(h));
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn wait_for_bake(h: &mut Harness<'static, ModelApp>) {
    for _ in 0..600 {
        h.run();
        if !h.state().sim.busy() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the bake did not finish");
}

fn has_cache(h: &Harness<'static, ModelApp>, sim: ObjectId) -> bool {
    matches!(&h.state().doc.scene.get(sim).map(|o| &o.kind), Some(ObjectKind::Sim { sim }) if sim.cache.is_some())
}

#[test]
fn a_mesh_offers_to_add_a_simulation_and_a_cloth_is_baked_and_cleared_from_the_menu() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Plane");
    let plain = names(&h);
    assert!(plain.contains(&crate::tl!("Add Simulation")), "{plain:?}");
    assert!(!plain.contains(&Action::Sim(SimAction::Bake).label()), "nothing to bake yet: {plain:?}");
    palette(&mut h, "Add Cloth");
    let sim = *h.state().selection.first().expect("the simulation is selected");
    assert!(matches!(h.state().doc.scene.get(sim).unwrap().kind, ObjectKind::Sim { .. }), "{}", h.state().status);
    h.state_mut().run(modelcraft_engine::Command::Sim(modelcraft_engine::SimCommand::Set {
        id: sim,
        start_frame: Some(1.0),
        end_frame: Some(6.0),
        fps: None,
        substeps: None,
        seed: None,
        max_cache_mib: None,
    }));
    let cloth = names(&h);
    assert!(cloth.contains(&crate::tl!("Cloth")) && !cloth.contains(&crate::tl!("Add Simulation")), "{cloth:?}");
    assert!(!cloth.contains(&Action::Sim(SimAction::ClearCache).label()), "no cache yet: no dead Clear: {cloth:?}");
    run_from_menu(&mut h, &Action::Sim(SimAction::Bake).label());
    wait_for_bake(&mut h);
    assert!(has_cache(&h, sim), "Bake Simulation ran from the menu: {}", h.state().status);
    run_from_menu(&mut h, &Action::Sim(SimAction::ClearCache).label());
    assert!(!has_cache(&h, sim), "Clear Simulation Cache ran from the menu: {}", h.state().status);
}

#[test]
fn hair_is_added_and_groomed_from_the_menu_and_clear_bake_waits_for_a_bake() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    assert!(names(&h).contains(&Action::Hair(HairAction::ImportCurves).label()));
    run_from_menu(&mut h, &Action::Hair(HairAction::Add).label());
    let hair = crate::hair_ui::target_hair(h.state()).expect("Add Hair ran from the menu");
    assert_eq!(h.state().selection, vec![hair]);
    let with_hair = names(&h);
    assert!(with_hair.contains(&crate::tl!("Hair")) && !with_hair.contains(&Action::Hair(HairAction::Add).label()), "{with_hair:?}");
    assert!(!with_hair.contains(&Action::Hair(HairAction::ClearBake).label()), "not baked: no dead Clear: {with_hair:?}");
    assert!(!h.state().groom.active);
    run_from_menu(&mut h, &Action::Hair(HairAction::ToggleGroom).label());
    assert!(h.state().groom.active, "Groom with the Pointer ran from the menu: {}", h.state().status);
    // Several objects selected: neither area adds entries.
    palette(&mut h, &Action::SelectAll.label());
    let many = names(&h);
    assert!(!many.contains(&Action::Hair(HairAction::ToggleGroom).label()) && !many.contains(&crate::tl!("Add Simulation")), "{many:?}");
}
