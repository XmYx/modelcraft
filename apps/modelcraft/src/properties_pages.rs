//! Properties as pages: a row of tabs (All, Basic, Coordinates, Object, Material, Rig, Tags,
//! History) chooses which sections the panel shows. A click shows one page, Shift+click adds or
//! removes a page, All shows every section but Basic as one scroll (the default).
//!
//! The Basic page gathers what every object has: its name, layer, visibility, whether renders
//! include it, see-through drawing and a display colour for the viewport.

use egui::{Color32, RichText};
use modelcraft_engine::scene::{DisplayMode, Object, ObjectId, Tag};
use modelcraft_engine::{Command, OrganizeCommand};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Basic,
    Coordinates,
    Object,
    Material,
    Rig,
    Tags,
    History,
}

pub const PAGES: [Page; 7] = [Page::Basic, Page::Coordinates, Page::Object, Page::Material, Page::Rig, Page::Tags, Page::History];

impl Page {
    pub fn label(self) -> String {
        match self {
            Page::Basic => tl!("Basic"),
            Page::Coordinates => tl!("Coordinates"),
            Page::Object => tl!("Object"),
            Page::Material => tl!("Material"),
            Page::Rig => tl!("Rig"),
            Page::Tags => tl!("Tags"),
            Page::History => tl!("History"),
        }
    }
    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

const ALL: u8 = (1 << PAGES.len()) - 1;

/// Which pages Properties shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pages {
    mask: u8,
}

impl Default for Pages {
    fn default() -> Self {
        Pages { mask: ALL }
    }
}

impl Pages {
    pub fn shows(self, p: Page) -> bool {
        self.mask & p.bit() != 0
    }
    pub fn all(self) -> bool {
        self.mask == ALL
    }
    /// A click on a tab: just that page; with Shift, add or remove it (never leaving none).
    pub fn pick(&mut self, p: Page, add: bool) {
        if !add || self.all() {
            self.mask = p.bit();
        } else if self.mask & !p.bit() != 0 || !self.shows(p) {
            self.mask ^= p.bit();
        }
    }
}

pub fn shows(app: &ModelApp, p: Page) -> bool {
    app.props_pages.shows(p)
}

/// The tab row.
pub fn tabs(app: &mut ModelApp, ui: &mut egui::Ui) {
    // One line that scrolls sideways when the panel is narrow (a focused tab scrolls into view).
    egui::ScrollArea::horizontal()
        .id_salt("properties-pages")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| tab_row(app, ui));
    ui.separator();
}

fn tab_row(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let all = app.props_pages.all();
        let r = ui.add(egui::Button::selectable(all, tl!("All"))).on_hover_text(tl!("Show every section"));
        set_name(ui, &r, tl!("All pages"));
        if r.clicked() {
            app.props_pages = Pages::default();
        }
        for p in PAGES {
            let on = !all && app.props_pages.shows(p);
            let r = ui.add(egui::Button::selectable(on, p.label())).on_hover_text(tl!("Show this page; Shift adds it to the pages shown"));
            set_name(ui, &r, crate::tlf!("{page} page", page = p.label()));
            if r.clicked() {
                let add = ui.input(|i| i.modifiers.shift);
                app.props_pages.pick(p, add);
            }
        }
    });
}

/// Colours offered for drawing an object in the viewport.
const SWATCHES: [[f32; 3]; 8] = [
    [0.85, 0.30, 0.25],
    [0.90, 0.60, 0.20],
    [0.90, 0.85, 0.30],
    [0.35, 0.75, 0.35],
    [0.25, 0.70, 0.80],
    [0.30, 0.45, 0.90],
    [0.65, 0.40, 0.85],
    [0.60, 0.60, 0.62],
];

fn swatch_name(i: usize) -> String {
    match i {
        0 => tl!("Red"),
        1 => tl!("Orange"),
        2 => tl!("Yellow"),
        3 => tl!("Green"),
        4 => tl!("Teal"),
        5 => tl!("Blue"),
        6 => tl!("Violet"),
        _ => tl!("Grey"),
    }
}

