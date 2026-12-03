//! File references: `{"cmd":"link","op":"add","path":"parts/wheel.glb"}`
//! ([`modelcraft_scene::links`]).
//!
//! Adding a reference reads the file into a new group whose contents are locked; reloading reads it
//! again when it changed (by size and content hash) and replaces the contents in place, keeping the
//! group's transform, name and place in the tree; a proxy shows the contents as boxes or unloads
//! them; making a reference local keeps the contents as ordinary, unlocked objects. Every operation
//! is one undo step and journaled. A referenced `.modelcraft` project comes in as what it shows: its
//! evaluated meshes, with their hierarchy and materials.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use modelcraft_formats::exchange::{self, Item, Kind, Up};
use modelcraft_scene::links::{FileLink, LinkUp, MAX_PATH, Proxy, content_hash};
use modelcraft_scene::organize::{DisplayMode, Tag, TagKind};
use modelcraft_scene::{ObjectId, ObjectKind, SceneError, Source};
use serde::{Deserialize, Serialize};

use crate::command::Outcome;
use crate::document::{Document, EngineError, MAX_IMPORT_BYTES};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LinkCommand {
    /// Reference a file: a mesh file or a `.modelcraft` project, under `parent` or at the top.
    Add {
        path: String,
        #[serde(default)]
        parent: Option<ObjectId>,
        #[serde(default, skip_serializing_if = "is_auto")]
        up: LinkUp,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        /// Read the file again whenever it changes (a live link).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        follow: bool,
    },
    /// Read referenced files again: the ones given, or every reference. Unchanged files are left
    /// alone unless `force`.
    Reload {
        #[serde(default)]
        ids: Vec<ObjectId>,
        #[serde(default)]
        force: bool,
    },
    /// Show a reference's contents in full, as boxes, or unloaded.
    Proxy { id: ObjectId, proxy: Proxy },
    /// Point a reference at another file and read it.
    Repath { id: ObjectId, path: String },
    /// Stop referencing: the contents become ordinary objects of this scene.
    MakeLocal { id: ObjectId },
    /// Read the file again whenever it changes (a live link), or stop.
    Follow { id: ObjectId, follow: bool },
}

fn is_auto(u: &LinkUp) -> bool {
    *u == LinkUp::Auto
}

/// The `op` names of the `link` command with one-line descriptions.
pub const COMMANDS: &[(&str, &str)] = &[
    ("add", "Reference a mesh file or a .modelcraft project as a locked group: path, parent?, up?, scale?, follow?"),
    ("reload", "Read referenced files again (changed ones, or all with force): ids? (every reference), force?"),
    ("proxy", "Show a reference in full, as boxes, or unloaded: id, proxy (full | boxes | unloaded)"),
    ("repath", "Point a reference at another file and read it: id, path"),
    ("make_local", "Stop referencing: the contents become ordinary objects: id"),
    ("follow", "Read the file again whenever it changes (a live link): id, follow"),
];

/// Most references one reload reads.
pub const MAX_RELOAD: usize = 1024;
/// Most objects one reference brings in.
pub const MAX_LINKED_OBJECTS: usize = 100_000;

impl LinkCommand {
    pub fn label(&self) -> String {
        match self {
            LinkCommand::Add { .. } => "Reference file",
            LinkCommand::Reload { .. } => "Reload references",
            LinkCommand::Proxy { .. } => "Reference proxy",
            LinkCommand::Repath { .. } => "Change referenced file",
            LinkCommand::MakeLocal { .. } => "Make reference local",
            LinkCommand::Follow { follow: true, .. } => "Follow referenced file",
            LinkCommand::Follow { follow: false, .. } => "Stop following referenced file",
        }
        .into()
    }
}

/// The references a command changes, for the lock check (adding changes only the parent's children).
pub fn targets(cmd: &LinkCommand) -> Vec<ObjectId> {
    match cmd {
        LinkCommand::Add { .. } => Vec::new(),
        LinkCommand::Reload { ids, .. } => ids.clone(),
        LinkCommand::Proxy { id, .. } | LinkCommand::Repath { id, .. } | LinkCommand::MakeLocal { id } | LinkCommand::Follow { id, .. } => vec![*id],
    }
}

