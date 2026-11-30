//! File references: add, reload on change, proxies, make local, missing files, projects as
//! sources, locking, undo and saving.

use std::path::PathBuf;

use glam::Vec3;
use modelcraft_scene::links::Proxy;
use modelcraft_scene::organize::{DisplayMode, TagKind};
use modelcraft_scene::{ObjectId, ObjectKind, Transform};

use crate::links::LinkCommand as L;
use crate::{Command, Document};

const TRI: &str = "o Tri\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
const TWO: &str = "o A\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no B\nv 0 0 4\nv 1 0 4\nv 0 1 4\nf 4 5 6\n";

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("modelcraft-links-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn add(d: &mut Document, path: &std::path::Path) -> ObjectId {
    d.execute(Command::Link(L::Add { path: path.display().to_string(), parent: None, up: Default::default(), scale: None, follow: false })).unwrap().created[0]
}

fn contents(d: &Document, root: ObjectId) -> Vec<ObjectId> {
    d.scene.subtree(root).into_iter().filter(|&c| c != root).collect()
}

fn meshes(d: &Document, root: ObjectId) -> usize {
    contents(d, root).iter().filter(|&&c| matches!(d.scene.get(c).unwrap().kind, ObjectKind::Mesh { .. })).count()
}

#[test]
fn a_reference_brings_in_a_file_locked_and_reloads_only_when_it_changed() {
    let t = dir("reload");
    let file = t.join("part.obj");
    std::fs::write(&file, TRI).unwrap();
    let mut d = Document::new();
    let root = add(&mut d, &file);
    assert_eq!(d.scene.get(root).unwrap().name, "part");
    assert!(d.scene.get(root).unwrap().link.is_some());
    assert_eq!(meshes(&d, root), 1);
    // The contents belong to the file: edits are refused.
    let child = contents(&d, root)[0];
    assert!(d.scene.is_locked(child));
    let moved = Transform { translation: Vec3::X, ..Default::default() };
    assert!(d.execute(Command::SetTransform { id: child, transform: moved }).is_err());
    // The reference itself can be placed.
    d.execute(Command::SetTransform { id: root, transform: moved }).unwrap();
    // Nothing changed: nothing is read into the scene.
    let out = d.execute(Command::Link(L::Reload { ids: vec![], force: false })).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("up to date")), "{:?}", out.warnings);
    assert_eq!(contents(&d, root), vec![child]);
    // The file changes: the contents are replaced, the reference keeps its place.
    std::fs::write(&file, TWO).unwrap();
    d.execute(Command::Link(L::Reload { ids: vec![root], force: false })).unwrap();
    assert_eq!(meshes(&d, root), 2);
    assert_eq!(d.scene.get(root).unwrap().transform.translation, Vec3::X);
    // One undo step brings the old contents back.
    d.execute(Command::Undo).unwrap();
    assert_eq!(contents(&d, root), vec![child]);
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn proxies_draw_boxes_or_unload_and_loading_reads_the_file_again() {
    let t = dir("proxy");
    let file = t.join("part.obj");
    std::fs::write(&file, TWO).unwrap();
    let mut d = Document::new();
    let root = add(&mut d, &file);
    d.execute(Command::Link(L::Proxy { id: root, proxy: Proxy::Boxes })).unwrap();
    for c in contents(&d, root) {
        assert_eq!(d.scene.display_mode_of(c), DisplayMode::BoundingBox);
        assert!(d.scene.renders(c));
    }
    d.execute(Command::Link(L::Proxy { id: root, proxy: Proxy::Unloaded })).unwrap();
    let stand_in = contents(&d, root);
    assert_eq!(stand_in.len(), 1);
    assert!(!d.scene.renders(stand_in[0]));
    // The box covers what was there: z from 0 to 4.
    let ObjectKind::Mesh { source: modelcraft_scene::Source::Mesh { mesh }, .. } = &d.scene.get(stand_in[0]).unwrap().kind else { panic!() };
    let z: Vec<f32> = mesh.positions().iter().map(|p| p.z).collect();
    let depth = z.iter().cloned().fold(f32::MIN, f32::max) - z.iter().cloned().fold(f32::MAX, f32::min);
    assert!((depth - 4.0).abs() < 1e-4, "{depth}");
    d.execute(Command::Link(L::Proxy { id: root, proxy: Proxy::Full })).unwrap();
    assert_eq!(meshes(&d, root), 2);
    for c in contents(&d, root) {
        assert!(d.scene.tag(c, TagKind::Display).is_none());
    }
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_missing_file_keeps_the_contents_and_make_local_unlocks_them() {
    let t = dir("local");
    let file = t.join("part.obj");
    std::fs::write(&file, TRI).unwrap();
    let mut d = Document::new();
    let root = add(&mut d, &file);
    std::fs::remove_file(&file).unwrap();
    let out = d.execute(Command::Link(L::Reload { ids: vec![], force: true })).unwrap();
    assert!(out.warnings.iter().any(|w| w.contains("part.obj")), "{:?}", out.warnings);
    assert_eq!(meshes(&d, root), 1);
    d.execute(Command::Link(L::MakeLocal { id: root })).unwrap();
    assert!(d.scene.get(root).unwrap().link.is_none());
    assert!(contents(&d, root).iter().all(|&c| !d.scene.is_locked(c)));
    // Not a reference any more.
    assert!(d.execute(Command::Link(L::Reload { ids: vec![root], force: true })).is_err());
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn a_project_can_be_referenced_and_references_survive_save_and_open() {
    let t = dir("project");
    let mut src = Document::new();
    src.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Box".into()), parent: None }).unwrap();
    let src_path = t.join("prop.modelcraft");
    src.save_as(&src_path).unwrap();
    let mut d = Document::new();
    let root = add(&mut d, &src_path);
    assert_eq!(meshes(&d, root), 1);
    let saved = t.join("shot.modelcraft");
    d.save_as(&saved).unwrap();
    let back = Document::open(&saved).unwrap();
    let r = back.scene.objects().iter().find(|o| o.link.is_some()).expect("the reference was saved");
    assert_eq!(meshes(&back, r.id), 1);
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn bad_references_are_refused_without_leaving_anything_behind() {
    let t = dir("bad");
    let mut d = Document::new();
    let before = d.scene.objects().len();
    for path in [t.join("missing.obj"), t.join("notes.txt")] {
        if path.extension().is_some_and(|e| e == "txt") {
            std::fs::write(&path, "hello").unwrap();
        }
        assert!(
            d.execute(Command::Link(L::Add { path: path.display().to_string(), parent: None, up: Default::default(), scale: None, follow: false })).is_err()
        );
    }
    // A damaged file is an error, never a panic.
    let file = t.join("junk.glb");
    std::fs::write(&file, b"glTF\x02\0\0\0\xff\xff\xff\xff").unwrap();
    assert!(d.execute(Command::Link(L::Add { path: file.display().to_string(), parent: None, up: Default::default(), scale: None, follow: false })).is_err());
    assert!(d.execute(Command::Link(L::Add { path: String::new(), parent: None, up: Default::default(), scale: None, follow: false })).is_err());
    assert_eq!(d.scene.objects().len(), before);
    // The command is JSON like every other.
    let c: Command = serde_json::from_str(r#"{"cmd":"link","op":"proxy","id":1,"proxy":"boxes"}"#).unwrap();
    assert_eq!(c, Command::Link(L::Proxy { id: ObjectId(1), proxy: Proxy::Boxes }));
    std::fs::remove_dir_all(&t).ok();
}

#[test]
fn every_link_op_is_listed() {
    assert_eq!(crate::links::COMMANDS.len(), 6);
}