fn org(app: &mut ModelApp, c: OrganizeCommand) {
    app.run(Command::Organize(c));
}

/// The Basic page of object `id`. It shows when its tab is chosen, not under All: everything on
/// it is also in the tree, the header and Organization, and All keeps the long scroll short.
pub fn basic(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId, obj: &Object) {
    if app.props_pages.all() {
        return;
    }
    egui::CollapsingHeader::new(tl!("Basic")).open(Some(true)).show(ui, |ui| {
        // Name: typed into a draft, renamed when the field is left.
        ui.horizontal(|ui| {
            ui.label(tl!("Name"));
            let draft_id = ui.scope_id().with(("basic-name", id.0));
            let mut text = ui.data(|d| d.get_temp::<String>(draft_id)).unwrap_or_else(|| obj.name.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0));
            set_name(ui, &r, tl!("Name"));
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(draft_id, text.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(draft_id));
                let name = text.trim().to_string();
                if !name.is_empty() && name != obj.name && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    app.run(Command::Rename { id, name });
                }
            }
        });
        crate::organize_ui::layer_row(app, ui, id, obj);
        let mut visible = obj.visible;
        if ui.checkbox(&mut visible, tl!("Visible in the viewport")).changed() {
            app.run(Command::SetVisible { id, visible });
        }
        let mut rendered = !obj.tags.iter().any(|t| matches!(t, Tag::Render { visible: false }));
        if ui.checkbox(&mut rendered, tl!("In renders")).changed() {
            if rendered {
                org(app, OrganizeCommand::RemoveTag { ids: vec![id], kind: "render".into() });
            } else {
                org(app, OrganizeCommand::SetTag { ids: vec![id], tag: Tag::Render { visible: false } });
            }
        }
        let see = obj.tags.iter().any(|t| matches!(t, Tag::Display { mode: DisplayMode::SeeThrough }));
        let mut see_now = see;
        if ui.checkbox(&mut see_now, tl!("See-through")).changed() {
            if see_now {
                org(app, OrganizeCommand::SetTag { ids: vec![id], tag: Tag::Display { mode: DisplayMode::SeeThrough } });
            } else {
                org(app, OrganizeCommand::RemoveTag { ids: vec![id], kind: "display".into() });
            }
        }
        ui.label(RichText::new(tl!("Display colour")).color(theme::text_dim()));
        ui.horizontal_wrapped(|ui| {
            let own = obj.display_color.is_none();
            let r = ui.add(egui::Button::selectable(own, tl!("Material")));
            set_name(ui, &r, tl!("Display colour: the material's"));
            if r.clicked() && !own {
                org(app, OrganizeCommand::SetDisplayColor { ids: vec![id], color: None });
            }
            for (i, c) in SWATCHES.iter().enumerate() {
                let on = obj.display_color == Some(*c);
                let (rect, r) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                let name = crate::tlf!("Display colour: {colour}", colour = swatch_name(i));
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
                let r = r.on_hover_text(swatch_name(i));
                let fill = Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
                ui.painter().rect_filled(rect.shrink(2.0), 3.0, fill);
                if on || r.has_focus() {
                    ui.painter().rect_stroke(rect, 3.0, egui::Stroke::new(2.0, theme::accent()), egui::StrokeKind::Inside);
                }
                if r.clicked() && !on {
                    org(app, OrganizeCommand::SetDisplayColor { ids: vec![id], color: Some(*c) });
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_picks_one_page_and_shift_adds_or_removes() {
        let mut p = Pages::default();
        assert!(p.all());
        p.pick(Page::Material, false);
        assert!(p.shows(Page::Material) && !p.shows(Page::Basic));
        p.pick(Page::Basic, true);
        assert!(p.shows(Page::Material) && p.shows(Page::Basic));
        p.pick(Page::Material, true);
        assert!(!p.shows(Page::Material) && p.shows(Page::Basic));
        p.pick(Page::Basic, true);
        assert!(p.shows(Page::Basic), "the last page shown stays");
    }
}
