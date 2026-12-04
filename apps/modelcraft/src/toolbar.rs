//! Toolbar strips: a row of command buttons and small controls that never runs off its bar.
//!
//! A strip shows its items in order, each command as the suite's button (craft-ui `Button`) with
//! the command's icon when it has one, its name, and its shortcut in the tooltip. A thin rule
//! separates sections. When the bar is too short, the items that do not fit move, in order, into
//! a **More** menu at the end of the strip, where each command is a menu row with its shortcut.
//!
//! The model follows craft-ui's `BarItems` (items, sections, an overflow menu). `BarItems` itself
//! runs commands of the craft-ui command registry, and ModelCraft's actions are not in that
//! registry (it keeps its own table, `keys.rs`), so the strip is laid out here over the same
//! button faces. Moving the actions into the registry would let this module become `BarItems`.

use craft_ui::contract::{Props as _, Show as _};

use crate::actions::Action;
use crate::app::ModelApp;

/// The width of the rule between two sections, without the gaps around it (egui's separator).
const RULE: f32 = 6.0;

type Draw<'a> = Box<dyn FnMut(&mut ModelApp, &mut egui::Ui) + 'a>;

enum Kind<'a> {
    /// A command: a button on the strip, a menu row in More.
    Action(Action),
    /// A control drawn by the caller (a number field, a slider, a checkbox). `width` is the
    /// room it is expected to take before it has been drawn once.
    Custom { key: &'static str, width: f32, draw: Draw<'a> },
}

/// One item of a strip.
pub struct Item<'a> {
    kind: Kind<'a>,
    section: u16,
}

impl<'a> Item<'a> {
    /// A button that runs `action`.
    pub fn action(action: Action) -> Self {
        Item { kind: Kind::Action(action), section: 0 }
    }

    /// A control the caller draws. `key` names it within the strip; `width` is a first guess of
    /// its width, used until it has been drawn once.
    pub fn custom(key: &'static str, width: f32, draw: impl FnMut(&mut ModelApp, &mut egui::Ui) + 'a) -> Self {
        Item { kind: Kind::Custom { key, width, draw: Box::new(draw) }, section: 0 }
    }

    /// Puts the item in `section`: a rule is drawn where the section changes.
    pub fn section(mut self, section: u16) -> Self {
        self.section = section;
        self
    }

    /// Where the item's last drawn width is kept between passes.
    fn width_id(&self, salt: &'static str) -> egui::Id {
        match &self.kind {
            Kind::Action(a) => egui::Id::unique(("toolbar-width", salt, a.id())),
            Kind::Custom { key, .. } => egui::Id::unique(("toolbar-width", salt, *key)),
        }
    }

    /// The width the item takes before it has been drawn: its name in the button font, its icon
    /// and the button's padding.
    fn estimate(&self, ui: &egui::Ui) -> f32 {
        match &self.kind {
            Kind::Action(a) => {
                let font = egui::TextStyle::Button.resolve(ui.style());
                let text = ui.painter().layout(a.label(), font, egui::Color32::WHITE, f32::INFINITY).size().x;
                let icon = if crate::action_icons::icon(*a).is_some() { ui.spacing().icon_width + ui.spacing().icon_spacing } else { 0.0 };
                text + icon + 2.0 * ui.spacing().button_padding.x
            }
            Kind::Custom { width, .. } => *width,
        }
    }

    fn show(&mut self, app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, index: usize) {
        match &mut self.kind {
            Kind::Action(a) => {
                let (a, ctx) = (*a, ui.ctx().clone());
                let label = a.label();
                let chord = a.shortcut_text(app);
                let mut button = craft_ui::buttons::Button::new(label.clone()).variant(craft_theme::Variant::GHOST).id_salt((salt, index));
                if !chord.is_empty() {
                    button = button.tooltip(format!("{label} ({chord})"));
                }
                if let Some(icon) = crate::action_icons::spec(a) {
                    button = button.icon(icon);
                }
                if button.show(ui).clicked() {
                    app.act(&ctx, a);
                }
            }
            Kind::Custom { draw, .. } => draw(app, ui),
        }
    }

