//! Live detail's controls by keyboard (egui_kittest): the "Collapse short edges" toggle, and
//! "Collapse to This Level" when detail levels keep live detail off.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};

use crate::ui_tests::{harness, palette};

#[test]
fn collapse_short_edges_and_collapse_to_this_level_by_keyboard() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Quad sphere");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run();
    let id = h.state().selection[0];
    h.key_press_modifiers(Modifiers::SHIFT, Key::L);
    h.run();
    assert!(h.state().brush.live_detail.is_some());
    // On by default: a checkbox named by its label, toggled with Space.
    let boxed = h.get_by_role_and_label(Role::CheckBox, "Collapse short edges");
    assert_eq!(boxed.accesskit_node().toggled(), Some(Toggled::True));
    assert!(h.state().brush.live_collapse);
    boxed.focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    assert!(!h.state().brush.live_collapse);
    assert_eq!(h.get_by_role_and_label(Role::CheckBox, "Collapse short edges").accesskit_node().toggled(), Some(Toggled::False));
    h.key_press(Key::Space);
    h.run();
    assert!(h.state().brush.live_collapse);
    // A finer detail level keeps live detail off: the panel says why and offers the one action.
    palette(&mut h, "Detail Level Up");
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 1);
    assert!(h.state().doc.live_detail_blocked(id).is_some());
    h.get_by_label_contains("live detail needs a single detail level");
    let button = h.get_by_role_and_label(Role::Button, "Collapse to This Level");
    button.focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let layer = h.state().doc.sculpt_layer(id).unwrap();
    assert_eq!((layer.level, layer.finer.len()), (0, 0));
    assert!(layer.topology.is_some(), "the level shown is now the mesh being sculpted");
    assert!(h.state().doc.live_detail_blocked(id).is_none());
    assert!(h.state().doc.sculpt.is_some(), "sculpting carries on");
    // One undo brings the levels back.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().doc.sculpt_layer(id).unwrap().level, 1);
}
