//! Character sets: named groups of attributes of several objects that are keyed together, so a
//! rig's controls can be keyed in one step whatever is selected.

use serde::{Deserialize, Serialize};

use crate::{ObjectId, attr};

/// Most character sets in a scene.
pub const MAX_CHARACTER_SETS: usize = 256;
/// Most objects in one set.
pub const MAX_MEMBERS: usize = 4096;
/// Most attributes of one object in a set.
pub const MAX_PATHS: usize = 64;
/// Longest set name.
pub const MAX_NAME: usize = 128;

/// One object of a character set and the attributes of it the set keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub object: ObjectId,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterSet {
    pub name: String,
    pub members: Vec<Member>,
}

impl CharacterSet {
    /// How many attributes the set keys.
    pub fn attribute_count(&self) -> usize {
        self.members.iter().map(|m| m.paths.len()).sum()
    }

    pub fn objects(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.members.iter().map(|m| m.object)
    }

    /// Keep it within the caps; drop objects for which `exists` is false, repeated objects and
    /// members with no attributes.
    pub fn repair(&mut self, exists: impl Fn(ObjectId) -> bool) {
        self.name = self.name.chars().take(MAX_NAME).collect();
        self.members.truncate(MAX_MEMBERS);
        let mut seen = std::collections::BTreeSet::new();
        self.members.retain(|m| exists(m.object) && seen.insert(m.object));
        for m in &mut self.members {
            m.paths.truncate(MAX_PATHS);
            for p in &mut m.paths {
                if p.chars().count() > attr::MAX_PATH {
                    *p = p.chars().take(attr::MAX_PATH).collect();
                }
            }
            m.paths.sort();
            m.paths.dedup();
        }
        self.members.retain(|m| !m.paths.is_empty());
    }
}

/// Repair the scene's sets read from a file.
pub fn repair_all(sets: &mut Vec<CharacterSet>, exists: impl Fn(ObjectId) -> bool) {
    sets.truncate(MAX_CHARACTER_SETS);
    for s in sets.iter_mut() {
        s.repair(&exists);
    }
}
