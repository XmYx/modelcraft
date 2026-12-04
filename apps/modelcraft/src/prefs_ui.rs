//! The Preferences window (Edit ▸ Preferences…, Ctrl+,): a category list at the left (Interface,
//! Appearance, Units, Display, Snapping and brushes, Quick Bar, Radial Menus) and the chosen page at
//! the right, with a search field that filters the categories and their settings. Changes apply at once and are saved with the
//! other preferences; Esc or Close returns focus to the window behind.

use egui::RichText;

use crate::actions::{self, Action};
use crate::app::{ModelApp, NavPreset};
use crate::theme;

/// The length unit lengths are shown and typed in. Scene units are metres (glTF's convention);
/// this changes only how numbers read, never the stored values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    M,
    Cm,
    Mm,
    In,
    Ft,
}

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::M, Unit::Cm, Unit::Mm, Unit::In, Unit::Ft];
    /// Shown value per metre.
    pub fn per_metre(self) -> f32 {
        match self {
            Unit::M => 1.0,
            Unit::Cm => 100.0,
            Unit::Mm => 1000.0,
            Unit::In => 1.0 / 0.0254,
            Unit::Ft => 1.0 / 0.3048,
        }
    }
    pub fn suffix(self) -> &'static str {
        match self {
            Unit::M => " m",
            Unit::Cm => " cm",
            Unit::Mm => " mm",
            Unit::In => " in",
            Unit::Ft => " ft",
        }
    }
    pub fn label(self) -> String {
        match self {
            Unit::M => tl!("Metres"),
            Unit::Cm => tl!("Centimetres"),
            Unit::Mm => tl!("Millimetres"),
            Unit::In => tl!("Inches"),
            Unit::Ft => tl!("Feet"),
        }
    }
}

#[derive(Default)]
pub struct PrefsWindow {
    pub open: bool,
    focus: bool,
    /// Filter of the shelf list.
    filter: String,
    /// The radial menu ring being edited (index into `crate::radial::Ring::ALL`).
    ring: usize,
    /// The page shown, and the search over the pages and their settings.
    pub page: Page,
    pub search: String,
}

pub fn open(app: &mut ModelApp) {
    app.prefs_window = PrefsWindow { open: true, focus: true, ..Default::default() };
}

fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([150.0, 18.0], egui::Label::new(RichText::new(label).color(theme::text_dim())));
        add(ui);
    });
}

fn named(ui: &egui::Ui, r: &egui::Response, name: impl Into<String>) {
    let name = name.into();
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// The theme and mode ModelCraft shows. "Follow the suite" uses the choice shared by every Craft
/// app (the ArtCraft theme folder); anything else is ModelCraft's own, kept in its preferences.
fn appearance(app: &mut ModelApp, ui: &mut egui::Ui) {
    use craft_theme::{ModeChoice, ThemePair};
    let mut changed = false;
    row(ui, &tl!("Theme"), |ui| {
        let themes = app.look.themes();
        let current = app.look.app.theme.as_ref().map(|t| t.dark.clone());
        let name = |id: &craft_theme::ThemeId| themes.iter().find(|(t, _)| t == id).map(|(_, n)| n.clone()).unwrap_or_else(|| id.as_str().to_string());
        let shown = current.as_ref().map(name).unwrap_or_else(|| tl!("Follow the suite"));
        let r = egui::ComboBox::from_id_salt("pref-theme").selected_text(shown).show_ui(ui, |ui| {
            let mut pick = current.clone();
            ui.selectable_value(&mut pick, None, tl!("Follow the suite"));
            for (id, n) in &themes {
                ui.selectable_value(&mut pick, Some(id.clone()), n.as_str());
            }
            pick
        });
        named(ui, &r.response, tl!("Theme"));
        if let Some(pick) = r.inner
            && pick != current
        {
            app.look.app.theme = pick.map(ThemePair::same);
            changed = true;
        }
    });
    row(ui, &tl!("Mode"), |ui| {
        let current = app.look.app.mode;
        let label = |m: Option<ModeChoice>| match m {
            None => tl!("Follow the suite"),
            Some(ModeChoice::System) => tl!("Follow the system"),
            Some(ModeChoice::Light) => tl!("Light"),
            Some(ModeChoice::Dark) => tl!("Dark"),
        };
        let r = egui::ComboBox::from_id_salt("pref-mode").selected_text(label(current)).show_ui(ui, |ui| {
            let mut pick = current;
            for m in [None, Some(ModeChoice::System), Some(ModeChoice::Light), Some(ModeChoice::Dark)] {
                ui.selectable_value(&mut pick, m, label(m));
            }
            pick
        });
        named(ui, &r.response, tl!("Mode"));
        if let Some(pick) = r.inner
            && pick != current
        {
            app.look.app.mode = pick;
            changed = true;
        }
    });
    if changed {
        app.set_shown(ui.ctx());
    }
}

/// A page of the Preferences window, picked in the category list at its left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Interface,
    Appearance,
    Units,
    Display,
    Snapping,
    QuickBar,
    Radial,
}

