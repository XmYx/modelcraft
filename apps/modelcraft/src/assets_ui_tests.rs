//! UI tests of the Asset Library: shown by shortcut, filtered by typing, an asset imported with
//! Enter, a material applied to the selection as one undo step.

use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use modelcraft_engine::Command;

use crate::app::PanelId;
use crate::ui_tests::{harness, palette};

const TRI: &str = "o Tri\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

fn library(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("modelcraft-assets-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("props")).unwrap();
    std::fs::write(d.join("props/table.obj"), TRI).unwrap();
    std::fs::write(d.join("props/stool.obj"), TRI).unwrap();
    std::fs::write(d.join("steel.mcmat"), b"not read until used").unwrap();
    d
}

#[test]
fn the_library_shows_by_shortcut_filters_and_imports_with_enter() {
    let dir = library("import");
    let mut h = harness();
    h.run();
    h.state_mut().assets.folders = vec![dir.clone()];
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    h.run();
    assert!(h.state().layouts.shown(h.state().workspace, PanelId::Assets));
    h.get_by_label("table, Model");
    h.get_by_label("stool, Model");
    // Typing in the search field narrows the list.
    h.get_by_label("Search assets").focus();
    h.run();
    h.event(egui::Event::Text("sto".into()));
    h.run();
    assert!(h.query_by_label("table, Model").is_none());
    let before = h.state().doc.scene.len();
    h.get_by_label("stool, Model").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().doc.scene.len() > before, "Enter imports the model");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_material_is_applied_to_the_selection_as_one_step() {
    let dir = library("material");
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.state_mut().assets.folders = vec![dir.clone()];
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::L);
    h.run();
    let id = h.state().selection[0];
    h.get_by_label("steel, Material").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let linked = h.state().doc.scene.get(id).unwrap().material.linked.clone();
    assert!(linked.is_some_and(|p| p.ends_with("steel.mcmat")));
    assert!(h.state_mut().run(Command::Undo));
    assert!(h.state().doc.scene.get(id).unwrap().material.linked.is_none());
    std::fs::remove_dir_all(&dir).ok();
}
