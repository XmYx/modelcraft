//! File references kept as USD references: when a scene with a reference to another USD file is
//! exported as USD text, the reference's group is written as a prim that references that file
//! instead of a copy of its contents, so the exported stage still follows the file.
//!
//! A reference is kept only where the result looks the same as the copy would: the file is a USD
//! layer whose axis and unit are the export's (Y up, metres), the reference reads it without
//! converting axes or units, and the export converts nothing either. Everything else is copied
//! as before, with a note saying why. The asset path is written relative to the exported file's
//! folder (`../` where needed; relative paths count from the working folder), which other USD tools
//! and ModelCraft itself (for files in that folder or below it) resolve; a file on another drive
//! keeps its full path.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use modelcraft_formats::exchange::Convert;
use modelcraft_formats::usd;
use modelcraft_scene::ObjectId;
use modelcraft_scene::links::LinkUp;

use crate::Document;

/// File extensions of USD layers and packages.
const USD_EXTENSIONS: [&str; 4] = [".usda", ".usd", ".usdc", ".usdz"];

/// The file references among the exported objects (`index`: object to item) that `out` can keep
/// as USD references, as `(item, asset path)`, and a note for each one copied instead.
pub(crate) fn references(doc: &Document, index: &HashMap<ObjectId, usize>, out: &Path, convert: Convert) -> (Vec<(usize, String)>, Vec<String>) {
    let mut kept = Vec::new();
    let mut notes = Vec::new();
    for o in doc.scene.objects() {
        let (Some(link), Some(&item)) = (o.link.as_deref(), index.get(&o.id)) else { continue };
        let lower = link.path.to_ascii_lowercase();
        if !USD_EXTENSIONS.iter().any(|e| lower.ends_with(e)) {
            // Other formats cannot be referenced from USD; they are copied, as always.
            continue;
        }
        let file = crate::links::resolve(doc, &link.path);
        match keepable(&file, link.up, link.scale, out, convert) {
            Ok(asset) => kept.push((item, asset)),
            Err(why) => notes.push(format!("{}: copied into the file, not referenced: {why}", o.name)),
        }
    }
    (kept, notes)
}

fn keepable(file: &Path, up: LinkUp, scale: Option<f32>, out: &Path, convert: Convert) -> Result<String, String> {
    if convert != Convert::default() {
        return Err("the export converts axes or units".into());
    }
    if up != LinkUp::Auto || scale.is_some() {
        return Err("the reference converts axes or units".into());
    }
    let bytes = crate::links::read_bytes(file).map_err(|e| e.to_string())?;
    let (_, stage) = usd::read(&bytes, &Default::default()).map_err(|e| e.to_string())?;
    if stage.z_up || stage.metres_per_unit.is_some_and(|m| (m - 1.0).abs() > 1e-9) {
        return Err("its up axis or unit differs from the export's (Y up, metres)".into());
    }
    let asset = relative_asset(file, out);
    if !usd::is_writable_asset_path(&asset) {
        return Err("its path cannot be written in USD".into());
    }
    Ok(asset)
}

/// `file` as an asset path seen from the folder of `out` (with `/`), both made absolute from the
/// working folder first; a file with no root in common keeps its full path.
pub(crate) fn relative_asset(file: &Path, out: &Path) -> String {
    // A relative output path (`modelcraft-cli export s.modelcraft out.usda`) is in the working folder.
    let out = std::path::absolute(out).unwrap_or_else(|_| out.to_path_buf());
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let (file, out) = (file.as_path(), out.as_path());
    let base = out.parent().unwrap_or(Path::new(""));
    if !(file.is_absolute() && base.is_absolute()) {
        return slashes(file);
    }
    let (f, b) = (normal(file), normal(base));
    let common = f.iter().zip(&b).take_while(|(x, y)| x == y).count();
    // Different roots (another drive on Windows): only the full path works.
    if common == 0 {
        return slashes(file);
    }
    let mut rel = PathBuf::new();
    for _ in common..b.len() {
        rel.push("..");
    }
    for part in &f[common..] {
        rel.push(part);
    }
    let text = slashes(&rel);
    if text.starts_with("..") { text } else { format!("./{text}") }
}

/// The parts of a path with `.` dropped and `..` applied.
fn normal(p: &Path) -> Vec<Component<'_>> {
    let mut out: Vec<Component<'_>> = Vec::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn slashes(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}
