//! A saved undo history replays although the scene was saved on another frame than the one
//! its last edit was made on (going to a frame is not an undo step).

use crate::anim::AnimCommand as A;
use crate::{Command, Document};

#[test]
fn history_restores_after_keys_and_a_frame_change() {
    let dir = std::env::temp_dir().join(format!("mc-history-frame-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("h.modelcraft");
    let mut d = Document::new();
    let id = d.execute(Command::AddPrimitive { kind: "cube".into(), name: None, parent: None }).unwrap().created[0];
    for (f, v) in [(1.0, 0.0), (5.0, 4.0)] {
        d.execute(Command::Anim(A::SetKey { id, path: "translate.x".into(), frame: Some(f), value: Some(v) })).unwrap();
    }
    d.execute(Command::Anim(A::SetTime { frame: 3.0 })).unwrap();
    let posed = d.scene.get(id).unwrap().transform.translation.x;
    d.save_as(&p).unwrap();
    let mut r = Document::open(&p).unwrap();
    assert_eq!(r.history_note.as_deref(), Some("Restored 3 undo steps from the last session."), "{:?}", r.history_note);
    assert_eq!(r.scene.anim.frame, 3.0);
    assert_eq!(r.scene.get(id).unwrap().transform.translation.x, posed);
    // The restored steps undo: the second key goes.
    r.execute(Command::Undo).unwrap();
    assert_eq!(r.scene.anim.curve(id, "translate.x").map(|c| c.len()), Some(1));
    let _ = std::fs::remove_dir_all(dir);
}
