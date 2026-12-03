//! Retarget Motion to Selected Skeleton from the keyboard (egui_kittest).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{AnimCommand, Command, RigCommand};

use crate::app::ModelApp;
use crate::args::Cli;

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

fn chain(app: &mut ModelApp, x: f32, names: [&str; 2]) -> [ObjectId; 2] {
    let a =
        app.doc.execute(Command::Rig(RigCommand::AddJoint { parent: None, position: Some([x, 0.0, 0.0]), name: Some(names[0].into()) })).unwrap().created[0];
    let b =
        app.doc.execute(Command::Rig(RigCommand::AddJoint { parent: Some(a), position: Some([x, 1.0, 0.0]), name: Some(names[1].into()) })).unwrap().created[0];
    [a, b]
}

#[test]
fn the_palette_retargets_from_the_first_selected_skeleton_to_the_active_one() {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let src = chain(&mut app, 0.0, ["Spine", "Neck"]);
    let dst = chain(&mut app, 4.0, ["b:spine", "b:neck"]);
    app.doc.execute(Command::Anim(AnimCommand::SetKey { id: src[1], path: "rotate.x".into(), frame: Some(10.0), value: Some(45.0) })).unwrap();
    app.doc.execute(Command::Anim(AnimCommand::SetKey { id: src[1], path: "rotate.x".into(), frame: Some(0.0), value: Some(0.0) })).unwrap();
    // A child joint of each is enough: the action walks up to the top joints.
    app.select_only(src[1]);
    app.selection.push(dst[1]);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    palette(&mut h, "Retarget Motion to Selected Skeleton");
    assert!(h.state().status.contains("2 joints paired"), "{}", h.state().status);
    assert!(h.state().doc.scene.anim.curve(dst[1], "rotate.x").is_some());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.run();
    assert!(h.state().doc.scene.anim.curve(dst[1], "rotate.x").is_none());
}

#[test]
fn one_skeleton_alone_says_what_to_select() {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let src = chain(&mut app, 0.0, ["Spine", "Neck"]);
    app.select_only(src[1]);
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    palette(&mut h, "Retarget Motion to Selected Skeleton");
    assert!(h.state().status.contains("Select a joint of the moving skeleton"), "{}", h.state().status);
}
