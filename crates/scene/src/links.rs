//! File references: a group whose contents come from another file (a mesh file in any format
//! ModelCraft reads, or another `.modelcraft` project) and are read again when that file changes.
//!
//! The contents are kept in the project as well, so a project opens with its references even when
//! a referenced file is missing; they are locked, because the file, not the scene, owns them. A
//! reference can stand in for its contents with a proxy: boxes in the viewport (the full contents
//! still render), or unloaded (one box the size of the contents, which never renders).

use serde::{Deserialize, Serialize};

/// Longest path a reference keeps.
pub const MAX_PATH: usize = 4096;

/// The up axis the referenced file is read with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkUp {
    /// What the file says (FBX, USD, 3MF), else Y.
    #[default]
    Auto,
    Y,
    Z,
}

/// How a reference shows its contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proxy {
    /// The contents as they are.
    #[default]
    Full,
    /// The contents drawn as their bounding boxes in the viewport; renders use them in full.
    Boxes,
    /// The contents are not loaded: one box the size they had stands in, and nothing renders.
    Unloaded,
}

impl Proxy {
    pub const ALL: [Proxy; 3] = [Proxy::Full, Proxy::Boxes, Proxy::Unloaded];

    pub fn id(self) -> &'static str {
        match self {
            Proxy::Full => "full",
            Proxy::Boxes => "boxes",
            Proxy::Unloaded => "unloaded",
        }
    }
}

/// Where a reference's contents come from, and what that file was when last read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileLink {
    /// The file, as given (absolute, or relative to the project's folder).
    pub path: String,
    #[serde(default, skip_serializing_if = "is_auto")]
    pub up: LinkUp,
    /// Metres per file unit; `None`: what the file says, else 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(default, skip_serializing_if = "is_full")]
    pub proxy: Proxy,
    /// The file's size and a hash of its bytes when it was last read ([`content_hash`]).
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub hash: u64,
    /// The file's modification time when last read, in seconds since 1970 (0: unknown), for a
    /// cheap check whether a followed file changed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub modified: u64,
    /// Read the file again whenever it changes (a live link).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow: bool,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn is_auto(u: &LinkUp) -> bool {
    *u == LinkUp::Auto
}

fn is_full(p: &Proxy) -> bool {
    *p == Proxy::Full
}

/// A hash of file contents that stays the same across builds and platforms (64-bit FNV-1a), for
/// telling whether a referenced file changed.
pub fn content_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_hash_is_stable_and_tells_changes_apart() {
        // FNV-1a's published test values.
        assert_eq!(content_hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(content_hash(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(content_hash(b"ab"), content_hash(b"ba"));
    }

    #[test]
    fn a_link_round_trips_through_json_and_old_files_read() {
        let link = FileLink { path: "parts/a.glb".into(), up: LinkUp::Z, scale: Some(0.01), proxy: Proxy::Boxes, size: 3, hash: 9, modified: 5, follow: true };
        let back: FileLink = serde_json::from_str(&serde_json::to_string(&link).unwrap()).unwrap();
        assert_eq!(back, link);
        let bare: FileLink = serde_json::from_str(r#"{"path":"x.obj"}"#).unwrap();
        assert_eq!((bare.up, bare.proxy, bare.scale), (LinkUp::Auto, Proxy::Full, None));
    }
}
