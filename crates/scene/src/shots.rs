//! The camera sequencer: a shot list that says which camera the film looks through when.
//!
//! A [`Shot`] names a camera object and a range of scene frames. While the current frame is in a
//! shot, the scene's render camera is that shot's camera ([`crate::Scene::render_camera`]), so
//! frame renders, the render view and previews cut from camera to camera as the shots say.
//! Outside every shot the render camera chosen in the render settings is used, as before. Where
//! shots overlap, the one that starts first wins.

use serde::{Deserialize, Serialize};

use crate::{ObjectId, Scene};

/// Most shots in a scene.
pub const MAX_SHOTS: usize = 2048;
/// Longest shot name.
pub const MAX_NAME: usize = 128;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub name: String,
    pub camera: ObjectId,
    /// The first and last scene frames of the shot.
    pub start: f64,
    pub end: f64,
}

impl Shot {
    pub fn covers(&self, frame: f64) -> bool {
        frame >= self.start && frame <= self.end
    }
}

/// Keep shots finite and in order (by start), drop those whose camera is gone.
pub fn repair(shots: &mut Vec<Shot>, is_camera: impl Fn(ObjectId) -> bool) {
    shots.truncate(MAX_SHOTS);
    shots.retain(|s| is_camera(s.camera) && s.start.is_finite() && s.end.is_finite());
    for s in shots.iter_mut() {
        s.name = s.name.chars().take(MAX_NAME).collect();
        if s.end < s.start {
            std::mem::swap(&mut s.start, &mut s.end);
        }
    }
    sort(shots);
}

/// Order shots by start (stable, so equal starts keep their order).
pub fn sort(shots: &mut [Shot]) {
    shots.sort_by(|a, b| a.start.total_cmp(&b.start));
}

impl Scene {
    /// The shot the frame is in, if any: the first in the list that covers it and whose camera
    /// is still a camera.
    pub fn shot_at(&self, frame: f64) -> Option<(usize, &Shot)> {
        self.shots.iter().enumerate().find(|(_, s)| s.covers(frame) && self.camera_data(s.camera).is_some())
    }
}
