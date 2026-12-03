//! Motion clips: non-linear animation.
//!
//! A [`Clip`] is a piece of animation lifted off the timeline: the curves of some attributes over
//! a frame range, kept in the scene's clip library. A [`Strip`] places a clip on the timeline: it
//! starts at a frame, plays at a speed, repeats a number of cycles, and blends in and out over
//! some frames with a weight. Strips are applied in order on top of the base curves and below the
//! animation layers: each moves the value from what is below it towards the clip's value by its
//! weight (times the blend ramps), so overlapping strips blend one into the next. Outside every
//! strip an attribute keeps its own curve, or its stored value.

use std::sync::Arc;

use modelcraft_anim::Curve;
use serde::{Deserialize, Serialize};

use crate::{ObjectId, attr};

/// Most clips in a scene.
pub const MAX_CLIPS: usize = 1024;
/// Most strips on the timeline.
pub const MAX_STRIPS: usize = 4096;
/// Most attribute curves in one clip.
pub const MAX_CLIP_TRACKS: usize = 4096;
/// Longest clip name.
pub const MAX_NAME: usize = 128;
/// Speeds and cycles are kept within these.
pub const MIN_SPEED: f64 = 0.01;
pub const MAX_SPEED: f64 = 100.0;
pub const MAX_CYCLES: f64 = 1000.0;

fn one() -> f64 {
    1.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_false(v: &bool) -> bool {
    !*v
}

/// One attribute's curve in a clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipTrack {
    pub target: ObjectId,
    pub path: String,
    pub curve: Arc<Curve>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub name: String,
    /// The frame range the clip covers in its own time.
    pub start: f64,
    pub end: f64,
    pub tracks: Vec<ClipTrack>,
}

impl Clip {
    pub fn length(&self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

/// A clip placed on the timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Strip {
    pub clip: u32,
    /// The scene frame the clip's first frame plays at.
    pub start: f64,
    /// Clip frames per scene frame.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f64,
    /// How many times the clip plays back to back (a fraction plays part of the last pass).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub cycles: f64,
    /// How far the strip moves values towards the clip's (0..1).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub weight: f64,
    /// Scene frames over which the weight ramps up at the start and down at the end.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blend_in: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blend_out: f64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
}

impl Strip {
    pub fn new(clip: u32, start: f64) -> Strip {
        Strip { clip, start, speed: 1.0, cycles: 1.0, weight: 1.0, blend_in: 0.0, blend_out: 0.0, mute: false }
    }

    /// The scene frame the strip ends at for a clip `length` frames long.
    pub fn end(&self, length: f64) -> f64 {
        self.start + length / self.speed.max(MIN_SPEED) * self.cycles.max(0.0)
    }

    /// The clip-local frame and the blend weight at scene `frame`, or `None` outside the strip.
    pub fn sample(&self, clip: &Clip, frame: f64) -> Option<(f64, f64)> {
        if self.mute || !frame.is_finite() {
            return None;
        }
        let len = clip.length();
        let end = self.end(len);
        if frame < self.start || frame > end {
            return None;
        }
        let along = (frame - self.start) * self.speed.max(MIN_SPEED);
        // Within a cycle; the very end of the last cycle is the clip's last frame, not its first.
        let local = if len <= 0.0 {
            0.0
        } else if frame >= end {
            let rest = (self.cycles.max(0.0) * len) % len;
            if rest > 1e-9 { rest } else { len }
        } else {
            along % len
        };
        let mut w = self.weight.clamp(0.0, 1.0);
        if self.blend_in > 0.0 {
            w *= ((frame - self.start) / self.blend_in).clamp(0.0, 1.0);
        }
        if self.blend_out > 0.0 {
            w *= ((end - frame) / self.blend_out).clamp(0.0, 1.0);
        }
        Some((clip.start + local, w))
    }

