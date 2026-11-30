//! Saved views: named viewport cameras kept with the project, so a view can be gone back to.
//!
//! A saved view is the orbit camera of a viewport (what it circles, its two angles, its distance
//! and lens), not an object: it is not drawn, rendered or keyed. Values read from a file are made
//! finite and clamped; the list and the names are bounded.

use serde::{Deserialize, Serialize};

/// Most saved views a project keeps.
pub const MAX_VIEWS: usize = 64;
/// Longest name of a saved view, in characters.
pub const MAX_VIEW_NAME: usize = 128;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub name: String,
    /// The point the view circles.
    pub target: [f32; 3],
    /// Turn about the up axis and tilt, in radians.
    pub yaw: f32,
    pub pitch: f32,
    /// From the eye to the target.
    pub distance: f32,
    /// Vertical angle of view in radians (perspective); the height seen comes from it too.
    pub fov_y: f32,
    #[serde(default)]
    pub orthographic: bool,
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

impl SavedView {
    /// The view with every number finite and in range and the name trimmed and bounded; `None`
    /// when the name is empty.
    pub fn sanitized(&self) -> Option<SavedView> {
        let name: String = self.name.trim().chars().take(MAX_VIEW_NAME).collect();
        if name.is_empty() {
            return None;
        }
        Some(SavedView {
            name,
            target: self.target.map(|c| finite_or(c, 0.0).clamp(-1e6, 1e6)),
            yaw: finite_or(self.yaw, 0.0).rem_euclid(std::f32::consts::TAU),
            pitch: finite_or(self.pitch, 0.0).clamp(-1.55, 1.55),
            distance: finite_or(self.distance, 5.0).clamp(1e-3, 1e6),
            fov_y: finite_or(self.fov_y, 0.8).clamp(0.01, 3.0),
            orthographic: self.orthographic,
        })
    }
}

/// Put `view` in the list, replacing the one with its name; refused when the list is full.
pub fn save(views: &mut Vec<SavedView>, view: &SavedView) -> Result<(), String> {
    let view = view.sanitized().ok_or_else(|| "a saved view needs a name".to_string())?;
    if let Some(slot) = views.iter_mut().find(|v| v.name == view.name) {
        *slot = view;
    } else if views.len() >= MAX_VIEWS {
        return Err(format!("a project keeps at most {MAX_VIEWS} saved views"));
    } else {
        views.push(view);
    }
    Ok(())
}

/// Clean the list read from a file: valid views only, unique names, at most [`MAX_VIEWS`].
pub(crate) fn repair(views: &mut Vec<SavedView>) {
    let mut out: Vec<SavedView> = Vec::new();
    for v in views.iter().take(MAX_VIEWS * 4) {
        if let Some(v) = v.sanitized()
            && !out.iter().any(|o| o.name == v.name)
            && out.len() < MAX_VIEWS
        {
            out.push(v);
        }
    }
    *views = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(name: &str) -> SavedView {
        SavedView { name: name.into(), target: [0.0; 3], yaw: 0.5, pitch: 0.3, distance: 4.0, fov_y: 0.8, orthographic: false }
    }

    #[test]
    fn saving_replaces_by_name_and_stops_at_the_cap() {
        let mut v = Vec::new();
        save(&mut v, &view("Front")).unwrap();
        let mut moved = view("Front");
        moved.distance = 9.0;
        save(&mut v, &moved).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].distance, 9.0);
        for i in 1..MAX_VIEWS {
            save(&mut v, &view(&format!("V{i}"))).unwrap();
        }
        assert!(save(&mut v, &view("one too many")).is_err());
        assert!(save(&mut v, &view("   ")).is_err(), "a name is needed");
    }

    #[test]
    fn hostile_values_from_a_file_are_made_safe() {
        let mut bad = view("x");
        bad.target = [f32::NAN, f32::INFINITY, -1e30];
        bad.pitch = 99.0;
        bad.distance = -3.0;
        bad.fov_y = f32::NAN;
        let mut list = vec![bad, view("x"), view(""), view(&"n".repeat(10_000))];
        list.extend((0..500).map(|i| view(&format!("v{i}"))));
        repair(&mut list);
        assert!(list.len() <= MAX_VIEWS);
        let first = &list[0];
        assert!(first.target.iter().all(|c| c.is_finite()));
        assert!(first.pitch <= 1.55 && first.distance > 0.0 && first.fov_y.is_finite());
        assert_eq!(list.iter().filter(|v| v.name == "x").count(), 1, "names stay unique");
        assert!(list.iter().all(|v| v.name.chars().count() <= MAX_VIEW_NAME && !v.name.is_empty()));
    }
}
