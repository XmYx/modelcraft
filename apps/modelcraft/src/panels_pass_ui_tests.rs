//! kittest tests of the panel pass (UI pass, stream `mcui-panels`): the panes and panels driven by
//! keyboard, with their roles, names and states in the accessibility tree.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::app::{ModelApp, PanelId, Workspace};
use crate::args::Cli;
use crate::uv_ui::UvSelect;

fn harness() -> Harness<'static, ModelApp> {
    let ctx = egui::Context::default();
    let app = ModelApp::with_context(&ctx, Cli::default());
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h
}

fn palette(h: &mut Harness<'static, ModelApp>, text: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run();
    h.event(egui::Event::Text(text.to_string()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
}

/// The UV workspace with a cube selected.
fn uv_workspace() -> Harness<'static, ModelApp> {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    palette(&mut h, "UV Workspace");
    h.run();
    assert_eq!(h.state().workspace, Workspace::Uv);
    h
}

/// The UV Editor toolbar's controls, by accessible name.
const UV_BAR: [&str; 24] = [
    "UV Vertex",
    "UV Edge",
    "UV Face",
    "UV Island",
    "Select tool",
    "Move tool",
    "Rotate tool",
    "Scale tool",
    "Unwrap UVs",
    "Unwrap solver",
    "Pin",
    "Unpin",
    "Weld",
    "Mark Seam",
    "Clear Seam",
    "Relax UVs",
    "Straighten UVs",
    "Stitch UV Islands",
    "Transfer UVs",
    "Pack UV Islands",
    "Pack Options…",
    "Project UVs",
    "Frame",
    "UV Inspector",
];

#[test]
fn the_uv_workspace_docks_the_editor_beside_the_view_with_scene_and_properties_at_the_right() {
    let h = uv_workspace();
    let app = h.state();
    assert!(app.uv.open);
    let shown = app.layouts.shown_panels(Workspace::Uv);
    assert_eq!(shown, vec![PanelId::Tree, PanelId::Properties, PanelId::UvEditor]);
    // View and editor side by side, about half each; the scene's tab group to their right.
    assert!(!h.get_by_label_contains("UV canvas").accesskit_node().is_focused(), "a workspace switch takes no focus");
    let canvas = h.get_by_label_contains("UV canvas").rect();
    assert!(canvas.left() > 500.0, "the editor is right of the view: {canvas:?}");
    assert!(canvas.right() < 1500.0 - 250.0, "the scene and Properties are at the far right: {canvas:?}");
    assert_eq!(h.get_by_label_contains("UV canvas").accesskit_node().role(), Role::Canvas);
}

#[test]
fn every_uv_toolbar_command_is_on_the_bar_or_in_its_more_menu_and_modes_switch_by_keyboard() {
    let mut h = uv_workspace();
    // At 1500 points the bar does not hold everything: what does not fit is in More. (The
    // workspace's own strip has a Mark Seam too, so look for at least one of each name.)
    let on_bar: Vec<&str> = UV_BAR.iter().copied().filter(|n| h.query_all_by_label(n).count() > 0).collect();
    for n in ["UV Vertex", "UV Edge", "UV Face", "UV Island", "Select tool", "Move tool", "Rotate tool", "Scale tool"] {
        assert!(on_bar.contains(&n), "{n} is always on the bar");
    }
    // The current mode and tool show as on.
    assert_eq!(h.get_by_label("UV Vertex").accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(h.get_by_label("UV Face").accesskit_node().toggled(), Some(Toggled::False));
    assert_eq!(h.get_by_label("Move tool").accesskit_node().toggled(), Some(Toggled::True));
    // A mode by keyboard: focus its button and press Enter.
    h.get_by_label("UV Face").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().uv.mode, UvSelect::Face);
    assert_eq!(h.get_by_label("UV Face").accesskit_node().toggled(), Some(Toggled::True));
    // What does not fit goes to More, in order: the bar holds a leading run of the commands.
    h.get_by_label("More UV commands");
    // (The UV workspace's own strip also has Mark Seam, Clear Seam, Unwrap, Relax and Pack, so
    // those names say nothing about this bar.)
    let strip = ["Mark Seam", "Clear Seam", "Unwrap UVs", "Relax UVs", "Pack UV Islands"];
    let shown: Vec<bool> = UV_BAR.iter().filter(|n| !strip.contains(n)).map(|n| on_bar.contains(n)).collect();
    assert!(shown.windows(2).all(|w| w[0] || !w[1]), "only the last commands go to More: {on_bar:?}");
    assert!(h.query_by_label("Export UV Layout…").is_none(), "Export UV Layout is kept in More");
}

#[test]
fn the_uv_inspector_toggles_and_its_sections_close_by_keyboard() {
    let mut h = uv_workspace();
    h.get_by_role_and_label(Role::SpinButton, "Move U");
    h.get_by_label_contains("Islands: 6");
    // A section header closes its section with Enter.
    h.get_by_label("Measures").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.query_by_label_contains("Islands: 6").is_none(), "Measures closed");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label_contains("Islands: 6");
    // The command (the toolbar's toggle, wherever it is) hides the whole column; the canvas grows.
    let narrow = h.get_by_label_contains("UV canvas").rect().width();
    palette(&mut h, "UV Inspector");
    assert!(!h.state().uv.inspector);
    assert!(h.query_by_role_and_label(Role::SpinButton, "Move U").is_none());
    assert!(h.get_by_label_contains("UV canvas").rect().width() > narrow + 100.0);
    palette(&mut h, "UV Inspector");
    h.get_by_role_and_label(Role::SpinButton, "Move U");
}

