//! The fonts text can use, registered by name. A face is its bytes (static, as embedded in the
//! program, or owned) and its index in a collection.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

use skrifa::FontRef;

use crate::TextError;

/// Most faces the registry keeps.
pub const MAX_FACES: usize = 512;

/// One face.
#[derive(Debug)]
pub struct Face {
    pub data: Cow<'static, [u8]>,
    pub index: u32,
}

impl Face {
    /// The parsed font. Parsing is cheap (it reads the table directory).
    pub fn font(&self) -> Result<FontRef<'_>, TextError> {
        FontRef::from_index(&self.data, self.index).map_err(|e| TextError::BadFont(e.to_string()))
    }
}

fn registry() -> &'static RwLock<BTreeMap<String, Arc<Face>>> {
    static R: OnceLock<RwLock<BTreeMap<String, Arc<Face>>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// Register (or replace) the face called `name`. The bytes must parse as a font.
pub fn register(name: &str, data: impl Into<Cow<'static, [u8]>>, index: u32) -> Result<(), TextError> {
    let face = Face { data: data.into(), index };
    face.font()?;
    let Ok(mut r) = registry().write() else { return Err(TextError::BadFont("the font registry is unavailable".into())) };
    if r.len() >= MAX_FACES && !r.contains_key(name) {
        return Err(TextError::BadFont(format!("at most {MAX_FACES} fonts can be registered")));
    }
    r.insert(name.to_string(), Arc::new(face));
    Ok(())
}

/// The registered names, sorted.
pub fn names() -> Vec<String> {
    registry().read().map(|r| r.keys().cloned().collect()).unwrap_or_default()
}

pub fn get(name: &str) -> Option<Arc<Face>> {
    registry().read().ok().and_then(|r| r.get(name).cloned())
}

/// The face called `name`, or an error that lists the ones there are.
pub fn require(name: &str) -> Result<Arc<Face>, TextError> {
    get(name).ok_or_else(|| {
        let n = names();
        let available = if n.is_empty() { "none registered".to_string() } else { n.join(", ") };
        TextError::NoFont { name: name.to_string(), available }
    })
}

/// The face used when none is named: a plain text face if there is one (egui's own, else the
/// first whose name does not say it holds only symbols or emoji), else the first registered.
pub fn default_name() -> Option<String> {
    let all = names();
    all.iter()
        .find(|n| n.as_str() == "Ubuntu-Light")
        .or_else(|| all.iter().find(|n| !n.to_lowercase().contains("icon") && !n.to_lowercase().contains("emoji") && !n.to_lowercase().contains("symbol")))
        .or_else(|| all.first())
        .cloned()
}