/// A file's modification time in whole seconds since 1970, or 0.
fn modified_secs(path: &Path) -> u64 {
    std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// Every reference whose file changed since it was read, or is missing (by size and
/// modification time; no file is read), at most [`MAX_RELOAD`]: what to tell the user when a
/// project opens.
pub fn stale(doc: &Document) -> Vec<ObjectId> {
    let mut out = Vec::new();
    for o in doc.scene.objects() {
        let Some(link) = o.link.as_deref().filter(|l| l.proxy != Proxy::Unloaded) else { continue };
        let path = resolve(doc, &link.path);
        let changed = match std::fs::metadata(&path) {
            Ok(meta) => meta.len() != link.size || modified_secs(&path) != link.modified,
            Err(_) => true,
        };
        if changed {
            out.push(o.id);
            if out.len() >= MAX_RELOAD {
                break;
            }
        }
    }
    out
}

/// The followed references whose file changed since it was read (by size and modification time:
/// no file is read, so this is cheap enough to ask every second). At most [`MAX_RELOAD`].
pub fn changed(doc: &Document) -> Vec<ObjectId> {
    let mut out = Vec::new();
    for o in doc.scene.objects() {
        let Some(link) = o.link.as_deref().filter(|l| l.follow && l.proxy != Proxy::Unloaded) else { continue };
        let path = resolve(doc, &link.path);
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.len() != link.size || modified_secs(&path) != link.modified {
            out.push(o.id);
            if out.len() >= MAX_RELOAD {
                break;
            }
        }
    }
    out
}

/// The file a link names: as given when absolute or found, else next to the project.
pub fn resolve(doc: &Document, path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        return p;
    }
    match doc.path.as_deref().and_then(Path::parent) {
        Some(dir) => dir.join(&p),
        None => p,
    }
}

pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, EngineError> {
    let meta = std::fs::metadata(path).map_err(|e| EngineError::Invalid(format!("{}: {e}", path.display())))?;
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(EngineError::Invalid(format!("{} is too large", path.display())));
    }
    std::fs::read(path).map_err(|e| EngineError::Invalid(format!("{}: {e}", path.display())))
}

/// What a file holds, as items to place: a mesh file through the exchange readers, a project as
/// its evaluated, rendered objects.
fn read_items(path: &Path, bytes: &[u8], up: LinkUp, scale: Option<f32>) -> Result<(Vec<Item>, Vec<String>), EngineError> {
    let is_project = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(modelcraft_formats::project::EXTENSION));
    if is_project {
        let scene = modelcraft_formats::project::from_bytes(bytes)?;
        let mut d = Document::from_scene(scene);
        return Ok((d.export_items(), Vec::new()));
    }
    let kind = Kind::from_path(path).ok_or_else(|| EngineError::Invalid(format!("{}: not a file ModelCraft reads", path.display())))?;
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut resolve = |name: &str| -> Option<Vec<u8>> {
        let rel = Path::new(name);
        if name.is_empty() || !rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            return None;
        }
        let q = dir.join(rel);
        (std::fs::metadata(&q).ok()?.len() <= MAX_IMPORT_BYTES).then(|| std::fs::read(q).ok()).flatten()
    };
    let up = match up {
        LinkUp::Auto => Up::Auto,
        LinkUp::Y => Up::Y,
        LinkUp::Z => Up::Z,
    };
    Ok(exchange::import_with(bytes, kind, &mut resolve, exchange::Convert { up, scale })?)
}

/// Puts `items` under `root` as locked objects; with boxes they draw as their bounds.
fn place(doc: &mut Document, root: ObjectId, items: Vec<Item>, proxy: Proxy) -> Result<Vec<ObjectId>, EngineError> {
    if items.len() > MAX_LINKED_OBJECTS {
        return Err(EngineError::Invalid(format!("the file holds more than {MAX_LINKED_OBJECTS} objects")));
    }
    let mut ids: Vec<ObjectId> = Vec::with_capacity(items.len());
    for it in items {
        let parent = it.parent.and_then(|i| ids.get(i).copied()).unwrap_or(root);
        let kind = match it.mesh {
            Some(mesh) => ObjectKind::Mesh { source: Source::Mesh { mesh }, steps: vec![] },
            None => ObjectKind::Group,
        };
        let id = doc.scene.add(it.name.clone(), kind, Some(parent))?;
        let o = doc.scene.edit(id)?;
        o.transform = it.transform;
        o.material = it.material;
        o.surface_materials = it.surface_materials;
        o.locked = true;
        if proxy == Proxy::Boxes {
            o.tags.push(Tag::Display { mode: DisplayMode::BoundingBox });
        }
        ids.push(id);
    }
    Ok(ids)
}

