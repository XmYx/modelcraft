//! Timeline markers and the preview range, saved with the scene.
//!
//! A marker is a named frame with one of eight display colours, drawn on the time bar's slider
//! and on the Animation panel's ruler. The preview range is an optional In and Out frame inside
//! which playback runs instead of the scene's whole range, without changing that range.
//!
//! Both are additive fields of the animation block with serde defaults, so files written before
//! them load unchanged. Files are hostile: [`Markers::repair`] bounds what a file may hold.

use serde::{Deserialize, Serialize};

use modelcraft_anim::clock::clamp_frame;

/// Most markers a scene holds.
pub const MAX_MARKERS: usize = 4096;
/// Longest marker name, in characters.
pub const MAX_NAME: usize = 200;
/// How many display colours a marker can take (`color` is below this).
pub const COLORS: u8 = 8;

/// A named frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    /// Stable within the scene, so a marker is named in commands even after it moved.
    pub id: u32,
    pub frame: f64,
    #[serde(default)]
    pub name: String,
    /// One of [`COLORS`] display colours.
    #[serde(default)]
    pub color: u8,
}

/// Why a marker change was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkerError {
    /// Already [`MAX_MARKERS`].
    Full,
    /// No marker has that id.
    Missing(u32),
    /// The name is longer than [`MAX_NAME`] characters.
    NameTooLong,
    /// The colour is not below [`COLORS`].
    BadColor(u8),
    /// The frame is not a finite number.
    BadFrame,
}

impl std::fmt::Display for MarkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MarkerError::Full => write!(f, "a scene holds at most {MAX_MARKERS} markers"),
            MarkerError::Missing(id) => write!(f, "there is no marker {id}"),
            MarkerError::NameTooLong => write!(f, "a marker name has at most {MAX_NAME} characters"),
            MarkerError::BadColor(c) => write!(f, "marker colour {c} is not one of the {COLORS} colours"),
            MarkerError::BadFrame => f.write_str("a marker needs a frame number"),
        }
    }
}

/// The scene's markers, kept in frame order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Markers(Vec<Marker>);

impl Markers {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// The markers in frame order.
    pub fn all(&self) -> &[Marker] {
        &self.0
    }
    pub fn get(&self, id: u32) -> Option<&Marker> {
        self.0.iter().find(|m| m.id == id)
    }

    fn sort(&mut self) {
        self.0.sort_by(|a, b| a.frame.total_cmp(&b.frame).then(a.id.cmp(&b.id)));
    }

    fn name_ok(name: &str) -> Result<(), MarkerError> {
        if name.chars().count() > MAX_NAME { Err(MarkerError::NameTooLong) } else { Ok(()) }
    }

    fn frame_ok(frame: f64) -> Result<f64, MarkerError> {
        if frame.is_finite() { Ok(clamp_frame(frame)) } else { Err(MarkerError::BadFrame) }
    }

    /// Add a marker; returns its id.
    pub fn add(&mut self, frame: f64, name: &str, color: u8) -> Result<u32, MarkerError> {
        if self.0.len() >= MAX_MARKERS {
            return Err(MarkerError::Full);
        }
        let frame = Self::frame_ok(frame)?;
        Self::name_ok(name)?;
        if color >= COLORS {
            return Err(MarkerError::BadColor(color));
        }
        let id = self.0.iter().map(|m| m.id).max().map_or(1, |m| m.saturating_add(1));
        if self.get(id).is_some() {
            return Err(MarkerError::Full);
        }
        self.0.push(Marker { id, frame, name: name.to_string(), color });
        self.sort();
        Ok(id)
    }

    /// Change a marker's frame, name and/or colour.
    pub fn edit(&mut self, id: u32, frame: Option<f64>, name: Option<&str>, color: Option<u8>) -> Result<(), MarkerError> {
        let frame = frame.map(Self::frame_ok).transpose()?;
        if let Some(n) = name {
            Self::name_ok(n)?;
        }
        if let Some(c) = color.filter(|c| *c >= COLORS) {
            return Err(MarkerError::BadColor(c));
        }
        let m = self.0.iter_mut().find(|m| m.id == id).ok_or(MarkerError::Missing(id))?;
        if let Some(f) = frame {
            m.frame = f;
        }
        if let Some(n) = name {
            m.name = n.to_string();
        }
        if let Some(c) = color {
            m.color = c;
        }
        self.sort();
        Ok(())
    }

    pub fn remove(&mut self, id: u32) -> Result<Marker, MarkerError> {
        let i = self.0.iter().position(|m| m.id == id).ok_or(MarkerError::Missing(id))?;
        Ok(self.0.remove(i))
    }

    /// The first marker after `frame`.
    pub fn next_after(&self, frame: f64) -> Option<&Marker> {
        self.0.iter().find(|m| m.frame > frame + 1e-6)
    }

    /// The last marker before `frame`.
    pub fn prev_before(&self, frame: f64) -> Option<&Marker> {
        self.0.iter().rev().find(|m| m.frame < frame - 1e-6)
    }

