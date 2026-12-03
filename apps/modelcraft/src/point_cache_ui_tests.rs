//! Export Point Cache: Alembic and .mcpc files of the active object over the playback range.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::args::Cli;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1600.0, 1000.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app)
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn the_active_objects_points_are_written_as_alembic_or_mcpc() {
    let mut h = harness();
    h.run();
    // With nothing selected the palette action says what to select (and opens no dialog).
    h.state_mut().selection.clear();
    palette(&mut h, "Export Point Cache");
    assert!(h.state().status.contains("Select the object"), "{}", h.state().status);
    palette(&mut h, "Add Cube");
    let id = h.state().selection[0];
    for (frame, value) in [(0.0, 0.0), (10.0, 3.0)] {
        assert!(h.state_mut().run(Command::Anim(AnimCommand::SetKey { id, path: "translate.y".into(), frame: Some(frame), value: Some(value) })));
    }
    let dir = std::env::temp_dir().join(format!("mc-pointcache-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["cache.abc", "cache.mcpc"] {
        let path = dir.join(name);
        crate::anim_ui::export_point_cache(h.state_mut(), &path);
        assert!(h.state().status.contains("Point cache written"), "{}", h.state().status);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 100, "{name}: {} bytes", bytes.len());
    }
    // The Alembic file starts with the Ogawa signature.
    assert_eq!(&std::fs::read(dir.join("cache.abc")).unwrap()[..5], b"Ogawa");
    let _ = std::fs::remove_dir_all(&dir);
}