#[test]
fn closing_the_uv_pane_closes_the_editor_and_its_shortcut_brings_it_back() {
    let mut h = uv_workspace();
    crate::dock::move_panel(h.state_mut(), PanelId::UvEditor, crate::dock::Move::Hide);
    h.run();
    h.run();
    assert!(!h.state().uv.open, "a closed pane is a closed editor");
    assert!(h.query_by_label_contains("UV canvas").is_none());
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::U);
    h.run();
    h.run();
    assert!(h.state().uv.open);
    assert!(h.state().layouts.shown(Workspace::Uv, PanelId::UvEditor));
    h.get_by_label_contains("UV canvas");
    // Window ▸ Panels lists it like any other pane.
    assert!(PanelId::ALL.contains(&PanelId::UvEditor));
}

#[test]
fn the_uv_inspector_preferences_load_from_an_older_file_and_are_held_to_their_range() {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    // A preferences file written before the inspector had settings.
    let old: crate::prefs::Prefs = serde_json::from_str(r#"{"navigation":"middle"}"#).unwrap_or_default();
    assert!(old.uv_inspector);
    app.apply_prefs(old);
    assert!(app.uv.inspector);
    assert_eq!(app.uv.inspector_width, crate::uv_ui::INSPECTOR_WIDTH);
    let wide = crate::prefs::Prefs { uv_inspector_width: 9_999.0, uv_inspector: false, ..Default::default() };
    app.apply_prefs(wide);
    assert!(!app.uv.inspector);
    assert_eq!(app.uv.inspector_width, crate::uv_ui::INSPECTOR_RANGE.1);
    let broken = crate::prefs::Prefs { uv_inspector_width: f32::NAN, ..Default::default() };
    app.apply_prefs(broken);
    assert_eq!(app.uv.inspector_width, crate::uv_ui::INSPECTOR_WIDTH);
}

/// The Sculpt workspace with a sphere being sculpted.
fn sculpt_workspace() -> Harness<'static, ModelApp> {
    let mut h = harness();
    palette(&mut h, "Add Sphere");
    palette(&mut h, "Sculpt Workspace");
    h.run();
    assert_eq!(h.state().workspace, Workspace::Sculpt);
    assert!(h.state().doc.sculpt.is_some(), "the sphere is being sculpted");
    h
}

