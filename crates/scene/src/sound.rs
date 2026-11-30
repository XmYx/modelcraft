//! The scene's soundtrack: one sound file played with the timeline.
//!
//! The scene keeps only where the file is and how it lines up: the file is linked, not copied
//! into the project, and the app decodes it to draw its waveform and play it in step with the
//! frames. A missing or unreadable file leaves the setting in place and is reported where it is
//! shown.

use serde::{Deserialize, Serialize};

/// Longest path kept, in bytes.
pub const MAX_PATH: usize = 4096;

fn one() -> f32 {
    1.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundTrack {
    /// The sound file (WAV, AIFF, MP3, AAC/M4A, Opus and the other formats craft-audio reads).
    pub path: String,
    /// The scene frame the sound's first sample plays at.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start: f64,
    /// Loudness, 0 (silent) to 2 (twice as loud).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub gain: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
}

impl SoundTrack {
    pub fn new(path: &str) -> SoundTrack {
        SoundTrack { path: path.to_string(), start: 0.0, gain: 1.0, mute: false }
    }

    /// Repair one read from a file; `false` when it cannot be used.
    pub fn sanitize(&mut self) -> bool {
        if self.path.trim().is_empty() || self.path.len() > MAX_PATH {
            return false;
        }
        self.start = modelcraft_anim::clock::clamp_frame(if self.start.is_finite() { self.start } else { 0.0 });
        self.gain = if self.gain.is_finite() { self.gain.clamp(0.0, 2.0) } else { 1.0 };
        true
    }

    /// The file's name, for showing.
    pub fn file_name(&self) -> String {
        std::path::Path::new(&self.path).file_name().and_then(|n| n.to_str()).unwrap_or(&self.path).to_string()
    }
}
