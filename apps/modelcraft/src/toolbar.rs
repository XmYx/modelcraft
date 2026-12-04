//! Toolbar strips: a row (or a column) of command buttons and small controls that never runs off
//! its bar.
//!
//! A strip shows its items in order: a command as the suite's button (craft-ui `Button`) with the
//! command's icon when it has one, its name, and its shortcut in the tooltip; a tool as an
//! icon-only suite button (`IconButton`) with a selected state, its name as the accessible name
//! and, when it cannot be used here, disabled with the reason in its tooltip and description; a
//! menu as an icon button that opens a menu. A thin rule separates sections. When the bar is too
//! short, the items that do not fit move, in order, into a **More** menu at the end of the strip,
//! where each command is a menu row with its shortcut.
//!
//! The model follows craft-ui's `BarItems` (items, sections, an overflow menu). `BarItems` itself
//! runs commands of the craft-ui command registry, and ModelCraft's actions are not in that
//! registry (it keeps its own table, `keys.rs`), so the strip is laid out here over the same
//! button faces. Moving the actions into the registry would let this module become `BarItems`.

use craft_ui::contract::{Props as _, Show as _};
use craft_ui::primitives::IconSpec;

use crate::actions::Action;
use crate::app::ModelApp;

/// The width of the rule between two sections, without the gaps around it (egui's separator).
const RULE: f32 = 6.0;

/// The side of an icon-only button before it has been drawn once.
const ICON_SIDE: f32 = 28.0;

/// The least side padding counted for a suite button's label in an estimate.
const BUTTON_PAD: f32 = 12.0;

type Draw<'a> = Box<dyn FnMut(&mut ModelApp, &mut egui::Ui) + 'a>;

enum Kind<'a> {
    /// A command: a button on the strip, a menu row in More.
    Action(Action),
    /// A tool or mode: an icon-only toggle that runs `action`. `disabled` holds why it cannot be
    /// used here.
    /// `selected` is `None` for a plain command (an icon-only button with no on state).
    Tool { action: Action, icon: IconSpec<'static>, name: String, tip: String, selected: Option<bool>, disabled: Option<String> },
    /// An icon button that opens a menu the caller fills; a popover (fields, boxes) stays open
    /// until a click outside it.
    Menu {
        key: &'static str,
        icon: IconSpec<'static>,
        name: String,
        tip: String,
        popover: bool,
        disabled: Option<String>,
        /// The current choice, shown as short text beside the icon (the button reads as a combo
        /// box with this value).
        value: Option<String>,
        draw: Draw<'a>,
    },
    /// A control drawn by the caller (a number field, a slider, a checkbox). `width` is the
    /// room it is expected to take before it has been drawn once.
    Custom { key: &'static str, width: f32, draw: Draw<'a> },
}

/// One item of a strip.
pub struct Item<'a> {
    kind: Kind<'a>,
    section: u16,
    /// Shown only in the More menu, however long the bar (a rarely used command).
    more_only: bool,
}

impl<'a> Item<'a> {
    /// A button that runs `action`.
    pub fn action(action: Action) -> Self {
        Item { kind: Kind::Action(action), section: 0, more_only: false }
    }

    /// An icon-only toggle that runs `action`: `name` is its accessible name, `tip` its tooltip,
    /// `selected` whether it shows as on.
    pub fn tool(action: Action, icon: IconSpec<'static>, name: String, tip: String, selected: bool) -> Self {
        Item { kind: Kind::Tool { action, icon, name, tip, selected: Some(selected), disabled: None }, section: 0, more_only: false }
    }

    /// An icon-only button that runs `action`, with no on state (a command, not a tool or mode).
    pub fn icon(action: Action, icon: IconSpec<'static>, name: String, tip: String) -> Self {
        Item { kind: Kind::Tool { action, icon, name, tip, selected: None, disabled: None }, section: 0, more_only: false }
    }

    /// An icon button that opens a menu drawn by `draw`.
    pub fn menu(key: &'static str, icon: IconSpec<'static>, name: String, tip: String, draw: impl FnMut(&mut ModelApp, &mut egui::Ui) + 'a) -> Self {
        Item { kind: Kind::Menu { key, icon, name, tip, popover: false, disabled: None, value: None, draw: Box::new(draw) }, section: 0, more_only: false }
    }