#[test]
fn brush_tiles_are_toggle_buttons_picked_by_keyboard() {
    use modelcraft_engine::sculpt::BrushKind;
    let mut h = sculpt_workspace();
    let current = crate::actions::brush_label(h.state().brush.kind);
    assert_eq!(h.get_by_role_and_label(Role::Button, &current).accesskit_node().toggled(), Some(Toggled::True));
    let clay = crate::actions::brush_label(BrushKind::Clay);
    let tile = h.get_by_role_and_label(Role::Button, &clay);
    assert_eq!(tile.accesskit_node().toggled(), Some(Toggled::False));
    // Three to a row: the second and third tiles sit beside the first.
    let draw = h.get_by_role_and_label(Role::Button, &crate::actions::brush_label(BrushKind::Draw)).rect();
    let smooth = h.get_by_role_and_label(Role::Button, &crate::actions::brush_label(BrushKind::Smooth)).rect();
    let inflate = h.get_by_role_and_label(Role::Button, &crate::actions::brush_label(BrushKind::Inflate)).rect();
    assert!((draw.top() - smooth.top()).abs() < 1.0 && smooth.left() > draw.right(), "{draw:?} {smooth:?}");
    assert!(inflate.top() > draw.bottom(), "the fourth tile starts the second row");
    // Focus and Enter picks the brush; the tile shows it.
    h.get_by_role_and_label(Role::Button, &clay).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().brush.kind, BrushKind::Clay);
    assert_eq!(h.get_by_role_and_label(Role::Button, &clay).accesskit_node().toggled(), Some(Toggled::True));
    // The tools that add geometry are tiles too.
    h.get_by_role_and_label(Role::Button, "Insert Part");
    h.get_by_role_and_label(Role::Button, "Tube");
}

#[test]
fn the_sculpt_layout_tabs_the_scene_behind_brushes_and_the_settings_fold_by_keyboard() {
    let mut h = sculpt_workspace();
    let shown = h.state().layouts.shown_panels(Workspace::Sculpt);
    assert!(shown.contains(&PanelId::Brushes) && shown.contains(&PanelId::Tree), "{shown:?}");
    // Brushes is the tab in front: its tiles are on screen.
    h.get_by_role_and_label(Role::ComboBox, "Falloff");
    // A section heading closes its settings with Enter, and opens them again.
    h.get_by_label("Presets").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.query_by_label("Hard edge, brush preset").is_none(), "Presets closed");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label("Hard edge, brush preset");
    // (Stroke and Symmetry share their names with a field and a command: at least one each.)
    for heading in ["Stroke", "Symmetry", "Surface Detail", "Detail Levels", "Shape Layers"] {
        assert!(h.query_all_by_label(heading).count() >= 1, "{heading}");
    }
    h.get_by_role_and_label(Role::SpinButton, "Radial copies");
}

#[test]
fn detail_levels_and_shape_layers_are_lists_with_the_current_row_marked() {
    let mut h = sculpt_workspace();
    // One row per level, the current one marked.
    let level0 = h.get_by_label_contains("Level 0,");
    assert_eq!(level0.accesskit_node().toggled(), Some(Toggled::True));
    palette(&mut h, "Detail Level Up");
    h.run();
    assert_eq!(h.get_by_label_contains("Level 1,").accesskit_node().toggled(), Some(Toggled::True));
    // Picking the base row by keyboard steps back down to it.
    h.get_by_label("Level 0").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.sculpt_layer(h.state().doc.sculpt.as_ref().unwrap().id).unwrap().level, 0);
    assert_eq!(h.get_by_label_contains("Level 0,").accesskit_node().toggled(), Some(Toggled::True));
    // Shape layers: with none, one line says how to start; with one, the base and the layer rows.
    h.get_by_label_contains("No shape layers");
    palette(&mut h, "Add Shape Layer");
    h.run();
    h.get_by_role_and_label(Role::RadioButton, "Base sculpt");
    let layer = h.get_by_role_and_label(Role::RadioButton, "Shape 1, shape layer");
    assert_eq!(layer.accesskit_node().toggled(), Some(Toggled::True), "the new layer records the strokes");
}

/// The Paint workspace with a cube selected.
fn paint_workspace() -> Harness<'static, ModelApp> {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    palette(&mut h, "Paint Workspace");
    h.run();
    assert_eq!(h.state().workspace, Workspace::Paint);
    h
}

#[test]
fn the_paint_panel_has_a_visual_picker_driven_by_keyboard_and_remembers_recent_colours() {
    let mut h = paint_workspace();
    let before = h.state().paint.rgba;
    // The picker's square and hue strip from craft-color-ui, the fields still under it.
    let area = h.get_by_label("Saturation and brightness");
    area.focus();
    h.run();
    h.key_press(Key::ArrowLeft);
    h.run();
    h.key_press(Key::ArrowLeft);
    h.run();
    h.run();
    let after = h.state().paint.rgba;
    assert_ne!(after, before, "the arrow keys move the picker and change the colour");
    assert_eq!(after[3], before[3], "the picker leaves the alpha alone");
    h.get_by_role_and_label(Role::SpinButton, "Red");
    h.get_by_label("Hex colour");
    // A swatch by keyboard; the colours before it are in the recent row.
    h.get_by_label("Swatch #588EF0").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(&h.state().paint.rgba[..3], &[0x58, 0x8E, 0xF0]);
    let recent = format!("Recent colour #{:02X}{:02X}{:02X}", after[0], after[1], after[2]);
    h.get_by_label(&recent).focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(&h.state().paint.rgba[..3], &after[..3], "a recent colour picks it again");
    assert!(h.state().paint.recent.len() <= crate::paint_ui::RECENT);
}

