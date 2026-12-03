//! kittest test of a deformer inside a group: the "Deform every mesh in the group" checkbox is
//! named, toggles from the keyboard and is one undo step.

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::ObjectKind;

use crate::app::ModelApp;
use crate::args::Cli;

#[test]
fn the_whole_group_checkbox_toggles_by_keyboard_as_one_undo_step() {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let g = app.doc.execute(Command::AddGroup { name: Some("Rods".into()) }).unwrap().created[0];
    let rod = app.doc.execute(Command::AddPrimitive { kind: "cylinder".into(), name: None, parent: Some(g) }).unwrap().created[0];
    let bend = app.doc.execute(Command::AddDeformer { kind: "bend".into(), target: g }).unwrap().created[0];
    app.selection = vec![bend];
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    let whole = |h: &Harness<'static, ModelApp>| match &h.state().doc.scene.get(bend).unwrap().kind {
        ObjectKind::Deformer { limits, .. } => limits.whole_group,
        k => panic!("not a deformer: {k:?}"),
    };
    assert!(whole(&h), "added to a group, it reaches the group");
    let mesh = |h: &mut Harness<'static, ModelApp>| {
        let s = h.state_mut();
        s.doc.eval.evaluate(&s.doc.scene, rod).mesh.positions().to_vec()
    };
    let bent = mesh(&mut h);
    let undo = h.state().doc.undo.len();
    h.get_by_role_and_label(Role::CheckBox, "Deform every mesh in the group").focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    h.run();
    assert!(!whole(&h));
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    assert_ne!(bent, mesh(&mut h), "off, the rod is no longer bent");
}