impl Page {
    pub const ALL: [Page; 7] = [Page::Interface, Page::Appearance, Page::Units, Page::Display, Page::Snapping, Page::QuickBar, Page::Radial];

    pub fn label(self) -> String {
        match self {
            Page::Interface => tl!("Interface"),
            Page::Appearance => tl!("Appearance"),
            Page::Units => tl!("Units"),
            Page::Display => tl!("Display"),
            Page::Snapping => tl!("Snapping and brushes"),
            Page::QuickBar => tl!("Quick Bar"),
            Page::Radial => tl!("Radial Menus"),
        }
    }

    /// The names of the page's settings, which the search looks through.
    fn words(self) -> Vec<String> {
        match self {
            Page::Interface => vec![tl!("Language"), tl!("Navigation"), tl!("Zoom towards the pointer")],
            Page::Appearance => vec![tl!("Theme"), tl!("Mode")],
            Page::Units => vec![tl!("Lengths in")],
            Page::Display => vec![
                tl!("Show the ground grid"),
                tl!("Show the axis triad"),
                tl!("Wireframe on Selection"),
                tl!("Show Patches"),
                tl!("Subdivide Smooth Cages on the GPU"),
            ],
            Page::Snapping => vec![tl!("Move step"), tl!("Rotate step"), tl!("Scale step"), tl!("Brush size")],
            Page::QuickBar => vec![tl!("Filter commands")],
            Page::Radial => vec![tl!("Ring")],
        }
    }

    /// Whether the page shows for the search `q` (lower case; empty shows every page).
    fn matches(self, q: &str) -> bool {
        q.is_empty() || self.label().to_lowercase().contains(q) || self.words().iter().any(|w| w.to_lowercase().contains(q))
    }
}

/// Whether a setting named `label` shows for the search `q` within its page.
fn wanted(q: &str, label: &str) -> bool {
    q.is_empty() || label.to_lowercase().contains(q)
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.prefs_window.open {
        return;
    }
    let mut open = true;
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(ctx);
    let w = egui::Window::new(tl!("Preferences")).id(egui::Id::unique("preferences")).open(&mut open).default_size([640.0, 500.0]).collapsible(false);
    crate::window_places::place(&app.window_places, ctx, "preferences", w).show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "preferences", egui::Id::unique("preferences"));
        let r = ui.add(egui::TextEdit::singleline(&mut app.prefs_window.search).hint_text(tl!("Search preferences")).desired_width(f32::INFINITY));
        named(ui, &r, tl!("Search preferences"));
        let q = app.prefs_window.search.trim().to_lowercase();
        let pages: Vec<Page> = Page::ALL.into_iter().filter(|p| p.matches(&q)).collect();
        if !pages.contains(&app.prefs_window.page)
            && let Some(first) = pages.first()
        {
            app.prefs_window.page = *first;
        }
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(150.0);
                // Left-aligned names, each row the column's width.
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    for p in &pages {
                        let r = ui.add(egui::Button::selectable(app.prefs_window.page == *p, p.label()).min_size(egui::vec2(150.0, 22.0)));
                        if r.clicked() {
                            app.prefs_window.page = *p;
                        }
                    }
                });
                if pages.is_empty() {
                    ui.label(RichText::new(tl!("No setting matches the search.")).color(theme::text_dim()).small());
                }
            });
            ui.separator();
            ui.vertical(|ui| {
                if pages.is_empty() {
                    return;
                }
                let page = app.prefs_window.page;
                // A search that names the page shows all of it; otherwise only the settings it names.
                let rows = if page.label().to_lowercase().contains(&q) { String::new() } else { q.clone() };
                egui::ScrollArea::vertical().id_salt("prefs-page").max_height(400.0).auto_shrink([false, true]).show(ui, |ui| page_body(app, ui, page, &rows));
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            let k = ui.button(Action::KeyboardShortcuts.label());
            if k.clicked() {
                app.shortcuts_state = Some(craft_menu::shortcuts::DialogState::new());
            }
            if ui.button(tl!("Close")).clicked() {
                close = true;
            }
        });
    });
    if !open || close {
        app.prefs_window.open = false;
        app.status = tl!("Preferences saved");
    }
}