#[test]
fn the_paint_panel_folds_into_sections_and_properties_is_tabbed_behind_it() {
    let mut h = paint_workspace();
    let shown = h.state().layouts.shown_panels(Workspace::Paint);
    assert!(shown.contains(&PanelId::Paint) && shown.contains(&PanelId::Properties), "{shown:?}");
    for heading in ["Colour", "Brush", "Paint and Fill", "Materials on Surface", "Texture Layers", "Projection"] {
        assert!(h.get_all_by_label(heading).count() >= 1, "{heading}");
    }
    h.get_by_label("Texture Layers").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert!(h.query_by_role_and_label(Role::CheckBox, "Paint texture layers").is_none(), "Texture Layers closed");
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Paint texture layers");
}

#[test]
fn recent_colours_keep_eight_others_newest_first_without_repeats() {
    let mut recent = Vec::new();
    for i in 0..12u8 {
        crate::paint_ui::remember(&mut recent, [i, 0, 0]);
    }
    crate::paint_ui::remember(&mut recent, [5, 0, 0]);
    assert_eq!(recent.len(), crate::paint_ui::RECENT);
    assert_eq!(recent[0], [5, 0, 0]);
    assert_eq!(recent.iter().filter(|c| **c == [5, 0, 0]).count(), 1);
}

#[test]
fn preferences_are_a_category_list_with_pages_and_the_search_filters_both() {
    let mut h = harness();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    h.run();
    assert!(h.state().prefs_window.open);
    // Every category is listed; the first page is shown and holds the focus.
    for p in crate::prefs_ui::Page::ALL {
        h.get_by_label(&p.label());
    }
    assert!(h.get_by_role_and_label(Role::ComboBox, "Language").is_focused());
    assert!(h.query_by_role_and_label(Role::CheckBox, "Show the ground grid").is_none(), "one page at a time");
    // A category by keyboard.
    h.get_by_label("Display").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().prefs_window.page, crate::prefs_ui::Page::Display);
    assert_eq!(h.get_by_label("Display").accesskit_node().toggled(), Some(Toggled::True));
    h.get_by_role_and_label(Role::CheckBox, "Show the ground grid");
    // The search narrows the list to the pages that hold a match, and the page to its settings.
    h.get_by_label("Search preferences").focus();
    h.run();
    h.event(egui::Event::Text("triad".into()));
    h.run();
    h.run();
    assert!(h.query_by_label("Interface").is_none() && h.query_by_label("Quick Bar").is_none());
    h.get_by_role_and_label(Role::CheckBox, "Show the axis triad");
    assert!(h.query_by_role_and_label(Role::CheckBox, "Show the ground grid").is_none());
    h.state_mut().prefs_window.search = "zzzz".into();
    h.run();
    h.get_by_label_contains("No setting matches");
}

