//! kittest tests of the material library: saving a material into the Asset Library from the
//! palette and applying it to another object, whole, as one undo step.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use modelcraft_engine::Command;
use modelcraft_engine::formats::library::AssetKind;
use modelcraft_engine::scene::Material;

use crate::app::ModelApp;
use crate::args::Cli;

#[test]
fn a_material_saved_to_the_library_is_listed_and_applies_whole_to_another_object() {
    let dir = std::env::temp_dir().join(format!("mc-matlib-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli { asset_folder: Some(dir.clone()), ..Cli::default() });
    let cube = app.doc.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Lacquer".into()), parent: None }).unwrap().created[0];
    let ball = app.doc.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap().created[0];
    let lacquer = Material { base_color: [0.6, 0.1, 0.1, 1.0], coat: 1.0, roughness: 0.2, ..Material::default() };
    app.doc.execute(Command::SetMaterial { id: cube, material: lacquer.clone() }).unwrap();
    app.selection = vec![cube];
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text("Save Material to Library".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(dir.join("Lacquer.mcmaterial").exists(), "{}", h.state().status);
    // Saving again keeps the first file and numbers the next.
    h.state_mut().act(&ctx, crate::actions::Action::Material(crate::matgraph_ui::MatAction::SaveToLibrary));
    assert!(dir.join("Lacquer 2.mcmaterial").exists());
    let asset = h
        .state()
        .assets
        .scan
        .as_ref()
        .and_then(|s| s.assets.iter().find(|a| a.name == "Lacquer" && a.kind == AssetKind::Material).cloned())
        .expect("the library lists the saved material");
    // Applying it to the ball puts the whole material on it, as one step.
    h.state_mut().selection = vec![ball];
    let undo = h.state().doc.undo.len();
    crate::assets_ui::activate(h.state_mut(), &asset);
    assert_eq!(h.state().doc.scene.get(ball).unwrap().material, lacquer);
    assert_eq!(h.state().doc.undo.len(), undo + 1);
    let _ = std::fs::remove_dir_all(&dir);
}
