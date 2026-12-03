//! The navigation row at the top of Properties: back and forward through the objects it showed,
//! a lock that keeps it on one object while the selection moves on, and a search that lists the
//! object's numeric attributes whose path matches, each editable in place.
//!
//! The lock works by showing Properties for the locked object as if it were the only selection
//! (edits apply to it alone, as one undo step each), then giving the selection back.

use egui::{Key, RichText};
use modelcraft_engine::scene::ObjectId;
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Most objects kept in the back and forward lists.
pub const MAX_HISTORY: usize = 64;
/// Most attributes a search lists.
pub const MAX_RESULTS: usize = 200;

#[derive(Default)]
pub struct PropNav {
    /// The object Properties stays on, whatever is selected.
    pub locked: Option<ObjectId>,
    back: Vec<ObjectId>,
    forward: Vec<ObjectId>,
    /// What Properties showed last frame.
    last: Option<ObjectId>,
    /// Set when back or forward changed the selection, so the move is not recorded again.
    navigating: bool,
    /// Text typed into the attribute search.
    pub search: String,
}

/// The object Properties shows: the locked one while it exists, otherwise the active one.
pub fn shown(app: &ModelApp) -> Option<ObjectId> {
    app.props_nav.locked.filter(|id| app.doc.scene.get(*id).is_some()).or_else(|| app.active())
}

/// Record a change of the shown object for Back.
fn track(app: &mut ModelApp) {
    let now = shown(app);
    let nav = &mut app.props_nav;
    if now != nav.last {
        if let Some(prev) = nav.last
            && !nav.navigating
        {
            nav.back.push(prev);
            if nav.back.len() > MAX_HISTORY {
                nav.back.remove(0);
            }
            nav.forward.clear();
        }
        nav.last = now;
    }
    nav.navigating = false;
}

fn go(app: &mut ModelApp, forward: bool) {
    // Bounded: every turn of the loop pops one entry of a list of at most MAX_HISTORY.
    loop {
        let next = if forward { app.props_nav.forward.pop() } else { app.props_nav.back.pop() };
        let Some(id) = next else { return };
        if app.doc.scene.get(id).is_none() {
            continue;
        }
        if let Some(cur) = shown(app) {
            let other = if forward { &mut app.props_nav.back } else { &mut app.props_nav.forward };
            other.push(cur);
            other.truncate(MAX_HISTORY);
        }
        app.props_nav.locked = app.props_nav.locked.map(|_| id);
        app.select_only(id);
        app.props_nav.last = Some(id);
        app.props_nav.navigating = true;
        return;
    }
}

/// The navigation row.
pub fn bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    track(app);
    ui.horizontal(|ui| {
        let b = ui.add_enabled(!app.props_nav.back.is_empty(), egui::Button::new("<")).on_hover_text(tl!("Show the object shown before"));
        set_name(ui, &b, tl!("Back"));
        if b.clicked() {
            go(app, false);
        }
        let f = ui.add_enabled(!app.props_nav.forward.is_empty(), egui::Button::new(">")).on_hover_text(tl!("Show the next object again"));
        set_name(ui, &f, tl!("Forward"));
        if f.clicked() {
            go(app, true);
        }
        let locked = app.props_nav.locked.is_some();
        let l = ui.add(egui::Button::selectable(locked, tl!("Lock"))).on_hover_text(tl!("Keep Properties on this object while the selection changes"));
        set_name(ui, &l, tl!("Lock"));
        if l.clicked() {
            app.props_nav.locked = if locked { None } else { app.active() };
            app.status = if locked { tl!("Properties follows the selection") } else { tl!("Properties stays on this object") };
        }
        let r = ui.add(egui::TextEdit::singleline(&mut app.props_nav.search).hint_text(tl!("Search attributes")).desired_width(ui.available_width() - 4.0));
        set_name(ui, &r, tl!("Search attributes"));
        if (r.has_focus() || r.lost_focus()) && ui.input(|i| i.key_pressed(Key::Escape)) {
            app.props_nav.search.clear();
        }
    });
}

/// Run `body` with the shown object as the selection when it is a locked object that is not the
/// active one, and give the real selection back afterwards, whatever `body` does (it cannot
/// return early past the give-back, which is outside it).
pub fn with_shown(app: &mut ModelApp, body: impl FnOnce(&mut ModelApp)) {
    let saved = match shown(app) {
        Some(id) if app.active() != Some(id) => Some(std::mem::replace(&mut app.selection, vec![id])),
        _ => None,
    };
    body(app);
    if let Some(sel) = saved {
        app.selection = sel;
    }
}

/// When a search is typed: the matching attributes of the shown object instead of its sections.
/// Returns whether it drew them.
pub fn search_results(app: &mut ModelApp, ui: &mut egui::Ui) -> bool {
    let needle = app.props_nav.search.trim().to_lowercase();
    if needle.is_empty() {
        return false;
    }
    let Some(id) = shown(app) else { return true };
    let Some(obj) = app.doc.scene.get(id) else { return true };
    let found: Vec<(String, f64)> =
        modelcraft_engine::scene::attr::list(obj).into_iter().filter(|(p, _)| p.to_lowercase().contains(&needle)).take(MAX_RESULTS).collect();
    if found.is_empty() {
        ui.label(RichText::new(tl!("No attribute matches the search.")).color(theme::text_dim()));
        return true;
    }
    egui::Grid::new("attr-search").num_columns(2).show(ui, |ui| {
        for (path, value) in found {
            ui.label(&path);
            let draft = ui.scope_id().with(("attr-search", &path));
            let mut v = ui.data(|d| d.get_temp::<f64>(draft)).unwrap_or(value);
            let r = ui.add(egui::DragValue::new(&mut v).speed(0.01).max_decimals(4));
            set_name(ui, &r, path.clone());
            if r.dragged() && !r.drag_stopped() {
                ui.data_mut(|d| d.insert_temp(draft, v));
            } else if (r.drag_stopped() || r.changed()) && v.is_finite() {
                ui.data_mut(|d| d.remove::<f64>(draft));
                if v != value {
                    app.run(Command::Anim(AnimCommand::SetAttr { id, path: path.clone(), value: v }));
                }
            }
            ui.end_row();
        }
    });
    true
}
