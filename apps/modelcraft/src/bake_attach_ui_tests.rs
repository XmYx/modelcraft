//! kittest test of attaching baked maps to the target's material.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_bake::MapKind;
use modelcraft_engine::Command;
use modelcraft_engine::scene::Primitive;
use modelcraft_engine::scene::matgraph::NodeKind;

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> (Harness<'static, ModelApp>, modelcraft_engine::scene::ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Dense".into()), parent: None }).unwrap();
    let low = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Low".into()), parent: None }).unwrap().created[0];
    app.doc.execute(Command::SetPrimitive { id: low, primitive: Primitive::Sphere { radius: 1.0, segments: 8, rings: 4 } }).unwrap();
    app.selection = vec![low];
    (
        Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(egui::vec2(1500.0, 950.0))
            .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app),
        low,
    )
}

/// Runs a command from the palette. A bake in the background keeps repainting (its progress), so
/// each step runs a fixed number of frames: `run` waits for the window to stop repainting and gives
/// up on a loaded machine.
fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    h.event(egui::Event::Text(text.to_string()));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn wait(h: &mut Harness<'static, ModelApp>) {
    for _ in 0..3000 {
        h.step();
        if !h.state().bake.busy() {
            h.step();
            h.step();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the bake did not finish: {}", h.state().bake.state);
}

#[test]
fn a_bake_with_attach_puts_the_maps_on_the_targets_material_in_one_undo_step() {
    let dir = std::env::temp_dir().join(format!("mc-bake-attach-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut h, low) = harness();
    h.run_steps(3);
    palette(&mut h, "Bake Maps");
    // The checkbox is in the window, by name.
    h.get_by_role_and_label(Role::CheckBox, "Attach the maps to the target's material").click();
    h.run_steps(3);
    assert!(h.state().bake.attach);
    {
        let b = &mut h.state_mut().bake;
        b.options.width = 24;
        b.options.height = 24;
        b.options.rays = 4;
        b.options.cage = 0.2;
        b.options.distance = 0.2;
        b.options.maps = vec![MapKind::Normal, MapKind::Occlusion, MapKind::Colour];
        b.prefix = dir.join("rock").display().to_string();
    }
    let undo = h.state().doc.undo.len();
    palette(&mut h, "Bake Maps Now");
    wait(&mut h);
    assert!(h.state().bake.state.contains("on the target's material"), "{}", h.state().bake.state);
    // Data maps were written as EXR (their values as baked), colour as PNG.
    for (map, ext) in [("normal", "exr"), ("occlusion", "exr"), ("colour", "png")] {
        assert!(dir.join(format!("rock_{map}.{ext}")).is_file(), "{map}");
    }
    let g = h.state().doc.scene.get(low).unwrap().material.graph.clone().expect("a graph");
    let surface = g.surface().unwrap();
    let linked = |port: usize| surface.inputs.get(port).copied().flatten().and_then(|n| g.get(n)).map(|n| n.kind.clone());
    assert!(matches!(linked(4), Some(NodeKind::Image { path }) if path.ends_with("rock_normal.exr")));
    assert!(matches!(linked(0), Some(NodeKind::Mix { .. })), "colour times occlusion");
    assert_eq!(h.state().doc.undo.len(), undo + 1, "one undo step");
    h.state_mut().run(Command::Undo);
    h.run_steps(3);
    assert!(h.state().doc.scene.get(low).unwrap().material.graph.is_none());
    let _ = std::fs::remove_dir_all(dir);
}
