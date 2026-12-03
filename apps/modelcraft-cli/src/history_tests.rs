//! Read-only commands open projects without replaying their stored undo history; commands that
//! save keep it unless `--no-history`.

use std::path::Path;

use modelcraft_engine::{Command, Document};

use crate::{load_read_only, load_with, save};

fn cube(d: &mut Document) {
    d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
}

#[test]
fn the_undo_history_is_kept_by_saves_and_skipped_by_reads() {
    let dir = std::env::temp_dir().join(format!("mc-cli-history-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("h.modelcraft");
    let mut d = Document::new();
    for _ in 0..4 {
        cube(&mut d);
    }
    d.save_as(&p).unwrap();
    let path = p.to_str().unwrap();
    // A default in-place save (what `exec`, `run` and `run-script` do) keeps the history.
    let mut edited = load_with(path, true).unwrap();
    assert_eq!(edited.undo.len(), 4);
    cube(&mut edited);
    save(&mut edited, path).unwrap();
    assert_eq!(Document::open(Path::new(path)).unwrap().undo.len(), 5, "the app can still undo every step");
    // A read-only command opens the saved scene directly; undo starts at the open.
    let read = load_read_only(path).unwrap();
    assert!(read.undo.is_empty());
    assert_eq!(read.scene.len(), 5);
    // `--no-history` neither replays nor stores it.
    let mut fast = load_with(path, false).unwrap();
    assert!(fast.undo.is_empty());
    cube(&mut fast);
    let out = dir.join("out.modelcraft");
    save(&mut fast, out.to_str().unwrap()).unwrap();
    let again = Document::open(&out).unwrap();
    assert!(again.undo.is_empty());
    assert_eq!(again.scene.len(), 6);
    let _ = std::fs::remove_dir_all(&dir);
}
