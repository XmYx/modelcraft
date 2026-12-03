//! The view triad as a navigation aid, driven by keyboard: its axis ends turn the view to look
//! along that axis, the centre goes back to a perspective view (`nav_triad`).

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_render::ViewPreset;

use crate::app::ModelApp;
use crate::nav_triad::Side;
use crate::ui_tests::harness;

fn press(h: &mut Harness<'static, ModelApp>, name: &str) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

#[test]
fn the_triad_turns_the_view_to_each_side_and_back_by_keyboard() {
    let mut h = harness();
    h.run();
    let i = h.state().active_view.min(3);
    press(&mut h, &Side::PosY.label());
    assert_eq!(h.state().views[i].preset, ViewPreset::Top, "from the top");
    press(&mut h, &Side::NegZ.label());
    let back = h.state().views[i].camera.back();
    assert!(back.z < -0.99, "from the back: the eye sits on −Z: {back:?}");
    assert_eq!(h.state().status, Side::NegZ.label(), "said in the status bar");
    press(&mut h, "Perspective view");
    assert_eq!(h.state().views[i].preset, ViewPreset::Perspective);
}
