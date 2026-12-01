//! Batch commands open projects without replaying their stored undo history.

use std::path::Path;

use modelcraft_engine::{Command, Document};

use crate::{load_with, save};

#[test]
fn batch_commands_skip_the_stored_history_unless_asked() {
    let dir = std::env::temp_dir().join(format!("mc-cli-history-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("h.modelcraft");
    let mut d = Document::new();
    for _ in 0..4 {
        d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap();
    }
    d.save_as(&p).unwrap();
    let path = p.to_str().unwrap();
    // The default opens the saved scene directly; undo starts at the open.
    let mut fast = load_with(path, false).unwrap();
    assert!(fast.undo.is_empty());
    assert_eq!(fast.scene.len(), 4);
    // Its save stores no history, so the next open has nothing to replay.
    fast.execute(Command::AddPrimitive { kind: "sphere".into(), name: None, parent: None }).unwrap();
    let out = dir.join("out.modelcraft");
    save(&mut fast, out.to_str().unwrap()).unwrap();
    let again = Document::open(Path::new(&out)).unwrap();
    assert!(again.undo.is_empty());
    assert_eq!(again.scene.len(), 5);
    // --keep-history rebuilds it as the app does.
    let kept = load_with(path, true).unwrap();
    assert_eq!(kept.undo.len(), 4);
    assert!(kept.keep_history);
    let _ = std::fs::remove_dir_all(&dir);
}
