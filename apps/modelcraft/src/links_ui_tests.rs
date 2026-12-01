//! UI tests of file references: reload by shortcut, proxies and make local from the command
//! palette, and the Reference section's nodes in Properties.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use modelcraft_engine::scene::links::Proxy;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, LinkCommand};

use crate::app::ModelApp;
use crate::ui_tests::{harness, palette};

const TRI: &str = "o Tri\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
const TWO: &str = "o A\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no B\nv 0 0 4\nv 1 0 4\nv 0 1 4\nf 4 5 6\n";

fn meshes(h: &Harness<'static, ModelApp>, root: ObjectId) -> usize {
    let s = &h.state().doc.scene;
    s.subtree(root).into_iter().filter(|&c| c != root && matches!(s.get(c).unwrap().kind, ObjectKind::Mesh { .. })).count()
}

/// A reference to an OBJ in a temporary folder, selected.
fn referenced(name: &str) -> (Harness<'static, ModelApp>, std::path::PathBuf, ObjectId) {
    let dir = std::env::temp_dir().join(format!("modelcraft-links-ui-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("part.obj");
    std::fs::write(&file, TRI).unwrap();
    let mut h = harness();
    h.run();
    assert!(h.state_mut().run(Command::Link(LinkCommand::Add { path: file.display().to_string(), parent: None, up: Default::default(), scale: None })));
    h.run();
    let root = h.state().selection[0];
    assert!(h.state().doc.scene.get(root).unwrap().link.is_some());
    (h, file, root)
}

#[test]
fn reload_by_shortcut_reads_a_changed_file() {
    let (mut h, file, root) = referenced("reload");
    assert_eq!(meshes(&h, root), 1);
    std::fs::write(&file, TWO).unwrap();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::R);
    h.run();
    assert_eq!(meshes(&h, root), 2);
    std::fs::remove_dir_all(file.parent().unwrap()).ok();
}

#[test]
fn proxies_and_make_local_from_the_palette() {
    let (mut h, file, root) = referenced("palette");
    palette(&mut h, "Unload Reference");
    assert_eq!(h.state().doc.scene.get(root).unwrap().link.as_ref().unwrap().proxy, Proxy::Unloaded);
    palette(&mut h, "Show Reference as Boxes");
    assert_eq!(h.state().doc.scene.get(root).unwrap().link.as_ref().unwrap().proxy, Proxy::Boxes);
    assert_eq!(meshes(&h, root), 1);
    palette(&mut h, "Show Reference in Full");
    assert_eq!(h.state().doc.scene.get(root).unwrap().link.as_ref().unwrap().proxy, Proxy::Full);
    palette(&mut h, "Make Reference Local");
    assert!(h.state().doc.scene.get(root).unwrap().link.is_none());
    std::fs::remove_dir_all(file.parent().unwrap()).ok();
}

#[test]
fn the_reference_section_names_its_file_and_proxy() {
    let (mut h, file, _root) = referenced("tree");
    h.run();
    let path = file.display().to_string();
    // The file is published as the text of a label node, named "Referenced file: …".
    assert!(h.query_all(egui_kittest::kittest::by().value(&path).include_labels()).any(|n| format!("{n:?}").contains("Referenced file: ")));
    h.get_by_label("Proxy: Full");
    h.get_by_label("Reload");
    std::fs::remove_dir_all(file.parent().unwrap()).ok();
}