    /// The same strip with every number finite and within its range.
    pub fn sanitized(mut self) -> Strip {
        let fix = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.start = fix(self.start, -1e7, 1e7, 0.0);
        self.speed = fix(self.speed, MIN_SPEED, MAX_SPEED, 1.0);
        self.cycles = fix(self.cycles, 0.0, MAX_CYCLES, 1.0);
        self.weight = fix(self.weight, 0.0, 1.0, 1.0);
        self.blend_in = fix(self.blend_in, 0.0, 1e6, 0.0);
        self.blend_out = fix(self.blend_out, 0.0, 1e6, 0.0);
        self
    }
}

/// The clip library and the strips on the timeline.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Clips {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strips: Vec<Strip>,
    #[serde(default)]
    pub next_id: u32,
}

impl Clips {
    pub fn is_empty(&self) -> bool {
        self.clips.is_empty() && self.strips.is_empty()
    }

    pub fn clip(&self, id: u32) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    /// Add a clip and give it an id.
    pub fn add(&mut self, mut clip: Clip) -> Option<u32> {
        if self.clips.len() >= MAX_CLIPS {
            return None;
        }
        self.next_id = self.next_id.saturating_add(1).max(self.clips.iter().map(|c| c.id).max().unwrap_or(0) + 1);
        clip.id = self.next_id;
        self.clips.push(clip);
        Some(self.next_id)
    }

    /// Every attribute a strip on the timeline drives: `(object, path)`, each once.
    pub fn driven(&self) -> Vec<(ObjectId, &str)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for s in &self.strips {
            let Some(c) = self.clip(s.clip) else { continue };
            for t in &c.tracks {
                if seen.insert((t.target, t.path.as_str())) {
                    out.push((t.target, t.path.as_str()));
                }
            }
        }
        out
    }

    /// Whether a strip drives an attribute of `id` named in `paths`.
    pub fn drives(&self, id: ObjectId, paths: &[&str]) -> bool {
        self.strips.iter().filter_map(|s| self.clip(s.clip)).any(|c| c.tracks.iter().any(|t| t.target == id && paths.contains(&t.path.as_str())))
    }

    /// `below` (the base value, if any) with every strip covering `frame` applied in order.
    pub fn apply(&self, id: ObjectId, path: &str, frame: f64, below: Option<f64>) -> Option<f64> {
        let mut v = below;
        for s in &self.strips {
            let Some(c) = self.clip(s.clip) else { continue };
            let Some(t) = c.tracks.iter().find(|t| t.target == id && t.path == path) else { continue };
            let Some((local, w)) = s.sample(c, frame) else { continue };
            let Some(x) = t.curve.eval(local) else { continue };
            v = Some(match v {
                Some(b) => b + (x - b) * w,
                None => x,
            });
        }
        v
    }

    pub fn remove_object(&mut self, id: ObjectId) {
        for c in &mut self.clips {
            c.tracks.retain(|t| t.target != id);
        }
    }

    /// Repair clips read from a file; `exists` says which objects are still there.
    pub fn repair(&mut self, exists: impl Fn(ObjectId) -> bool) {
        self.clips.truncate(MAX_CLIPS);
        let mut ids = std::collections::HashSet::new();
        self.clips.retain(|c| c.id != 0 && ids.insert(c.id));
        for c in &mut self.clips {
            c.name = c.name.chars().take(MAX_NAME).collect();
            if !c.start.is_finite() || !c.end.is_finite() || c.end < c.start {
                (c.start, c.end) = (0.0, 0.0);
            }
            c.tracks.truncate(MAX_CLIP_TRACKS);
            let mut seen = std::collections::HashSet::new();
            c.tracks.retain(|t| exists(t.target) && !t.path.is_empty() && t.path.len() <= attr::MAX_PATH && seen.insert((t.target, t.path.clone())));
            for t in &mut c.tracks {
                Arc::make_mut(&mut t.curve).sanitize();
            }
        }
        self.strips.truncate(MAX_STRIPS);
        self.strips.retain(|s| ids.contains(&s.clip));
        for s in &mut self.strips {
            *s = s.clone().sanitized();
        }
        self.next_id = self.next_id.max(self.clips.iter().map(|c| c.id).max().unwrap_or(0));
    }
}
