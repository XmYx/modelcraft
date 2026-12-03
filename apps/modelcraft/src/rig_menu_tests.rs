//! The rig and animation entries of the object menu, reached by keyboard (Shift+F10 on the
//! view): they appear only for selections they apply to and run the same actions as the palette.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable, by};
use modelcraft_engine::scene::ObjectKind;
use modelcraft_engine::{AnimCommand, Command};

use crate::actions::Action;
use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::rig_ui::RigAction;
use crate::ui_tests::{harness, palette};

fn focused_label(h: &Harness<'static, ModelApp>) -> Option<String> {
    h.root().query_all(by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label())
}

fn open_menu(h: &mut Harness<'static, ModelApp>) {
    h.get_by_label_contains("Viewport, Perspective").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    h.run();
}

/// Press Down until the focused entry starts with `label`; `false` when the menu has no such entry.
fn down_to(h: &mut Harness<'static, ModelApp>, label: &str) -> bool {
    for _ in 0..60 {
        if focused_label(h).is_some_and(|l| l.starts_with(label)) {
            return true;
        }
        h.key_press(Key::ArrowDown);
        h.run();
    }
    false
}

#[test]
fn a_joint_menu_has_the_rig_tools_and_runs_them() {
    let mut h = harness();
    h.run();
    h.state_mut().selection.clear();
    for _ in 0..3 {
        h.key_press(Key::J);
        h.run();
    }
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddSplineIk).label()), "spline IK is offered for a joint");
    // Add IK from the menu: it makes a goal and an IK constraint.
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Rig(RigAction::AddIk).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.constraints.list().len(), 1, "IK added from the menu");
}

#[test]
fn a_cube_menu_keys_it_and_offers_ghosts_only_once_it_moves() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Anim(AnimAction::Ghosts).label()), "a still cube has no ghosts entry");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(!down_to(&mut h, &Action::Rig(RigAction::AddIk).label()), "no joint tools for a cube");
    h.key_press(Key::Escape);
    h.run();
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::KeyTransform).label()));
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.curve(id, "translate.x").is_some(), "keyed from the menu");
    assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.x".into(), frame: Some(10.0), value: Some(2.0) })));
    assert_eq!(h.state().selection, vec![id], "the menu closed and kept the selection");
    open_menu(&mut h);
    assert!(down_to(&mut h, &Action::Anim(AnimAction::Ghosts).label()), "a moving cube has ghosts");
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().anim.ghosts);
    assert!(matches!(h.state().doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. })));
}
