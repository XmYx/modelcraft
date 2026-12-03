//! Keys from Simulation from the keyboard (egui_kittest).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use glam::Vec3;
use modelcraft_engine::scene::{ObjectId, Transform};
use modelcraft_engine::{Command, SimCommand};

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

/// A cube dropped from three metres with a baked rigid body over frames 1..=30.
fn harness(select_sim: bool) -> (Harness<'static, ModelApp>, ObjectId, ObjectId) {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    let cube = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Crate".into()), parent: None }).unwrap().created[0];
    let t = Transform { translation: Vec3::new(0.0, 3.0, 0.0), ..Transform::default() };
    app.doc.execute(Command::SetTransform { id: cube, transform: t }).unwrap();
    let sim = app.doc.execute(Command::Sim(SimCommand::Add { mesh: cube, kind: "rigid_active".into() })).unwrap().created[0];
    app.doc
        .execute(Command::Sim(SimCommand::Set {
            id: sim,
            start_frame: Some(1.0),
            end_frame: Some(30.0),
            fps: None,
            substeps: None,
            seed: None,
            max_cache_mib: None,
        }))
        .unwrap();
    app.doc.bake_sim(sim).unwrap();
    app.select_only(if select_sim { sim } else { cube });
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    (h, cube, sim)
}

#[test]
fn the_palette_keys_the_selected_rigid_body_and_switches_its_simulation_off() {
    for select_sim in [false, true] {
        let (mut h, cube, sim) = harness(select_sim);
        palette(&mut h, "Keys from Simulation");
        assert!(h.state().status.contains("1 rigid bodies keyed"), "{}", h.state().status);
        assert_eq!(h.state().doc.scene.anim.curve(cube, "translate.y").map(|c| c.keys.len()), Some(30));
        assert!(!h.state().doc.scene.get(sim).unwrap().visible);
        // Undo by keyboard brings the simulation back.
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        h.run();
        assert!(h.state().doc.scene.get(sim).unwrap().visible);
    }
}

#[test]
fn an_object_without_a_rigid_body_reports_why() {
    let (mut h, _, _) = harness(false);
    let other = h.state_mut().doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Ball".into()), parent: None }).unwrap().created[0];
    h.state_mut().select_only(other);
    h.run();
    palette(&mut h, "Keys from Simulation");
    assert!(h.state().status.contains("no rigid-body simulation"), "{}", h.state().status);
}