    /// The marker nearest `frame` within `reach` frames.
    pub fn near(&self, frame: f64, reach: f64) -> Option<&Marker> {
        self.0.iter().filter(|m| (m.frame - frame).abs() <= reach).min_by(|a, b| (a.frame - frame).abs().total_cmp(&(b.frame - frame).abs()))
    }

    /// Repair after reading a file: at most [`MAX_MARKERS`], finite frames, unique ids, names
    /// cut to [`MAX_NAME`] characters, colours in range, frame order.
    pub fn repair(&mut self) {
        self.0.truncate(MAX_MARKERS);
        let mut ids = std::collections::HashSet::new();
        self.0.retain(|m| m.frame.is_finite() && ids.insert(m.id));
        for m in &mut self.0 {
            m.frame = clamp_frame(m.frame);
            if m.name.chars().count() > MAX_NAME {
                m.name = m.name.chars().take(MAX_NAME).collect();
            }
            if m.color >= COLORS {
                m.color = 0;
            }
        }
        self.sort();
    }
}

/// The preview range: playback runs between these frames instead of the scene's range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviewRange {
    pub start: f64,
    pub end: f64,
}

impl PreviewRange {
    /// A range of finite frames with `start <= end`, if `start` and `end` make one.
    pub fn new(start: f64, end: f64) -> Option<PreviewRange> {
        (start.is_finite() && end.is_finite()).then(|| {
            let (a, b) = (clamp_frame(start), clamp_frame(end));
            PreviewRange { start: a.min(b), end: a.max(b) }
        })
    }

    /// Repaired after reading a file: `None` when it is not a range of numbers.
    pub fn repaired(self) -> Option<PreviewRange> {
        PreviewRange::new(self.start, self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_added_edited_and_found_in_frame_order() {
        let mut m = Markers::default();
        let b = m.add(20.0, "Contact", 2).unwrap();
        let a = m.add(5.0, "", 0).unwrap();
        assert_ne!(a, b);
        assert_eq!(m.all().iter().map(|x| x.frame).collect::<Vec<_>>(), vec![5.0, 20.0]);
        assert_eq!(m.next_after(5.0).map(|x| x.id), Some(b));
        assert_eq!(m.prev_before(20.0).map(|x| x.id), Some(a));
        assert!(m.next_after(20.0).is_none() && m.prev_before(5.0).is_none());
        m.edit(a, Some(30.0), Some("Pass"), Some(7)).unwrap();
        assert_eq!(m.all().last().map(|x| (x.id, x.name.as_str(), x.color)), Some((a, "Pass", 7)));
        assert_eq!(m.near(29.0, 2.0).map(|x| x.id), Some(a));
        assert_eq!(m.remove(b).map(|x| x.name), Ok("Contact".to_string()));
        assert_eq!(m.remove(b), Err(MarkerError::Missing(b)));
    }

    #[test]
    fn marker_bounds_are_enforced() {
        let mut m = Markers::default();
        let long = "x".repeat(MAX_NAME + 1);
        assert_eq!(m.add(1.0, &long, 0), Err(MarkerError::NameTooLong));
        assert_eq!(m.add(1.0, "a", COLORS), Err(MarkerError::BadColor(COLORS)));
        assert_eq!(m.add(f64::NAN, "a", 0), Err(MarkerError::BadFrame));
        // A name of exactly the limit, in characters, not bytes.
        assert!(m.add(1.0, &"é".repeat(MAX_NAME), 0).is_ok());
        for i in 1..MAX_MARKERS {
            m.add(i as f64, "", 0).unwrap();
        }
        assert_eq!(m.len(), MAX_MARKERS);
        assert_eq!(m.add(0.0, "one too many", 0), Err(MarkerError::Full));
        let id = m.all()[0].id;
        assert_eq!(m.edit(id, None, Some(&long), None), Err(MarkerError::NameTooLong));
        assert_eq!(m.edit(id, Some(f64::INFINITY), None, None), Err(MarkerError::BadFrame));
        assert_eq!(m.edit(id, None, None, Some(200)), Err(MarkerError::BadColor(200)));
    }

    #[test]
    fn a_hostile_file_is_repaired() {
        let json = format!(r#"[{{"id":1,"frame":1e300,"name":"{}","color":99}},{{"id":1,"frame":2}},{{"id":3,"frame":-4}}]"#, "n".repeat(MAX_NAME + 50));
        let mut m: Markers = serde_json::from_str(&json).unwrap();
        m.repair();
        assert_eq!(m.len(), 2, "duplicate ids go");
        let first = &m.all()[0];
        assert_eq!((first.id, first.frame), (3, -4.0));
        let big = &m.all()[1];
        assert_eq!(big.name.chars().count(), MAX_NAME);
        assert_eq!(big.color, 0);
        assert_eq!(big.frame, clamp_frame(1e300));
        assert_eq!(PreviewRange::new(30.0, 10.0), Some(PreviewRange { start: 10.0, end: 30.0 }));
        assert_eq!(PreviewRange { start: f64::NAN, end: 1.0 }.repaired(), None);
    }
}