#[test]
fn windows_remember_their_place_and_an_older_preferences_file_still_loads() {
    let ctx = egui::Context::default();
    let mut app = ModelApp::with_context(&ctx, Cli::default());
    // Written before windows kept their places: nothing remembered, every window opens as before.
    let old: crate::prefs::Prefs = serde_json::from_str(r#"{"navigation":"alt","show_grid":false}"#).unwrap_or_default();
    assert!(old.window_places.is_empty() && !old.show_grid);
    app.apply_prefs(old);
    assert!(app.window_places.is_empty());
    // A saved place comes back; an unknown window or a damaged place is dropped.
    let mut p = crate::prefs::Prefs::default();
    p.window_places.insert("layers".into(), [200.0, 150.0, 360.0, 300.0]);
    p.window_places.insert("gone".into(), [0.0, 0.0, 300.0, 300.0]);
    p.window_places.insert("scripts".into(), [f32::NAN, 0.0, 300.0, 300.0]);
    app.apply_prefs(p);
    assert_eq!(app.window_places.len(), 1);
    // The window opens there, held to the screen.
    let mut h = Harness::builder()
        .with_context_setup(crate::framework::install_headless)
        .with_size(egui::vec2(1500.0, 950.0))
        .build_ui_state(|ui, app: &mut ModelApp| app.draw(ui), app);
    h.run();
    h.state_mut().organize.layers_open = true;
    h.run();
    h.run();
    let at = h.state().window_places.get("layers").copied().unwrap_or_default();
    assert!((at[0] - 200.0).abs() < 1.0 && (at[1] - 150.0).abs() < 1.0, "the Layers window opened where it was left: {at:?}");
}

#[test]
fn empty_panels_say_in_one_line_what_to_do() {
    let h = harness();
    // A new document in Model: nothing selected, nothing done.
    h.get_by_label_contains("Nothing selected: pick an object");
    h.get_by_label_contains("Nothing to undo yet: each change");
}

/// The Look At tag's target of `id`.
fn look_at_target(h: &Harness<'static, ModelApp>, id: modelcraft_engine::scene::ObjectId) -> Option<modelcraft_engine::scene::ObjectId> {
    h.state().doc.scene.get(id).and_then(|o| {
        o.tags.iter().find_map(|t| match t {
            modelcraft_engine::scene::Tag::LookAt { target, .. } => Some(*target),
            _ => None,
        })
    })
}

#[test]
fn a_link_field_is_picked_in_the_view_canceled_with_escape_and_cleared_by_keyboard() {
    let mut h = harness();
    palette(&mut h, "Add Cube");
    let a = h.state().selection[0];
    palette(&mut h, "Add Sphere");
    let b = h.state().selection[0];
    palette(&mut h, "Add Cylinder");
    let c = h.state().selection[0];
    h.state_mut().selection = vec![a, b];
    palette(&mut h, "Add Look At Tag");
    assert_eq!(look_at_target(&h, a), Some(b));
    h.state_mut().select_only(a);
    h.run();
    h.run();
    // Pick in the View: the button starts the pick (by keyboard) and shows it is on.
    h.get_by_label("Pick Look At target in the View").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().link_pick.active.is_some(), "the pick is on");
    assert_eq!(h.get_by_label("Pick Look At target in the View").accesskit_node().toggled(), Some(Toggled::True));
    // Escape cancels it; nothing changes.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().link_pick.active.is_none());
    assert_eq!(look_at_target(&h, a), Some(b));
    // Again, and a click in the view on the cylinder (the view's pick, as `click_select` finds it)
    // sets the target; the selection stays on the cube.
    h.get_by_label("Pick Look At target in the View").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(crate::link_field::view_click(h.state_mut(), |app| app.selection = vec![c]));
    h.run();
    h.run();
    assert_eq!(look_at_target(&h, a), Some(c), "the picked object is the target");
    assert_eq!(h.state().selection, vec![a], "the selection is left alone");
    // The object itself is refused (it cannot look at itself).
    h.get_by_label("Pick Look At target in the View").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(crate::link_field::view_click(h.state_mut(), |app| app.selection = vec![a]));
    h.run();
    h.run();
    assert_eq!(look_at_target(&h, a), Some(c));
    // Clear, by keyboard: a Look At always has a target, so clearing it removes the tag.
    h.get_by_label("Clear Look At target").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(look_at_target(&h, a), None);
}

#[test]
fn an_empty_scene_says_what_to_do_and_adds_an_object_from_its_button() {
    let mut h = harness();
    h.get_by_label_contains("The scene is empty: add an object to start.");
    h.get_by_label("Add Object…").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_label("Add Cube").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    assert_eq!(h.state().doc.scene.len(), 1, "the button's menu added a cube");
    assert!(h.query_by_label_contains("The scene is empty").is_none());
}

#[test]
fn a_window_with_no_saved_place_opens_inside_the_view() {
    let mut h = harness();
    let view = h.state().window_places.clone();
    assert!(view.is_empty());
    h.state_mut().organize.layers_open = true;
    h.run();
    h.run();
    h.run();
    let at = h.state().window_places.get("layers").copied().unwrap_or_default();
    let area: egui::Rect = h.ctx.data(|d| d.get_temp(egui::Id::unique("modelcraft-view-area"))).unwrap_or(egui::Rect::NOTHING);
    assert!(area.is_positive(), "the view's rectangle is known");
    assert!(at[0] >= area.left() && at[1] >= area.top(), "the Layers window opened inside the view {area:?}: {at:?}");
}