/// The world-space box around everything under `root`.
fn contents_bounds(doc: &mut Document, root: ObjectId) -> Option<(glam::Vec3, glam::Vec3)> {
    let root_inv = doc.scene.world_matrix(root).inverse();
    let mut lo = glam::Vec3::splat(f32::INFINITY);
    let mut hi = glam::Vec3::splat(f32::NEG_INFINITY);
    for id in doc.scene.subtree(root) {
        if id == root {
            continue;
        }
        let m = root_inv * doc.scene.world_matrix(id);
        let ObjectKind::Mesh { source: Source::Mesh { mesh }, .. } = &doc.scene.get(id)?.kind else { continue };
        for p in mesh.positions() {
            let q = m.transform_point3(*p);
            lo = lo.min(q);
            hi = hi.max(q);
        }
    }
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// Removes everything under `root`.
fn clear(doc: &mut Document, root: ObjectId) {
    for c in doc.scene.children(root) {
        doc.scene.remove(c);
    }
}

/// The one box an unloaded reference shows: the size its contents had, never rendered.
fn stand_in(doc: &mut Document, root: ObjectId, bounds: Option<(glam::Vec3, glam::Vec3)>) -> Result<(), EngineError> {
    let (lo, hi) = bounds.unwrap_or((glam::Vec3::splat(-0.5), glam::Vec3::splat(0.5)));
    let size = (hi - lo).max(glam::Vec3::splat(1e-3));
    let mesh = modelcraft_ops::primitives::Primitive::Cube { size, segments: 1 }.build().map_err(|e| EngineError::Invalid(e.to_string()))?;
    let name = doc.scene.get(root).map(|o| format!("{} (unloaded)", o.name)).unwrap_or_default();
    let id = doc.scene.add(name, ObjectKind::Mesh { source: Source::Mesh { mesh: Arc::new(mesh) }, steps: vec![] }, Some(root))?;
    let o = doc.scene.edit(id)?;
    o.transform.translation = (lo + hi) * 0.5;
    o.locked = true;
    o.tags.push(Tag::Display { mode: DisplayMode::Wireframe });
    o.tags.push(Tag::Render { visible: false });
    Ok(())
}

fn link_of(doc: &Document, id: ObjectId) -> Result<FileLink, EngineError> {
    let o = doc.scene.get(id).ok_or(SceneError::NoObject(id))?;
    o.link.as_deref().cloned().ok_or_else(|| EngineError::Invalid(format!("{} is not a reference", o.name)))
}

/// Reads the link's file and rebuilds `root`'s contents for its proxy. With `only_if_changed`,
/// an unchanged file leaves everything as it is (returns false).
fn refresh(doc: &mut Document, root: ObjectId, mut link: FileLink, only_if_changed: bool, out: &mut Outcome) -> Result<bool, EngineError> {
    let path = resolve(doc, &link.path);
    let bytes = read_bytes(&path)?;
    let hash = content_hash(&bytes);
    if only_if_changed && link.size == bytes.len() as u64 && link.hash == hash {
        return Ok(false);
    }
    let bounds_before = contents_bounds(doc, root);
    let (items, warnings) = read_items(&path, &bytes, link.up, link.scale)?;
    clear(doc, root);
    if link.proxy == Proxy::Unloaded {
        // Size the box from what the file holds now.
        let ids = place(doc, root, items, Proxy::Full)?;
        let b = contents_bounds(doc, root).or(bounds_before);
        for id in ids.into_iter().rev() {
            doc.scene.remove(id);
        }
        clear(doc, root);
        stand_in(doc, root, b)?;
    } else {
        place(doc, root, items, link.proxy)?;
    }
    out.warnings.extend(warnings);
    link.size = bytes.len() as u64;
    link.hash = hash;
    link.modified = modified_secs(&path);
    doc.scene.edit(root)?.link = Some(Box::new(link));
    Ok(true)
}

pub fn apply(doc: &mut Document, cmd: &LinkCommand, out: &mut Outcome) -> Result<(), EngineError> {
    match cmd {
        LinkCommand::Add { path, parent, up, scale, follow } => {
            if path.trim().is_empty() || path.len() > MAX_PATH {
                return Err(EngineError::Invalid("a reference needs a file path".into()));
            }
            if let Some(p) = parent
                && doc.scene.get(*p).is_none()
            {
                return Err(SceneError::NoObject(*p).into());
            }
            let stem = Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or("Reference").to_string();
            let root = doc.scene.add(doc.scene.unique_name(&stem), ObjectKind::Group, *parent)?;
            let link = FileLink { path: path.clone(), up: *up, scale: *scale, follow: *follow, ..FileLink::default() };
            if let Err(e) = refresh(doc, root, link, false, out) {
                doc.scene.remove(root);
                return Err(e);
            }
            out.created.push(root);
        }
        LinkCommand::Reload { ids, force } => {
            let targets: Vec<ObjectId> =
                if ids.is_empty() { doc.scene.objects().iter().filter(|o| o.link.is_some()).map(|o| o.id).collect() } else { ids.clone() };
            if targets.len() > MAX_RELOAD {
                return Err(EngineError::Invalid(format!("at most {MAX_RELOAD} references at once")));
            }
            let mut changed = 0usize;
            for id in targets {
                let link = link_of(doc, id)?;
                // A missing file keeps what the project holds: a warning, not a failure.
                match refresh(doc, id, link, !*force, out) {
                    Ok(true) => changed += 1,
                    Ok(false) => {}
                    Err(e) => out.warnings.push(e.to_string()),
                }
            }
            if changed == 0 && out.warnings.is_empty() {
                out.warnings.push("every referenced file is up to date".into());
            }
        }
        LinkCommand::Proxy { id, proxy } => {
            let mut link = link_of(doc, *id)?;
            if link.proxy == *proxy {
                return Ok(());
            }
            match (link.proxy, *proxy) {
                // Boxes and full differ only in the display tags.
                (Proxy::Full, Proxy::Boxes) | (Proxy::Boxes, Proxy::Full) => {
                    for c in doc.scene.subtree(*id) {
                        if c == *id {
                            continue;
                        }
                        let o = doc.scene.edit(c)?;
                        o.tags.retain(|t| t.kind() != TagKind::Display);
                        if *proxy == Proxy::Boxes {
                            o.tags.push(Tag::Display { mode: DisplayMode::BoundingBox });
                        }
                    }
                    link.proxy = *proxy;
                    doc.scene.edit(*id)?.link = Some(Box::new(link));
                }
                (_, Proxy::Unloaded) => {
                    let b = contents_bounds(doc, *id);
                    clear(doc, *id);
                    stand_in(doc, *id, b)?;
                    link.proxy = Proxy::Unloaded;
                    doc.scene.edit(*id)?.link = Some(Box::new(link));
                }
                // Loading again reads the file.
                (Proxy::Unloaded, p) => {
                    link.proxy = p;
                    refresh(doc, *id, link, false, out)?;
                }
                _ => {}
            }
        }
        LinkCommand::Repath { id, path } => {
            if path.trim().is_empty() || path.len() > MAX_PATH {
                return Err(EngineError::Invalid("a reference needs a file path".into()));
            }
            let mut link = link_of(doc, *id)?;
            link.path = path.clone();
            refresh(doc, *id, link, false, out)?;
        }
        LinkCommand::Follow { id, follow } => {
            let mut link = link_of(doc, *id)?;
            link.follow = *follow;
            doc.scene.edit(*id)?.link = Some(Box::new(link));
        }
        LinkCommand::MakeLocal { id } => {
            let link = link_of(doc, *id)?;
            if link.proxy == Proxy::Unloaded {
                return Err(EngineError::Invalid("load the reference before making it local".into()));
            }
            for c in doc.scene.subtree(*id) {
                let o = doc.scene.edit(c)?;
                if c == *id {
                    o.link = None;
                } else {
                    o.locked = false;
                    if link.proxy == Proxy::Boxes {
                        o.tags.retain(|t| t.kind() != TagKind::Display);
                    }
                }
            }
        }
    }
    Ok(())
}
