//! ModelCraft material files (`.mcmaterial`): one material, its numbers and its material graph, as
//! JSON. The Asset Library lists them with the MaterialCraft `.mcmat` files, and applying one
//! puts the whole material on the selected objects.
//!
//! The file is hostile input: its size is capped before it is read, the graph is checked on
//! loading (`modelcraft_matgraph::Graph` repairs itself when read), and the engine clamps the
//! numbers when the material is set.

use std::path::Path;

use modelcraft_scene::Material;
use serde::{Deserialize, Serialize};

use crate::{FormatError, Result};

/// The file name extension.
pub const EXTENSION: &str = "mcmaterial";
/// What the file says it is.
const FORMAT: &str = "modelcraft-material";
/// The newest version this reads and the one it writes.
pub const VERSION: u32 = 1;
/// Largest material file read.
pub const MAX_FILE: u64 = 4 << 20;

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    version: u32,
    material: Material,
}

/// Write `material` to `path` atomically.
pub fn save(material: &Material, path: &Path) -> Result<()> {
    let file = File { format: FORMAT.into(), version: VERSION, material: material.clone() };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| FormatError::Malformed(e.to_string()))?;
    craft_atomic::atomic_write(path, &bytes).map_err(|e| FormatError::io(path, e))
}

/// Read a material file.
pub fn open(path: &Path) -> Result<Material> {
    let len = std::fs::metadata(path).map_err(|e| FormatError::io(path, e))?.len();
    if len > MAX_FILE {
        return Err(FormatError::Malformed(format!("a material file is at most {MAX_FILE} bytes")));
    }
    let bytes = std::fs::read(path).map_err(|e| FormatError::io(path, e))?;
    let file: File = serde_json::from_slice(&bytes).map_err(|e| FormatError::Malformed(e.to_string()))?;
    if file.format != FORMAT {
        return Err(FormatError::Malformed(format!("not a ModelCraft material ({:?})", file.format)));
    }
    if file.version > VERSION {
        return Err(FormatError::NewerSchema { found: file.version, supported: VERSION });
    }
    Ok(file.material)
}

/// A file name for a material called `name`: letters, digits, spaces, `-` and `_` kept, the rest
/// dropped, at most 64 characters, never empty.
pub fn file_name(name: &str) -> String {
    let clean: String = name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(64).collect();
    let clean = clean.trim();
    format!("{}.{EXTENSION}", if clean.is_empty() { "Material" } else { clean })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_material_with_its_graph_round_trips_and_hostile_files_are_refused() {
        let dir = std::env::temp_dir().join(format!("mc-matfile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = modelcraft_scene::matgraph::Graph::with_surface();
        g.add(modelcraft_scene::matgraph::NodeKind::Noise { scale: 4.0, detail: 2, roughness: 0.5, seed: 3 }).unwrap();
        let m = Material { base_color: [0.2, 0.4, 0.6, 1.0], coat: 0.5, graph: Some(std::sync::Arc::new(g)), ..Material::default() };
        let path = dir.join(file_name("Blue: lacquer/../x"));
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), "Blue lacquerx.mcmaterial", "no path parts survive in the name");
        save(&m, &path).unwrap();
        assert_eq!(open(&path).unwrap(), m);
        // Not ours, newer, broken, too big.
        std::fs::write(&path, r#"{"format":"other","version":1,"material":{}}"#).unwrap();
        assert!(open(&path).is_err());
        let newer = serde_json::to_string(&File { format: FORMAT.into(), version: 99, material: m.clone() }).unwrap();
        std::fs::write(&path, newer).unwrap();
        assert!(matches!(open(&path), Err(FormatError::NewerSchema { found: 99, .. })));
        std::fs::write(&path, "{").unwrap();
        assert!(open(&path).is_err());
        std::fs::write(&path, vec![b' '; (MAX_FILE + 1) as usize]).unwrap();
        assert!(open(&path).is_err());
        assert_eq!(file_name(""), "Material.mcmaterial");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