    /// An icon button that opens a popover drawn by `draw`: it stays open while its fields and
    /// boxes are used, and closes on a click outside it or Escape.
    pub fn popover(key: &'static str, icon: IconSpec<'static>, name: String, tip: String, draw: impl FnMut(&mut ModelApp, &mut egui::Ui) + 'a) -> Self {
        Item { kind: Kind::Menu { key, icon, name, tip, popover: true, disabled: None, value: None, draw: Box::new(draw) }, section: 0, more_only: false }
    }

    /// A control the caller draws. `key` names it within the strip; `width` is a first guess of
    /// its width, used until it has been drawn once.
    pub fn custom(key: &'static str, width: f32, draw: impl FnMut(&mut ModelApp, &mut egui::Ui) + 'a) -> Self {
        Item { kind: Kind::Custom { key, width, draw: Box::new(draw) }, section: 0, more_only: false }
    }

    /// Puts the item in `section`: a rule is drawn where the section changes.
    pub fn section(mut self, section: u16) -> Self {
        self.section = section;
        self
    }

    /// Keeps the item in the More menu even when the bar has room for it.
    pub fn in_more(mut self) -> Self {
        self.more_only = true;
        self
    }

    /// Shows a menu button's current choice as short text beside its icon.
    pub fn value(mut self, text: String) -> Self {
        if let Kind::Menu { value, .. } = &mut self.kind {
            *value = Some(text);
        }
        self
    }

    /// Disables a tool or a menu button, with `reason` (when there is one) in its tooltip and
    /// description.
    pub fn disabled(mut self, reason: Option<String>) -> Self {
        if let Kind::Tool { disabled, .. } | Kind::Menu { disabled, .. } = &mut self.kind {
            *disabled = reason;
        }
        self
    }

    /// Where the item's last drawn length along the strip is kept between passes.
    fn width_id(&self, salt: &'static str, vertical: bool) -> egui::Id {
        let key = match &self.kind {
            Kind::Action(a) | Kind::Tool { action: a, .. } => a.id(),
            Kind::Menu { key, .. } | Kind::Custom { key, .. } => (*key).to_string(),
        };
        egui::Id::unique(("toolbar-width", salt, key, vertical))
    }

    /// The length the item takes along the strip before it has been drawn: for a command, its
    /// name in the button font, its icon and the button's padding.
    fn estimate(&self, ui: &egui::Ui, vertical: bool) -> f32 {
        match &self.kind {
            Kind::Action(_) if vertical => ICON_SIDE,
            Kind::Action(a) => {
                let font = egui::TextStyle::Button.resolve(ui.style());
                let text = ui.painter().layout(a.label(), font, egui::Color32::WHITE, f32::INFINITY).size().x;
                let icon = if crate::action_icons::icon(*a).is_some() { ui.spacing().icon_width + ui.spacing().icon_spacing } else { 0.0 };
                // The suite's button pads more than egui's; err on the wide side, so an item that
                // does not fit goes to More rather than being drawn shortened.
                text + icon + 2.0 * ui.spacing().button_padding.x.max(BUTTON_PAD)
            }
            Kind::Menu { value: Some(v), .. } if !vertical => {
                let font = egui::TextStyle::Small.resolve(ui.style());
                ICON_SIDE + ui.spacing().item_spacing.x + ui.painter().layout(v.clone(), font, egui::Color32::WHITE, f32::INFINITY).size().x
            }
            Kind::Tool { .. } | Kind::Menu { .. } => ICON_SIDE,
            Kind::Custom { width, .. } => *width,
        }
    }