/// The settings of `page`, those named by the search `q` when it is not empty.
fn page_body(app: &mut ModelApp, ui: &mut egui::Ui, page: Page, q: &str) {
    match page {
        Page::Interface => {
            if wanted(q, &tl!("Language")) {
                row(ui, &tl!("Language"), |ui| {
                    let i18n = &*crate::i18n::I18N;
                    let current = app.language.clone();
                    let shown = match &current {
                        None => tl!("Follow the system"),
                        Some(c) => i18n.from_code(c).map(|l| i18n.name(l).to_string()).unwrap_or_else(|| c.clone()),
                    };
                    let r = egui::ComboBox::from_id_salt("pref-language").selected_text(shown).show_ui(ui, |ui| {
                        let mut pick = current.clone();
                        ui.selectable_value(&mut pick, None, tl!("Follow the system"));
                        for l in i18n.languages() {
                            ui.selectable_value(&mut pick, Some(i18n.code(l).to_string()), i18n.name(l));
                        }
                        pick
                    });
                    named(ui, &r.response, tl!("Language"));
                    if app.prefs_window.focus {
                        app.prefs_window.focus = false;
                        r.response.request_focus();
                    }
                    if let Some(pick) = r.inner
                        && pick != current
                    {
                        crate::i18n::set_language(pick.as_deref());
                        app.language = pick;
                    }
                    if i18n.languages().len() <= 1 {
                        ui.label(RichText::new(tl!("No translations in this build")).color(theme::text_dim()).small());
                    }
                });
            }
            if wanted(q, &tl!("Navigation")) {
                row(ui, &tl!("Navigation"), |ui| {
                    let r = egui::ComboBox::from_id_salt("pref-nav").selected_text(app.nav.label()).show_ui(ui, |ui| {
                        for n in [NavPreset::AltMouse, NavPreset::MiddleMouse, NavPreset::RightMouse] {
                            ui.selectable_value(&mut app.nav, n, n.label());
                        }
                    });
                    named(ui, &r.response, tl!("Navigation"));
                });
            }
            if wanted(q, &tl!("Zoom towards the pointer")) {
                ui.checkbox(&mut app.zoom_to_pointer, tl!("Zoom towards the pointer"))
                    .on_hover_text(tl!("The mouse wheel zooms towards the point under the pointer; off, it zooms towards the view's centre."));
            }
        }
        Page::Appearance => appearance(app, ui),
        Page::Units => {
            row(ui, &tl!("Lengths in"), |ui| {
                let r = egui::ComboBox::from_id_salt("pref-unit").selected_text(app.unit.label()).show_ui(ui, |ui| {
                    for u in Unit::ALL {
                        ui.selectable_value(&mut app.unit, u, u.label());
                    }
                });
                named(ui, &r.response, tl!("Length unit"));
            });
            ui.add(
                egui::Label::new(
                    RichText::new(tl!("Scenes are stored in metres; the unit changes how lengths read and are typed.")).color(theme::text_dim()).small(),
                )
                .wrap(),
            );
        }
        Page::Display => {
            for (on, label) in [
                (&mut app.show_grid, tl!("Show the ground grid")),
                (&mut app.show_axes, tl!("Show the axis triad")),
                (&mut app.show_wire, tl!("Wireframe on Selection")),
                (&mut app.show_patches, tl!("Show Patches")),
                (&mut app.gpu_subdivision, tl!("Subdivide Smooth Cages on the GPU")),
            ] {
                if wanted(q, &label) {
                    ui.checkbox(on, label);
                }
            }
            ui.add(
                egui::Label::new(
                    RichText::new(tl!(
                        "A moving cage then costs one upload a frame instead of a new subdivision; flat shading and a machine without a GPU use the CPU."
                    ))
                    .color(theme::text_dim())
                    .small(),
                )
                .wrap(),
            );
        }
        Page::Snapping => {
            let (mut mv, mut rot, mut sc) = app.snap_steps;
            let u = app.unit;
            let mut mv_shown = mv * u.per_metre();
            if wanted(q, &tl!("Move step")) {
                row(ui, &tl!("Move step"), |ui| {
                    let r = ui.add(egui::DragValue::new(&mut mv_shown).range(0.0001..=100_000.0).speed(0.01).suffix(u.suffix()));
                    named(ui, &r, tl!("Move snapping step"));
                });
            }
            mv = mv_shown / u.per_metre();
            if wanted(q, &tl!("Rotate step")) {
                row(ui, &tl!("Rotate step"), |ui| {
                    let r = ui.add(egui::DragValue::new(&mut rot).range(0.1..=180.0).speed(0.5).suffix("°"));
                    named(ui, &r, tl!("Rotate snapping step"));
                });
            }
            if wanted(q, &tl!("Scale step")) {
                row(ui, &tl!("Scale step"), |ui| {
                    let r = ui.add(egui::DragValue::new(&mut sc).range(0.001..=10.0).speed(0.01));
                    named(ui, &r, tl!("Scale snapping step"));
                });
            }
            app.snap_steps = (mv, rot, sc);
            if wanted(q, &tl!("Brush size")) {
                row(ui, &tl!("Brush size"), |ui| {
                    let r = ui.add(egui::Slider::new(&mut app.brush_px, 4.0..=400.0).suffix(" px"));
                    named(ui, &r, tl!("Brush size"));
                });
            }
        }
        Page::QuickBar => {
            ui.label(RichText::new(tl!("Tick the commands that get a button on the Quick Bar.")).color(theme::text_dim()).small());
            let f = ui.add(egui::TextEdit::singleline(&mut app.prefs_window.filter).hint_text(tl!("Filter commands")));
            named(ui, &f, tl!("Filter commands"));
            let filter = app.prefs_window.filter.to_lowercase();
            egui::ScrollArea::vertical().id_salt("shelf-list").max_height(260.0).show(ui, |ui| {
                for a in actions::all().into_iter().filter(|a| filter.is_empty() || a.label().to_lowercase().contains(&filter)) {
                    let mut on = crate::shelf::contains(app, a);
                    if ui.checkbox(&mut on, a.label()).changed() {
                        crate::shelf::toggle(app, a);
                    }
                }
            });
        }
        Page::Radial => radial_section(app, ui),
    }
}

