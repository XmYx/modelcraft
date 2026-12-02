//! kittest tests of the smooth cage's render levels: switched on and set in Properties by the
//! accessibility tree, one undo step each, and used by the final render's scene export.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::ObjectKind;

use crate::ui_tests::{harness, palette};

#[test]
fn own_render_levels_reach_the_render_but_not_the_viewport() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Add Smooth Cage");
    let cage = h.state().selection[0];
    assert!(matches!(h.state().doc.scene.get(cage).unwrap().kind, ObjectKind::SmoothCage { .. }));
    h.run();
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "Own render levels").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    h.get_by_role_and_label(Role::SpinButton, "Smooth cage render levels").set_value_accesskit(4.0);
    h.run();
    h.run();
    assert!(matches!(h.state().doc.scene.get(cage).unwrap().kind, ObjectKind::SmoothCage { levels: 2, render_levels: Some(4) }));
    // The viewport shows two levels; the render export subdivides four times.
    let viewport = {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, cage).mesh.triangle_count()
    };
    let s = h.state_mut();
    let cam = modelcraft_render::camera::Camera::default();
    let options = modelcraft_render::trace::ExportOptions { ground: false, ..Default::default() };
    let traced = modelcraft_render::trace::export_scene(&s.doc.scene, &mut s.doc.eval, &cam, &options).unwrap();
    assert!(traced.triangle_count() >= viewport * 16, "{} vs {viewport}", traced.triangle_count());
    // One undo takes the 4 back to the levels the checkbox started from.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(matches!(h.state().doc.scene.get(cage).unwrap().kind, ObjectKind::SmoothCage { render_levels: Some(2), .. }));
}
