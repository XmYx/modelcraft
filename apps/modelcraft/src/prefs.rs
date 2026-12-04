//! User preferences through craft-settings (`config.toml` in the platform config folder, atomic
//! saves, debounced): navigation preset, recent files, snapping, brush size and shortcut overrides.

use serde::{Deserialize, Serialize};

/// Most recent files kept.
pub const MAX_RECENT: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// "alt", "middle" or "right".
    pub navigation: String,
    pub recent: Vec<String>,
    pub snap: bool,
    pub snap_move: f32,
    pub snap_rotate_deg: f32,
    pub snap_scale: f32,
    pub brush_px: f32,
    /// Brush presets the user saved (the built-in ones are not stored).
    pub brush_presets: Vec<modelcraft_engine::sculpt::preset::BrushPreset>,
    /// Store the undo history in saved files.
    pub keep_history: bool,
    /// Panel layouts per workspace (`model`, `sculpt`, `paint`), as JSON.
    pub layouts: std::collections::BTreeMap<String, String>,
    /// Open the agent control channel at start.
    pub allow_agents: bool,
    /// Action ids on the shelf.
    pub shelf: Vec<String>,
    /// Radial menu entries per ring, by action id (`crate::radial::Custom`).
    pub radial: std::collections::BTreeMap<String, Vec<String>>,
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_wire: bool,
    pub show_patches: bool,
    /// The tool rail at the window's left edge.
    pub tool_rail: bool,
    /// The mouse wheel zooms towards the pointer.
    pub zoom_to_pointer: bool,
    /// What rotate and scale turn around: "active", "centre" or "each".
    pub pivot: String,
    /// Subdivide Smooth Cages on the GPU in the viewport (when there is one).
    pub gpu_subdivision: bool,
    pub unit: crate::prefs_ui::Unit,
    /// Interface language code; `None` follows the system.
    pub language: Option<String>,
    #[serde(with = "craft_keymap::keymap::overrides_list")]
    pub shortcuts: craft_keymap::Overrides,
    /// The Asset Library's folders.
    pub asset_folders: Vec<String>,
    /// ModelCraft's own theme or mode over the suite's; `None` follows the suite.
    pub appearance: Option<craft_theme::AppChoice>,
    /// The transport under the view: the buttons it shows.
    pub transport: crate::transport::TransportPrefs,
    /// The width of the node panes' inspector, in points.
    pub node_inspector_width: f32,
    /// The UV Editor's inspector: whether it shows, and its width in points.
    pub uv_inspector: bool,
    pub uv_inspector_width: f32,
    /// Where each floating window was left: left, top, width, height ([`crate::window_places`]).
    pub window_places: std::collections::BTreeMap<String, crate::window_places::Place>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            navigation: "alt".into(),
            recent: Vec::new(),
            snap: false,
            snap_move: 0.25,
            snap_rotate_deg: 15.0,
            snap_scale: 0.1,
            brush_px: 60.0,
            brush_presets: Vec::new(),
            keep_history: true,
            layouts: Default::default(),
            allow_agents: false,
            shelf: Vec::new(),
            radial: Default::default(),
            show_grid: true,
            show_axes: true,
            show_wire: true,
            show_patches: false,
            tool_rail: true,
            zoom_to_pointer: true,
            pivot: "active".into(),
            gpu_subdivision: true,
            unit: Default::default(),
            language: None,
            shortcuts: Default::default(),
            asset_folders: Vec::new(),
            appearance: None,
            transport: Default::default(),
            node_inspector_width: crate::node_panes::INSPECTOR_WIDTH,
            uv_inspector: true,
            uv_inspector_width: crate::uv_ui::INSPECTOR_WIDTH,
            window_places: Default::default(),
        }
    }
}

impl craft_settings::Settings for Prefs {
    const APP_ID: &'static str = "modelcraft";
    const SCHEMA_VERSION: u32 = 1;
}

impl Prefs {
    /// Put a file at the top of the recent list.
    pub fn touch_recent(&mut self, path: &std::path::Path) {
        let p = path.display().to_string();
        self.recent.retain(|r| r != &p);
        self.recent.insert(0, p);
        self.recent.truncate(MAX_RECENT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_list_is_unique_and_bounded() {
        let mut p = Prefs::default();
        for i in 0..20 {
            p.touch_recent(std::path::Path::new(&format!("/x/{i}.modelcraft")));
        }
        p.touch_recent(std::path::Path::new("/x/5.modelcraft"));
        assert_eq!(p.recent.len(), MAX_RECENT);
        assert_eq!(p.recent[0], "/x/5.modelcraft");
        assert_eq!(p.recent.iter().filter(|r| r.ends_with("/5.modelcraft")).count(), 1);
    }
}