/// Preferences ▸ Radial Menus: pick a ring, then the action of each of its eight slices. A ring
/// left with no entries goes back to its defaults.
fn radial_section(app: &mut ModelApp, ui: &mut egui::Ui) {
    use crate::radial::{Ring, SLOTS};
    ui.label(
        RichText::new(tl!("Choose the action of each slice. Empty slices are left out; a ring with none goes back to its own actions."))
            .color(theme::text_dim())
            .small(),
    );
    let cur = Ring::ALL[app.prefs_window.ring.min(Ring::ALL.len() - 1)];
    row(ui, &tl!("Ring"), |ui| {
        let r = egui::ComboBox::from_id_salt("radial-ring").selected_text(cur.label()).width(220.0).show_ui(ui, |ui| {
            for (i, ring) in Ring::ALL.iter().enumerate() {
                ui.selectable_value(&mut app.prefs_window.ring, i, ring.label());
            }
        });
        named(ui, &r.response, tl!("Radial menu ring"));
    });
    let mut slots: Vec<Option<Action>> = crate::radial::ring_items(app, cur).into_iter().map(Some).collect();
    slots.resize(SLOTS, None);
    let all = actions::all();
    let mut changed = false;
    for (n, slot) in slots.iter_mut().enumerate() {
        let name = crate::tlf!("Slice {number}", number = n + 1);
        row(ui, &name, |ui| {
            let shown = slot.map(|a| a.label()).unwrap_or_else(|| tl!("Empty"));
            let r = egui::ComboBox::from_id_salt(("radial-slot", n)).selected_text(shown).width(220.0).show_ui(ui, |ui| {
                if ui.selectable_label(slot.is_none(), tl!("Empty")).clicked() {
                    *slot = None;
                    changed = true;
                }
                for a in &all {
                    if ui.selectable_label(*slot == Some(*a), a.label()).clicked() {
                        *slot = Some(*a);
                        changed = true;
                    }
                }
            });
            named(ui, &r.response, crate::tlf!("Slice {number} of the {ring} radial menu", number = n + 1, ring = cur.label()));
        });
    }
    if changed {
        let ids: Vec<String> = slots.iter().flatten().map(|a| a.id()).collect();
        if ids.is_empty() {
            app.radial_custom.remove(cur.key());
        } else {
            app.radial_custom.insert(cur.key().to_string(), ids);
        }
        app.status = crate::tlf!("Radial menu ({ring}) changed", ring = cur.label());
    }
    if ui.button(tl!("Restore Default Slices")).clicked() {
        app.radial_custom.remove(cur.key());
        app.status = crate::tlf!("Radial menu ({ring}) back to its own actions", ring = cur.label());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_convert_both_ways() {
        for u in Unit::ALL {
            let shown = 1.25 * u.per_metre();
            assert!((shown / u.per_metre() - 1.25).abs() < 1e-5);
        }
        assert!((Unit::In.per_metre() - 39.370_08).abs() < 1e-3);
        assert_eq!(Unit::Mm.per_metre(), 1000.0);
    }
}
