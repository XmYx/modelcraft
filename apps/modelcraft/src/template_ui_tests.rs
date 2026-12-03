//! Keyboard and accessibility-tree tests of the rig templates (egui_kittest).

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

fn joints(h: &Harness<'static, ModelApp>) -> usize {
    h.state().doc.scene.objects().iter().filter(|o| matches!(o.kind, ObjectKind::Joint { .. })).count()
}

#[test]
fn biped_and_quadruped_rigs_come_from_the_palette_and_key_as_one_set() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Biped Rig");
    assert_eq!(joints(&h), 26);
    assert!(h.state().status.contains("26 joints, 4 IK limbs, 5 controls"), "{}", h.state().status);
    // The top joint is selected and listed in the tree.
    let root = h.state().selection[0];
    assert_eq!(h.state().doc.scene.get(root).map(|o| o.name.as_str()), Some("Hips"));
    h.get_by_role_and_label(Role::TreeItem, "Hips");
    // Its character set keys the whole rig from the palette.
    let ctl = h.state().doc.scene.objects().iter().find(|o| o.name == "Head control").map(|o| o.id).unwrap();
    h.state_mut().selection = vec![ctl];
    palette(&mut h, "Key Character Set");
    assert!(h.state().status.contains("Character set Biped keyed"), "{}", h.state().status);
    let keyed = h.state().doc.scene.character_sets[0].members.iter().filter(|m| h.state().doc.scene.anim.curve(m.object, "translate.x").is_some()).count();
    assert_eq!(keyed, 13);
    // Undo the keys, then the rig in one step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(joints(&h), 0);
    palette(&mut h, "Add Quadruped Rig");
    assert_eq!(joints(&h), 29);
}

#[test]
fn the_views_menu_offers_the_rig_templates_when_nothing_is_selected() {
    use crate::actions::Action;
    use crate::rig_ui::RigAction;
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    let offered = |h: &Harness<'static, ModelApp>, a: RigAction| crate::view_menu::groups(h.state()).iter().any(|(_, items)| items.contains(&Action::Rig(a)));
    assert!(offered(&h, RigAction::AddBiped) && offered(&h, RigAction::AddQuadruped), "the view's menu with nothing selected has Create's rig templates");
    // With a joint selected the menu is about that joint instead.
    palette(&mut h, "Add Biped Rig");
    assert!(!offered(&h, RigAction::AddBiped));
}