    fn show(&mut self, app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, index: usize) {
        let ctx = ui.ctx().clone();
        match &mut self.kind {
            Kind::Action(a) => {
                let a = *a;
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
            Kind::Tool { action, icon, name, tip, selected, disabled } => {
                let mut button = craft_ui::buttons::IconButton::new(icon.clone()).label(name.clone()).id_salt((salt, index));
                if let Some(on) = selected {
                    // A tool the workspace cannot use never looks chosen.
                    button = button.selected(*on && disabled.is_none());
                }
                button = match disabled {
                    Some(reason) => button.tooltip(format!("{tip}\n{reason}")).description(reason.clone()).enabled(false),
                    None => button.tooltip(tip.clone()),
                };
                if button.show(ui).clicked() && disabled.is_none() {
                    app.act(&ctx, *action);
                }
            }
            Kind::Menu { icon, name, tip, popover, disabled, value, draw, .. } => {
                let mut button = craft_ui::buttons::IconButton::new(icon.clone()).label(name.clone());
                if let Some(v) = value {
                    button = button.choice(v.clone());
                }
                button = match disabled {
                    Some(reason) => button.tooltip(format!("{tip}\n{reason}")).description(reason.clone()).enabled(false),
                    None => button.tooltip(tip.clone()),
                };
                let out =
                    button.popup(craft_ui::runtime::access::PopupKind::Menu).popup_mark(craft_ui::buttons::PopupMark::Menu).id_salt((salt, index)).show(ui);
                let mut popup = egui::Popup::menu(&out.response);
                if *popover {
                    popup = popup.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                }
                popup.show(|ui| draw(app, ui));
                if let Some(v) = value {
                    // The choice beside the glyph; the button itself carries it as its value.
                    ui.label(egui::RichText::new(v.as_str()).small().color(crate::theme::text_dim()));
                }
            }
            Kind::Custom { draw, .. } => draw(app, ui),
        }
    }

    /// The item as a row of the More menu.
    fn menu_row(&mut self, app: &mut ModelApp, ui: &mut egui::Ui) {
        match &mut self.kind {
            Kind::Action(a) => crate::panels::action_button(app, ui, *a),
            Kind::Tool { action, name, selected, disabled, .. } => {
                let row = match selected {
                    Some(on) => egui::Button::selectable(*on, name.clone()),
                    None => egui::Button::new(name.clone()),
                }
                .shortcut_text(action.shortcut_text(app));
                let r = ui.add_enabled(disabled.is_none(), row);
                if let Some(reason) = disabled {
                    r.on_disabled_hover_text(reason.clone());
                } else if r.clicked() {
                    let ctx = ui.ctx().clone();
                    app.act(&ctx, *action);
                    ui.close();
                }
            }
            Kind::Menu { name, disabled: Some(reason), .. } => {
                ui.add_enabled(false, egui::Button::new(name.clone())).on_disabled_hover_text(reason.clone());
            }
            Kind::Menu { name, draw, .. } => {
                ui.menu_button(name.clone(), |ui| draw(app, ui));
            }
            Kind::Custom { draw, .. } => {
                ui.horizontal(|ui| draw(app, ui));
            }
        }
    }
}

/// How many of the leading items fit into `room`. `widths` and `sections` are the items' widths
/// and sections, `gap` the space between two items, `more` the width of the More button. Every
/// item is shown when they all fit; otherwise as many as fit beside the More button.
#[cfg(test)]
pub(crate) fn fit(widths: &[f32], sections: &[u16], gap: f32, more: f32, room: f32) -> usize {
    fit_beside(widths, sections, gap, more, room, false)
}

/// [`fit`], where `always_more` says the More button is there whatever fits (an item is kept in
/// it), so every shown item leaves room for it.
pub(crate) fn fit_beside(widths: &[f32], sections: &[u16], gap: f32, more: f32, room: f32, always_more: bool) -> usize {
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
    if !always_more && lengths.last().is_none_or(|all| *all <= room) {
        return widths.len();
    }
    lengths.iter().take_while(|len| **len + gap + more <= room).count()
}

/// Shows `items` along the rest of the current row. `salt` names the strip (its buttons' ids and
/// the remembered widths hang on it), so two strips on screen need two salts.
pub fn strip(app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, items: Vec<Item<'_>>) {
    lay_out(app, ui, salt, items, false, None);
}

/// [`strip`] whose More button has its own accessible name (it starts with "More"), for a pane
/// whose bar is on screen beside others.
pub fn strip_named(app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, more_name: String, items: Vec<Item<'_>>) {
    lay_out(app, ui, salt, items, false, Some(more_name));
}

/// Shows `items` down the rest of the current column (a tool rail), with the same sections and
/// More menu as [`strip`].
pub fn column(app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, items: Vec<Item<'_>>) {
    lay_out(app, ui, salt, items, true, None);
}

fn lay_out(app: &mut ModelApp, ui: &mut egui::Ui, salt: &'static str, items: Vec<Item<'_>>, vertical: bool, more_name: Option<String>) {
    let gap = if vertical { ui.spacing().item_spacing.y } else { ui.spacing().item_spacing.x };
    let more_label = tl!("More");
    let more = if vertical {
        ui.spacing().interact_size.y
    } else {
        let font = egui::TextStyle::Button.resolve(ui.style());
        ui.painter().layout(more_label.clone(), font, egui::Color32::WHITE, f32::INFINITY).size().x + 2.0 * ui.spacing().button_padding.x
    };
    // Items kept in More take no room on the bar.
    let (mut items, mut hidden): (Vec<Item<'_>>, Vec<Item<'_>>) = items.into_iter().partition(|item| !item.more_only);
    let lengths: Vec<f32> = items
        .iter()
        .map(|item| {
            let known: Option<f32> = ui.data_mut(|d| d.get_temp(item.width_id(salt, vertical)));
            known.filter(|w| *w > 0.0).unwrap_or_else(|| item.estimate(ui, vertical))
        })
        .collect();
    let sections: Vec<u16> = items.iter().map(|item| item.section).collect();
    let room = if vertical { ui.available_height() } else { ui.available_width() };
    // With an item kept in More, the More button is always there: leave room for it.
    let shown = fit_beside(&lengths, &sections, gap, more, room, !hidden.is_empty());
    let kept = std::mem::take(&mut hidden);
    let mut last: Option<u16> = None;
    for (index, mut item) in std::mem::take(&mut items).into_iter().enumerate() {
        if index >= shown {
            hidden.push(item);
            continue;
        }
        if last.is_some_and(|s| s != item.section) {
            ui.separator();
        }
        last = Some(item.section);
        let estimate = item.estimate(ui, vertical);
        let rect = ui
            .scope(|ui| {
                // Unlimited room while drawing: a button too long for what is left would shorten
                // its label to fit, and that shortened width would then be remembered as if it fit.
                if !vertical {
                    ui.set_max_width(f32::from(u16::MAX));
                }
                item.show(app, ui, salt, index)
            })
            .response
            .rect;
        let length = if vertical { rect.height() } else { rect.width() };
        // Never remember less than the estimate: a shortened drawing must not make an item "fit".
        let remembered = if matches!(item.kind, Kind::Action(_)) { length.max(estimate) } else { length };
        ui.data_mut(|d| d.insert_temp(item.width_id(salt, vertical), remembered));
    }
    hidden.extend(kept);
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
    if let Some(name) = more_name {
        crate::panels::set_name(ui, &menu.response, name);
    }
    menu.response.on_hover_text(tl!("The items that do not fit on the bar"));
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
    fn an_item_kept_in_more_leaves_room_for_the_more_button() {
        // Three items fit in 158 alone, but with More always there only two do (104 + 4 + 40).
        assert_eq!(super::fit_beside(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 158.0, true), 2);
        assert_eq!(super::fit_beside(&[50.0, 50.0, 50.0], &[0, 0, 0], 4.0, 40.0, 202.0, true), 3);
    }

    #[test]
    fn a_section_change_costs_a_rule_and_a_gap() {
        // 50 + gap 4 + rule 6 + gap 4 + 50 = 114.
        assert_eq!(fit(&[50.0, 50.0], &[0, 1], 4.0, 40.0, 114.0), 2);
        assert_eq!(fit(&[50.0, 50.0], &[0, 1], 4.0, 40.0, 113.0), 1);
    }

    /// A menu item and a popover item of a strip open from the keyboard (focus, Enter) and by a
    /// click, and their rows are named as drawn: the strip's menu control works for every bar.
    #[test]
    fn a_strips_menu_and_popover_open_by_keyboard_and_by_click() {
        use egui::Key;
        use egui_kittest::kittest::Queryable;
        let ctx = egui::Context::default();
        let app = crate::app::ModelApp::with_context(&ctx, crate::args::Cli::default());
        let mut h = egui_kittest::Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(600.0, 300.0)).build_ui_state(
            |ui, app: &mut crate::app::ModelApp| {
                let icon = || craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("settings"));
                let items = vec![
                    super::Item::menu("t.menu", icon(), "Test menu".into(), "A menu".into(), |app, ui| {
                        crate::panels::action_button(app, ui, crate::actions::Action::Uv(crate::uv_ui::UvAction::ProjectBox));
                    }),
                    super::Item::popover("t.popover", icon(), "Test popover".into(), "A popover".into(), |_, ui| {
                        let _ = ui.button("Inside the popover");
                    })
                    .section(1),
                ];
                ui.horizontal(|ui| super::strip(app, ui, "toolbar-test", items));
            },
            app,
        );
        h.run();
        for (button, row) in [("Test menu", "Project UVs: Box"), ("Test popover", "Inside the popover")] {
            assert!(h.query_by_label(row).is_none(), "{row} shows only once opened");
            h.get_by_label(button).focus();
            h.run();
            h.key_press(Key::Enter);
            h.run();
            h.run();
            h.get_by_label(row);
            h.key_press(Key::Escape);
            h.run();
            h.run();
            assert!(h.query_by_label(row).is_none(), "Escape closes {button}");
            h.get_by_label(button).click();
            h.run();
            h.run();
            h.get_by_label(row);
            h.key_press(Key::Escape);
            h.run();
            h.run();
        }
    }
}
