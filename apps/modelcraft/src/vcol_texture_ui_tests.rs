//! kittest test of vertex colours to a texture and back.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;
use modelcraft_engine::scene::StepOp;

use crate::app::ModelApp;
use crate::args::Cli;

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn vertex_colours_go_out_as_a_picture_and_come_back_as_one_undo_step() {
    let dir = std::env::temp_dir().join(format!("mc-vcol-tex-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let id = app.doc.execute(Command::AddPrimitive { kind: "plane".into(), name: Some("Card".into()), parent: None }).unwrap().created[0];
    app.selection = vec![id];
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    // Without vertex colours there is nothing to write.
    h.state_mut().bake.prefix = dir.join("card").display().to_string();
    palette(&mut h, "Vertex Colours to Texture");
    assert!(h.state().bake.state.contains("no vertex colours"), "{}", h.state().bake.state);
    // Paint it red, write the picture.
    h.state_mut().run(Command::AddStep { id, op: StepOp::FillColor { color: [1.0, 0.0, 0.0, 1.0], verts: vec![] } });
    {
        let b = &mut h.state_mut().bake;
        b.options.width = 32;
        b.options.height = 32;
    }
    palette(&mut h, "Vertex Colours to Texture");
    let png = dir.join("card_vertex_colour.png");
    assert!(png.is_file(), "{}", h.state().bake.state);
    // Paint it blue, then read the red picture back: one undo step, red again.
    h.state_mut().run(Command::AddStep { id, op: StepOp::FillColor { color: [0.0, 0.0, 1.0, 1.0], verts: vec![] } });
    let undo = h.state().doc.undo.len();
    assert!(crate::bake_ui::texture_to_vertex_colours(h.state_mut(), &png), "{}", h.state().bake.state);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let m = {
        let s = h.state_mut();
        let d = &mut s.doc;
        d.eval.evaluate(&d.scene, id).mesh
    };
    assert!(m.corner_colors().iter().all(|c| c[0] > 0.95 && c[2] < 0.05), "the picture's red came back");
    // A file that is not a picture changes nothing.
    let bad = dir.join("bad.png");
    std::fs::write(&bad, b"no").unwrap();
    let undo = h.state().doc.undo.len();
    assert!(!crate::bake_ui::texture_to_vertex_colours(h.state_mut(), &bad));
    assert_eq!(h.state().doc.undo.len(), undo);
    // Both are commands in the palette.
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Texture to Vertex".into()));
    h.run();
    h.get_by_label_contains("Texture to Vertex Colours…");
    let _ = std::fs::remove_dir_all(dir);
}