    /// The item as a row of the More menu.
    fn menu_row(&mut self, app: &mut ModelApp, ui: &mut egui::Ui) {
        match &mut self.kind {
            Kind::Action(a) => crate::panels::action_button(app, ui, *a),
            Kind::Custom { draw, .. } => {
                ui.horizontal(|ui| draw(app, ui));
            }
        }
    }
}

/// How many of the leading items fit into `room`. `widths` and `sections` are the items' widths
/// and sections, `gap` the space between two items, `more` the width of the More button. Every
/// item is shown when they all fit; otherwise as many as fit beside the More button.
pub(crate) fn fit(widths: &[f32], sections: &[u16], gap: f32, more: f32, room: f32) -> usize {
    // The length of the first `n` items with their gaps and rules.
    let mut lengths = Vec::with_capacity(widths.len());
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            used += gap;
            if sections.get(i) != sections.get(i - 1) {
                used += RULE + gap;
            }
        }
        used += w.max(0.0);
        lengths.push(used);
    }
    if lengths.last().is_none_or(|all| *all <= room) {
        return widths.len();
    }
    lengths.iter().take_while(|len| **len + gap + more <= room).count()
}

/// Shows `items` along the rest of the current row. `salt` names the strip (its buttons' ids and
/// the remembered widths hang on it), so two strips on screen need two salts.
pub fn strip(app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, items: Vec<Item<'_>>) {
    let gap = ui.spacing().item_spacing.x;
    let more_label = tl!("More");
    let more = {
        let font = egui::TextStyle::Button.resolve(ui.style());
        ui.painter().layout(more_label.clone(), font, egui::Color32::WHITE, f32::INFINITY).size().x + 2.0 * ui.spacing().button_padding.x
    };
    let widths: Vec<f32> = items
        .iter()
        .map(|item| {
            let known: Option<f32> = ui.data_mut(|d| d.get_temp(item.width_id(salt)));
            known.filter(|w| *w > 0.0).unwrap_or_else(|| item.estimate(ui))
        })
        .collect();
    let sections: Vec<u16> = items.iter().map(|item| item.section).collect();
    let shown = fit(&widths, &sections, gap, more, ui.available_width());
    let mut hidden: Vec<Item<'_>> = Vec::new();
    let mut last: Option<u16> = None;
    for (index, mut item) in items.into_iter().enumerate() {
        if index >= shown {
            hidden.push(item);
            continue;
        }
        if last.is_some_and(|s| s != item.section) {
            ui.separator();
        }
        last = Some(item.section);
        let width = ui.scope(|ui| item.show(app, ui, salt, index)).response.rect.width();
        ui.data_mut(|d| d.insert_temp(item.width_id(salt), width));
    }
    if hidden.is_empty() {
        return;
    }
    let menu = ui.menu_button(more_label, |ui| {
        let mut last: Option<u16> = None;
        for item in &mut hidden {
            if last.is_some_and(|s| s != item.section) {
                ui.separator();
            }
            last = Some(item.section);
            item.menu_row(app, ui);
        }
    });
    menu.response.on_hover_text(tl!("The tool options that do not fit on the bar"));
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn every_item_is_shown_when_the_bar_is_long_enough() {
        // 3 × 50 + 2 gaps of 4 = 158.
        assert_eq!(fit(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 158.0), 3);
        assert_eq!(fit(&[], &[], 4.0, 40.0, 0.0), 0);
    }

    #[test]
    fn items_that_do_not_fit_leave_room_for_the_more_button() {
        // One short of fitting: two items (104) plus a gap and More (44) = 148 fit, the third does not.
        assert_eq!(fit(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 157.0), 2);
        // Room for More and one item only.
        assert_eq!(fit(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 100.0), 1);
        // No room even for one item beside More: everything is in the menu.
        assert_eq!(fit(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 60.0), 0);
    }

    #[test]
    fn a_section_change_costs_a_rule_and_a_gap() {
        // 50 + gap 4 + rule 6 + gap 4 + 50 = 114.
        assert_eq!(fit(&[50.0, 50.0], &[0, 1], 4.0, 40.0, 114.0), 2);
        assert_eq!(fit(&[50.0, 50.0], &[0, 1], 4.0, 40.0, 113.0), 1);
    }
}
