//! Editing chosen guides one by one: bend a guide toward an offset at its tip, scale its length
//! about its root, or straighten it from the root toward its tip. Roots never move, and an edit
//! that would leave a point that is not finite changes nothing.

use glam::Vec3;

use crate::{Guides, HairError};

/// Most guide numbers one edit may name.
pub const MAX_EDITED_GUIDES: usize = 1_000_000;
/// The smallest and largest length factor.
pub const LENGTH_FACTOR: (f32, f32) = (0.01, 100.0);
/// The largest tip offset in any axis, in the emitter's units.
pub const MAX_OFFSET: f32 = 1.0e6;

/// What to do to each chosen guide.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GuideEdit {
    /// Move each point by `offset` times how far along the strand it is (by point number): the
    /// root stays, the tip moves by the whole offset and the strand bends in between.
    Bend { offset: [f32; 3] },
    /// Scale the strand about its root: each point's distance from the root times `factor`.
    Length { factor: f32 },
    /// Lay the points evenly on the line from the root toward the tip, keeping the strand's length.
    Straighten,
}

impl GuideEdit {
    pub fn validate(&self) -> Result<(), HairError> {
        match self {
            GuideEdit::Bend { offset } => {
                if offset.iter().any(|v| !v.is_finite()) {
                    return Err(HairError::NotFinite("guide offset"));
                }
                if let Some(v) = offset.iter().find(|v| v.abs() > MAX_OFFSET) {
                    return Err(HairError::OutOfRange { what: "guide offset", min: -f64::from(MAX_OFFSET), max: f64::from(MAX_OFFSET), found: f64::from(*v) });
                }
            }
            GuideEdit::Length { factor } => {
                if !factor.is_finite() {
                    return Err(HairError::NotFinite("length factor"));
                }
                if !(LENGTH_FACTOR.0..=LENGTH_FACTOR.1).contains(factor) {
                    return Err(HairError::OutOfRange {
                        what: "length factor",
                        min: f64::from(LENGTH_FACTOR.0),
                        max: f64::from(LENGTH_FACTOR.1),
                        found: f64::from(*factor),
                    });
                }
            }
            GuideEdit::Straighten => {}
        }
        Ok(())
    }
}

/// Apply `edit` to the guides numbered in `which` (each once, whatever the order or repeats) and
/// return how many guides it changed. A number past the end, too many numbers or a result that is
/// not finite is an error, and then no guide changes.
pub fn edit_guides(guides: &mut Guides, which: &[u32], edit: &GuideEdit) -> Result<usize, HairError> {
    edit.validate()?;
    if which.len() > MAX_EDITED_GUIDES {
        return Err(HairError::TooMany { what: "edited guides", requested: which.len(), max: MAX_EDITED_GUIDES });
    }
    let count = guides.len();
    if let Some(bad) = which.iter().find(|i| **i as usize >= count) {
        return Err(HairError::OutOfRange { what: "guide number", min: 0.0, max: count.saturating_sub(1) as f64, found: f64::from(*bad) });
    }
    let mut chosen = which.to_vec();
    chosen.sort_unstable();
    chosen.dedup();
    // Work out every new strand first, so a failure leaves the guides as they were.
    let mut edited = Vec::with_capacity(chosen.len());
    for &i in &chosen {
        let mut strand = guides.strand(i as usize).to_vec();
        edit_strand(&mut strand, edit);
        if strand.iter().any(|p| !p.is_finite()) {
            return Err(HairError::NotFinite("edited guide point"));
        }
        edited.push((i as usize, strand));
    }
    for (i, strand) in edited {
        let dst = guides.strand_mut(i);
        // Same length by construction; checked so a slip can never panic.
        if dst.len() == strand.len() {
            dst.copy_from_slice(&strand);
        }
    }
    Ok(chosen.len())
}

fn edit_strand(s: &mut [Vec3], edit: &GuideEdit) {
    let Some(&root) = s.first() else { return };
    let steps = s.len().saturating_sub(1).max(1) as f32;
    match edit {
        GuideEdit::Bend { offset } => {
            let o = Vec3::from_array(*offset);
            for (k, p) in s.iter_mut().enumerate() {
                *p += o * (k as f32 / steps);
            }
        }
        GuideEdit::Length { factor } => {
            for p in s.iter_mut() {
                *p = root + (*p - root) * *factor;
            }
        }
        GuideEdit::Straighten => {
            let length: f32 = s.windows(2).map(|w| w[0].distance(w[1])).sum();
            let tip = s.last().copied().unwrap_or(root);
            // A strand folded back onto its root keeps the way its first segment pointed.
            let first = s.get(1).copied().unwrap_or(root);
            let dir = (tip - root).try_normalize().or_else(|| (first - root).try_normalize()).unwrap_or(Vec3::Y);
            for (k, p) in s.iter_mut().enumerate() {
                *p = root + dir * (length * k as f32 / steps);
            }
        }
    }
}
