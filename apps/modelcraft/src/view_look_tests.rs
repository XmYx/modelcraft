//! kittest test of a view's Look, chosen from its Display menu by keyboard; it changes only that
//! view.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use modelcraft_render::gpu::Look;

use crate::ui_tests::harness;

#[test]
fn a_views_look_is_chosen_from_its_display_menu() {
    let mut h = harness();
    h.run();
    assert_eq!(h.state().views[0].options.look, Look::Studio);
    h.get_by_label("Display menu of the Perspective view").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label("Look").click();
    h.run();
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Clay").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().views[0].options.look, Look::Clay);
    assert!(h.state().views[1..].iter().all(|v| v.options.look == Look::Studio), "other views keep theirs");
}
