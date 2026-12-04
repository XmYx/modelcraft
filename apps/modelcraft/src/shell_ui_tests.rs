//! The suite look: Preferences > Appearance picks ModelCraft's theme and mode over the suite's,
//! by keyboard, and the window follows at once.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::app::ModelApp;
use crate::ui_tests::harness;

/// Picks `option` of a combo box from the keyboard: focus the box and open its list with Space,
/// focus the option and take it with Space, then close the list from the box again (egui leaves
/// it open after a keyboard pick).
fn pick(h: &mut Harness<'static, ModelApp>, combo: &str, option: &str) {
    let toggle = |h: &mut Harness<'static, ModelApp>| {
        h.get_by_role_and_label(Role::ComboBox, combo).focus();
        h.run();
        h.key_press(Key::Space);
        h.run();
    };
    toggle(h);
    h.get_by_label(option).focus();
    h.run();
    h.key_press(Key::Space);
    h.run();
    toggle(h);
    assert!(h.query_by_label(option).is_none() || h.query_all_by_label(option).count() == 0, "the {combo} list closed");
}

#[test]
fn the_app_starts_on_the_suite_theme_dark_and_compact() {
    let mut h = harness();
    h.run();
    let shown = &h.state().shown;
    assert_eq!(shown.theme.as_ref().map(|t| t.id.as_str().to_string()), Some(craft_theme::SUITE_DEFAULT.to_string()));
    assert_eq!(shown.appearance.mode, craft_theme::Mode::Dark);
    assert!(h.ctx.global_style().visuals.dark_mode);
    // ModelCraft's dark section of the suite theme: the cool near-black panels.
    assert_eq!(h.ctx.global_style().visuals.panel_fill, egui::Color32::from_rgb(0x27, 0x2c, 0x35));
}

#[test]
fn appearance_switches_to_light_and_another_theme_by_keyboard_and_back_to_the_suite() {
    let mut h = harness();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    assert!(h.state().prefs_window.open, "Preferences opened from its shortcut");
    // Appearance is a page of its own: pick it in the category list by keyboard.
    h.get_by_label("Appearance").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Theme");
    h.get_by_role_and_label(Role::ComboBox, "Mode");

    pick(&mut h, "Mode", "Light");
    assert_eq!(h.state().look.app.mode, Some(craft_theme::ModeChoice::Light));
    assert_eq!(h.state().shown.appearance.mode, craft_theme::Mode::Light);
    assert!(!h.ctx.global_style().visuals.dark_mode, "the window turned light");

    pick(&mut h, "Theme", "Graphite");
    assert_eq!(h.state().shown.theme.as_ref().map(|t| t.id.as_str().to_string()), Some("craft.graphite".to_string()));

    // Back to the suite's choice: ArtCraft, dark.
    pick(&mut h, "Theme", "Follow the suite");
    pick(&mut h, "Mode", "Follow the suite");
    assert_eq!(h.state().look.app, crate::appearance::follow_suite());
    assert_eq!(h.state().shown.appearance.mode, craft_theme::Mode::Dark);
    assert!(h.ctx.global_style().visuals.dark_mode);
}

#[test]
fn sections_read_their_title_and_open_and_close_by_keyboard() {
    let mut h = harness();
    crate::ui_tests::palette(&mut h, "Add Cube");
    // The header shows its title in small capitals; its accessible name is the title as written.
    assert!(h.query_by_label("TRANSFORM").is_none());
    h.get_by_label("Transform").focus();
    h.run();
    let shown = |h: &Harness<'static, ModelApp>| h.query_by_label("Position").is_some();
    assert!(shown(&h), "Transform starts open");
    h.key_press(Key::Space);
    h.run();
    assert!(!shown(&h), "Space closes the section");
    h.key_press(Key::Space);
    h.run();
    assert!(shown(&h), "and opens it again");
}
