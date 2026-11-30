//! Live link: sending meshes between running applications through a shared folder, and
//! following them as they change.
//!
//! The protocol is plain files, so any application can take part (it is documented in
//! `docs/live-link.md` for the other Craft apps):
//!
//! - the folder is the platform's local data folder plus `craft-live-link` (the app passes it in);
//! - sending writes `<name>.glb` and then `<name>.json`, each atomically, the manifest last, so a
//!   reader that sees a manifest finds its model complete;
//! - the manifest is `{"version": 1, "name": …, "from": "modelcraft", "sent": RFC 3339 time,
//!   "model": "<name>.glb"}`;
//! - receiving references the `.glb` ([`crate::links`]) with `follow` on: the app reloads it when
//!   the sender sends again.
//!
//! Reading the folder is bounded ([`MAX_SLOTS`], manifest size), and a manifest that names a file
//! outside the folder is ignored.

use std::path::{Path, PathBuf};

use modelcraft_formats::exchange::{self, Kind};
use modelcraft_scene::ObjectId;
use serde::{Deserialize, Serialize};

use crate::document::{Document, EngineError};

/// The protocol's version.
pub const VERSION: u32 = 1;
/// The folder's name inside the platform's local data folder.
pub const FOLDER: &str = "craft-live-link";
/// Most models one listing reads.
pub const MAX_SLOTS: usize = 256;
/// Largest manifest read.
const MAX_MANIFEST_BYTES: u64 = 16 << 10;

/// A sent model's manifest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub name: String,
    /// The application that sent it.
    pub from: String,
    /// When it was sent (RFC 3339).
    pub sent: String,
    /// The model file, in the same folder.
    pub model: String,
}

/// A model waiting in the folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub manifest: Manifest,
    pub path: PathBuf,
}

/// A file name for `name`: letters, digits, `-` and `_`, at most 64 characters.
pub fn slot_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).take(64).collect();
    if s.trim_matches('_').is_empty() { "model".into() } else { s }
}

/// The scene with only `ids` and what is under them (and their ancestors, for placement).
fn only(doc: &Document, ids: &[ObjectId]) -> Document {
    let mut keep = std::collections::HashSet::new();
    for id in ids {
        keep.extend(doc.scene.subtree(*id));
        let mut p = doc.scene.get(*id).and_then(|o| o.parent);
        while let Some(q) = p {
            if !keep.insert(q) {
                break;
            }
            p = doc.scene.get(q).and_then(|o| o.parent);
        }
    }
    let mut scene = doc.scene.clone();
    let drop: Vec<ObjectId> = scene.objects().iter().map(|o| o.id).filter(|id| !keep.contains(id)).collect();
    for id in drop {
        scene.remove(id);
    }
    Document::from_scene(scene)
}

/// Sends `ids` (or the whole scene when empty) as `name` into `folder`: a GLB, then its manifest.
pub fn send(doc: &Document, ids: &[ObjectId], name: &str, folder: &Path) -> Result<PathBuf, EngineError> {
    let file = slot_name(name);
    let mut part = if ids.is_empty() { Document::from_scene(doc.scene.clone()) } else { only(doc, ids) };
    let items = part.export_items();
    if items.iter().all(|i| i.mesh.is_none()) {
        return Err(EngineError::Invalid("nothing to send: select objects with geometry".into()));
    }
    let bytes = exchange::export(&items, Kind::Glb)?;
    std::fs::create_dir_all(folder).map_err(|e| EngineError::Invalid(format!("{}: {e}", folder.display())))?;
    let model = folder.join(format!("{file}.glb"));
    craft_atomic::atomic_write(&model, &bytes).map_err(|e| EngineError::Invalid(format!("{}: {e}", model.display())))?;
    let manifest = Manifest {
        version: VERSION,
        name: name.chars().take(128).collect(),
        from: "modelcraft".into(),
        sent: chrono::Utc::now().to_rfc3339(),
        model: format!("{file}.glb"),
    };
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| EngineError::Invalid(e.to_string()))?;
    let m = folder.join(format!("{file}.json"));
    craft_atomic::atomic_write(&m, &json).map_err(|e| EngineError::Invalid(format!("{}: {e}", m.display())))?;
    Ok(model)
}

/// The models in `folder`, newest first. Unreadable or foreign manifests are skipped.
pub fn inbox(folder: &Path) -> Vec<Slot> {
    let Ok(rd) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten().take(MAX_SLOTS * 4) {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") || std::fs::metadata(&p).map_or(true, |m| m.len() > MAX_MANIFEST_BYTES) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(manifest) = serde_json::from_str::<Manifest>(&text) else { continue };
        // The model must be a plain file name in this folder.
        if manifest.version != VERSION || Path::new(&manifest.model).file_name().is_none_or(|f| f != std::ffi::OsStr::new(&manifest.model)) {
            continue;
        }
        let path = folder.join(&manifest.model);
        if path.is_file() {
            out.push(Slot { manifest, path });
        }
        if out.len() >= MAX_SLOTS {
            break;
        }
    }
    out.sort_by(|a, b| b.manifest.sent.cmp(&a.manifest.sent));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    use crate::links::LinkCommand;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("modelcraft-livelink-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_sent_selection_is_listed_received_and_followed() {
        let dir = folder("roundtrip");
        let mut a = Document::new();
        let cube = a.execute(Command::AddPrimitive { kind: "cube".into(), name: Some("Box".into()), parent: None }).unwrap().created[0];
        a.execute(Command::AddPrimitive { kind: "sphere".into(), name: Some("Ball".into()), parent: None }).unwrap();
        let path = send(&a, &[cube], "My box!", &dir).unwrap();
        assert_eq!(path.file_name().unwrap(), "My_box_.glb");
        let slots = inbox(&dir);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].manifest.name, "My box!");
        // The receiver references it and follows it.
        let mut b = Document::new();
        let root = b
            .execute(Command::Link(LinkCommand::Add {
                path: slots[0].path.display().to_string(),
                parent: None,
                up: Default::default(),
                scale: None,
                follow: false,
            }))
            .unwrap()
            .created[0];
        b.execute(Command::Link(LinkCommand::Follow { id: root, follow: true })).unwrap();
        assert!(crate::links::changed(&b).is_empty(), "nothing changed yet");
        let meshes = |d: &Document| d.scene.subtree(root).len() - 1;
        assert_eq!(meshes(&b), 1, "only the selection was sent");
        // Sending again with both objects: the follower sees the change.
        send(&a, &[], "My box!", &dir).unwrap();
        assert_eq!(crate::links::changed(&b), vec![root]);
        b.execute(Command::Link(LinkCommand::Reload { ids: vec![root], force: false })).unwrap();
        assert_eq!(meshes(&b), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bad_manifests_and_empty_sends_are_ignored_or_refused() {
        let dir = folder("bad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), r#"{"version":1,"name":"x","from":"y","sent":"z","model":"../../etc/passwd"}"#).unwrap();
        std::fs::write(dir.join("b.json"), "not json").unwrap();
        std::fs::write(dir.join("c.json"), r#"{"version":9,"name":"x","from":"y","sent":"z","model":"c.glb"}"#).unwrap();
        std::fs::write(dir.join("c.glb"), b"x").unwrap();
        assert!(inbox(&dir).is_empty());
        assert!(inbox(&dir.join("missing")).is_empty());
        assert!(send(&Document::new(), &[], "empty", &dir).is_err());
        assert_eq!(slot_name("../.."), "model");
        std::fs::remove_dir_all(&dir).ok();
    }
}
