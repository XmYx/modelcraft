//! Floating windows remember their place and size between runs: one entry per window in the
//! preferences (`window_places`), keyed by a stable name. A saved place is held to the screen
//! when it is used, so a window saved on a monitor that is gone still opens where it can be seen;
//! a damaged entry (not finite, too small) is ignored.

use std::collections::BTreeMap;

/// The windows that remember their place, by preference key.
pub const KEYS: [&str; 12] = [
    "layers",
    "scripts",
    "plugins",
    "preferences",
    "picture-viewer",
    "render-settings",
    "bake-maps",
    "pose-library",
    "character-sets",
    "motion-path",
    "camera-sequencer",
    "capture-preview",
];

/// The smallest side a remembered window keeps.
const MIN_SIDE: f32 = 80.0;

/// What is kept of a window: left, top, width and height in points.
pub type Place = [f32; 4];

/// A saved place, held to `screen`: at most the screen's size, moved to lie on it. `None` for a
/// damaged one.
pub fn held(place: Place, screen: egui::Rect) -> Option<egui::Rect> {
    if !place.iter().all(|v| v.is_finite()) || place[2] < MIN_SIDE || place[3] < MIN_SIDE || !screen.is_positive() {
        return None;
    }
    let size = egui::vec2(place[2].min(screen.width()), place[3].min(screen.height()));
    let left = place[0].clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
    let top = place[1].clamp(screen.top(), (screen.bottom() - size.y).max(screen.top()));
    Some(egui::Rect::from_min_size(egui::pos2(left, top), size))
}

/// The saved places read from the preferences: only the known windows, damaged entries dropped.
pub fn cleaned(saved: &BTreeMap<String, Place>) -> BTreeMap<String, Place> {
    saved
        .iter()
        .filter(|(k, p)| KEYS.contains(&k.as_str()) && p.iter().all(|v| v.is_finite()) && p[2] >= MIN_SIDE && p[3] >= MIN_SIDE)
        .map(|(k, p)| (k.clone(), *p))
        .collect()
}

/// `w` placed where window `key` was last left, when it has a saved place; otherwise opened
/// inside the 3D view's rectangle, clear of the menu bar, the toolbars and the workspace tabs.
pub fn place<'a>(places: &BTreeMap<String, Place>, ctx: &egui::Context, key: &'static str, w: egui::Window<'a>) -> egui::Window<'a> {
    match places.get(key).and_then(|p| held(*p, ctx.content_rect())) {
        Some(rect) => w.default_rect(rect),
        None => match ctx.data(|d| d.get_temp::<egui::Rect>(view_id())) {
            Some(view) => w.default_pos(first_place(view)),
            None => w,
        },
    }
}

fn view_id() -> egui::Id {
    egui::Id::unique("modelcraft-view-area")
}

/// Keeps the 3D view's rectangle as drawn this pass.
pub fn note_view(ctx: &egui::Context, rect: egui::Rect) {
    if rect.is_finite() && rect.is_positive() {
        ctx.data_mut(|d| d.insert_temp(view_id(), rect));
    }
}

/// Where a window with no saved place opens: a little in from the view's top left corner.
pub fn first_place(view: egui::Rect) -> egui::Pos2 {
    view.min + egui::vec2(24.0, 24.0)
}

/// Keeps where window `key` (shown with the area id `id`) is: called from inside the window, so
/// it reads the place the window had when the pass began.
pub fn seen(places: &mut BTreeMap<String, Place>, ctx: &egui::Context, key: &'static str, id: egui::Id) {
    record(places, key, ctx.memory(|m| m.area_rect(id)));
}

/// Keeps where window `key` is now.
pub fn record(places: &mut BTreeMap<String, Place>, key: &'static str, rect: Option<egui::Rect>) {
    let Some(r) = rect.filter(|r| r.is_finite() && r.width() >= MIN_SIDE && r.height() >= MIN_SIDE) else { return };
    let new = [r.left(), r.top(), r.width(), r.height()];
    let moved = places.get(key).is_none_or(|old| old.iter().zip(new).any(|(a, b)| (a - b).abs() > 0.5));
    if moved {
        places.insert(key.to_string(), new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1500.0, 950.0))
    }

    #[test]
    fn a_saved_place_is_held_to_the_screen() {
        // On the screen: kept.
        assert_eq!(held([100.0, 80.0, 400.0, 300.0], screen()), Some(egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(400.0, 300.0))));
        // Saved on a monitor to the right that is gone: moved back on, its size kept.
        let r = held([3000.0, 2000.0, 400.0, 300.0], screen()).unwrap();
        assert!(screen().contains_rect(r) && r.width() == 400.0, "{r:?}");
        // Larger than the screen: shrunk to it.
        let r = held([-50.0, -50.0, 4000.0, 4000.0], screen()).unwrap();
        assert_eq!(r, screen());
        // Damaged: ignored.
        assert_eq!(held([f32::NAN, 0.0, 400.0, 300.0], screen()), None);
        assert_eq!(held([0.0, 0.0, 10.0, 300.0], screen()), None);
    }

    #[test]
    fn only_known_windows_and_sound_places_are_read_or_kept() {
        let mut saved = BTreeMap::new();
        saved.insert("layers".to_string(), [10.0, 10.0, 300.0, 200.0]);
        saved.insert("nonsense".to_string(), [10.0, 10.0, 300.0, 200.0]);
        saved.insert("scripts".to_string(), [f32::INFINITY, 10.0, 300.0, 200.0]);
        let clean = cleaned(&saved);
        assert_eq!(clean.keys().collect::<Vec<_>>(), vec!["layers"]);
        let mut places = clean;
        record(&mut places, "plugins", Some(egui::Rect::from_min_size(egui::pos2(5.0, 6.0), egui::vec2(320.0, 240.0))));
        assert_eq!(places.get("plugins"), Some(&[5.0, 6.0, 320.0, 240.0]));
        record(&mut places, "plugins", Some(egui::Rect::from_min_size(egui::pos2(5.0, 6.0), egui::vec2(20.0, 20.0))));
        assert_eq!(places.get("plugins"), Some(&[5.0, 6.0, 320.0, 240.0]), "a collapsed window does not overwrite its place");
    }
}
