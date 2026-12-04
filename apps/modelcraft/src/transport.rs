//! The transport: the one row of playback controls, drawn by the time bar under the view.
//!
//! Left to right: the transport buttons (Go to Start, Previous Key, Previous Frame, Play / Pause,
//! Next Frame, Next Key, Go to End, Loop) with a button editor that hides the ones a user does not
//! want, the current frame, the frame slider with a tick per key, the playback range, the frame
//! rate and the playback mode, then Auto-Key (a record toggle: a ring while off, a red disc while
//! on), Key Transform and the Animation panel's toggle. When the bar is too narrow, the playback
//! mode, then the frame rate, then the range move into a More menu; the buttons, the current frame
//! and Auto-Key never do.
//!
//! Every button is the suite's icon button (craft-ui `IconButton`) named by its command, with the
//! command's shortcut in its tooltip and its on state (playing, looping, recording) as its
//! selected state. craft-timeline's `TransportBar` draws a similar row, but its buttons carry no
//! tooltips and name themselves with another app's keys, so the row is laid out here.
//!
//! API gap (house rule 16), at craft-libs 092a2c6: `craft_timeline::ui::transport::TransportBar`
//! gives its buttons no tooltip and no app-supplied name or shortcut text, and a custom button has
//! no on state; with those, this row could be that bar.

use craft_ui::contract::{Props as _, Show as _};
use modelcraft_engine::animation::LoopMode;
use modelcraft_engine::{AnimCommand, Command};
use serde::{Deserialize, Serialize};

use crate::actions::Action;
use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::panels::set_name;

/// The narrowest the frame slider gets before the range and rate fields leave the bar.
const SLIDER_MIN: f32 = 100.0;

/// What the transport remembers in the preferences.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportPrefs {
    /// The ids of the buttons left out of the row (the button editor).
    pub hidden: Vec<String>,
}

impl TransportPrefs {
    /// Only the ids of buttons the row has, each once (preferences are user files).
    pub fn cleaned(mut self) -> TransportPrefs {
        let mut seen: Vec<String> = Vec::new();
        self.hidden.retain(|id| {
            let keep = Button::ALL.iter().any(|b| b.id() == id) && !seen.contains(id);
            if keep {
                seen.push(id.clone());
            }
            keep
        });
        self
    }

    /// Whether `b` is on the row.
    pub fn shows(&self, b: Button) -> bool {
        !self.hidden.iter().any(|h| h == b.id())
    }

    /// Put `b` on the row or take it off.
    pub fn set_shown(&mut self, b: Button, shown: bool) {
        self.hidden.retain(|h| h != b.id());
        if !shown {
            self.hidden.push(b.id().to_string());
        }
    }
}

/// A button of the transport row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    GoToStart,
    PrevKey,
    PrevFrame,
    PlayPause,
    NextFrame,
    NextKey,
    GoToEnd,
    Loop,
}

impl Button {
    /// The row, in order.
    pub const ALL: &[Button] =
        &[Button::GoToStart, Button::PrevKey, Button::PrevFrame, Button::PlayPause, Button::NextFrame, Button::NextKey, Button::GoToEnd, Button::Loop];

    /// The command the button runs.
    pub fn action(self) -> AnimAction {
        match self {
            Button::GoToStart => AnimAction::FirstFrame,
            Button::PrevKey => AnimAction::PrevKey,
            Button::PrevFrame => AnimAction::PrevFrame,
            Button::PlayPause => AnimAction::PlayPause,
            Button::NextFrame => AnimAction::NextFrame,
            Button::NextKey => AnimAction::NextKey,
            Button::GoToEnd => AnimAction::LastFrame,
            Button::Loop => AnimAction::LoopPlayback,
        }
    }

    /// The id the preferences keep: the command's.
    pub fn id(self) -> &'static str {
        self.action().id()
    }

    /// The accessible name: the command's, except Play / Pause, which says what a press does.
    pub fn name(self, app: &ModelApp) -> String {
        match self {
            Button::PlayPause if app.anim.playback.playing => tl!("Pause"),
            Button::PlayPause => tl!("Play"),
            b => b.action().label(),
        }
    }

    /// Whether the button shows its on look.
    fn on(self, app: &ModelApp) -> bool {
        match self {
            Button::PlayPause => app.anim.playback.playing,
            Button::Loop => app.anim.playback.mode != LoopMode::Once,
            _ => false,
        }
    }

    fn icon(self, app: &ModelApp) -> &'static str {
        match self {
            Button::PlayPause if app.anim.playback.playing => "pause",
            b => crate::action_icons::icon(Action::Anim(b.action())).unwrap_or("square"),
        }
    }
}

/// `name` with the command's shortcut, as a tooltip.
fn tip(app: &ModelApp, a: AnimAction, name: &str) -> String {
    let chord = Action::Anim(a).shortcut_text(app);
    if chord.is_empty() { name.to_string() } else { format!("{name} ({chord})") }
}

/// The suite's icon button: `name` is its accessible name, `tip` its tooltip, `on` its selected
/// look; `danger` draws it in the theme's danger colour.
fn icon_button(ui: &mut egui::Ui, salt: &'static str, icon: &'static str, name: String, tip: String, on: bool, danger: bool) -> bool {
    let spec = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(icon));
    let mut b = craft_ui::buttons::IconButton::new(spec).label(name).tooltip(tip).selected(on).id_salt(("transport", salt));
    if danger {
        b = b.variant(craft_theme::Variant::look(craft_theme::Emphasis::Ghost, craft_theme::variant::Tone::Bad));
    }
    b.show(ui).clicked()
}

/// Where a group's width is kept between passes.
fn width_id(key: &'static str) -> egui::Id {
    egui::Id::unique(("transport-width", key))
}

fn known_width(ui: &egui::Ui, key: &'static str, guess: f32) -> f32 {
    let w: Option<f32> = ui.data(|d| d.get_temp(width_id(key)));
    w.filter(|w| *w > 0.0).unwrap_or(guess)
}

/// Draw `add` and remember how wide it was.
fn group(app: &mut ModelApp, ui: &mut egui::Ui, key: &'static str, add: impl FnOnce(&mut ModelApp, &mut egui::Ui)) {
    let w = ui.scope(|ui| add(app, ui)).response.rect.width();
    ui.data_mut(|d| d.insert_temp(width_id(key), w));
}

/// The optional groups right of the slider, in the order they stay on the bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Extra {
    Range,
    Rate,
    Mode,
}

impl Extra {
    const ALL: [Extra; 3] = [Extra::Range, Extra::Rate, Extra::Mode];

    fn key(self) -> &'static str {
        match self {
            Extra::Range => "range",
            Extra::Rate => "rate",
            Extra::Mode => "mode",
        }
    }

    fn guess(self) -> f32 {
        match self {
            Extra::Range => 150.0,
            Extra::Rate => 70.0,
            Extra::Mode => 110.0,
        }
    }

    fn draw(self, app: &mut ModelApp, ui: &mut egui::Ui) {
        match self {
            Extra::Range => range_fields(app, ui),
            Extra::Rate => rate_field(app, ui),
            Extra::Mode => mode_button(app, ui),
        }
    }
}

/// Which of the optional groups fit beside the fixed ones in `room`. `fixed` is the width of
/// everything that always shows, `widths` the optional groups' widths in [`Extra::ALL`] order,
/// `more` the More button's width and `gap` the space between two groups. Every group shows
/// when they all fit; otherwise the leading ones that fit beside the More button.
pub(crate) fn fit_extras(fixed: f32, widths: [f32; 3], more: f32, gap: f32, room: f32) -> [bool; 3] {
    let all: f32 = fixed + widths.iter().map(|w| w + gap).sum::<f32>();
    if all <= room {
        return [true; 3];
    }
    let mut left = room - fixed - more - gap;
    let mut shown = [false; 3];
    for (i, w) in widths.iter().enumerate() {
        if *w + gap > left {
            break;
        }
        left -= *w + gap;
        shown[i] = true;
    }
    shown
}

/// The transport row, laid out along the rest of the current row of `ui`.
pub fn bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_width();
    // The always-shown parts: buttons and their editor, the current frame, the slider at its
    // narrowest, the record group, and the rules between them.
    let record_w = known_width(ui, "record", 100.0);
    let fixed = known_width(ui, "buttons", 260.0) + known_width(ui, "time", 80.0) + SLIDER_MIN + record_w + 4.0 * gap + 12.0;
    let widths = Extra::ALL.map(|e| known_width(ui, e.key(), e.guess()));
    let more_w = known_width(ui, "more", 60.0);
    let shown = fit_extras(fixed, widths, more_w, gap, room);
    let all_shown = shown.iter().all(|s| *s);

    group(app, ui, "buttons", buttons);
    ui.separator();
    group(app, ui, "time", frame_field);
    // The slider takes what the groups right of it leave.
    let extras: f32 = widths.iter().zip(shown).filter(|(_, s)| *s).map(|(w, _)| w + gap).sum();
    let right = extras + if all_shown { 0.0 } else { more_w + gap } + record_w + 2.0 * gap + 6.0;
    let slider_w = (ui.available_width() - right).max(60.0);
    slider(app, ui, slider_w);
    for (e, s) in Extra::ALL.iter().zip(shown) {
        if s {
            group(app, ui, e.key(), |app, ui| e.draw(app, ui));
        }
    }
    if !all_shown {
        group(app, ui, "more", |app, ui| {
            let r = ui.menu_button(tl!("More"), |ui| {
                for (e, s) in Extra::ALL.iter().zip(shown) {
                    if !s {
                        ui.horizontal(|ui| e.draw(app, ui));
                    }
                }
            });
            set_name(ui, &r.response, tl!("More time controls"));
            r.response.on_hover_text(tl!("The range, frame rate and playback mode that do not fit on the bar"));
        });
    }
    ui.separator();
    group(app, ui, "record", record);
}

/// The transport buttons the user keeps, then the button editor.
fn buttons(app: &mut ModelApp, ui: &mut egui::Ui) {
    for &b in Button::ALL {
        if !app.time_bar.prefs.shows(b) {
            continue;
        }
        let a = b.action();
        let name = b.name(app);
        let tooltip = tip(app, a, &name);
        if icon_button(ui, b.id(), b.icon(app), name, tooltip, b.on(app), false) {
            crate::anim_ui::act(app, a);
        }
    }
    let editor = ui.menu_button("+", |ui| {
        ui.label(egui::RichText::new(tl!("Buttons on the transport")).strong());
        let mut changed = false;
        for &b in Button::ALL {
            let mut on = app.time_bar.prefs.shows(b);
            if ui.checkbox(&mut on, b.action().label()).changed() {
                app.time_bar.prefs.set_shown(b, on);
                changed = true;
            }
        }
        ui.separator();
        if ui.button(tl!("Show All Buttons")).clicked() {
            app.time_bar.prefs.hidden.clear();
            changed = true;
        }
        if changed {
            app.store_prefs();
        }
    });
    set_name(ui, &editor.response, tl!("Transport buttons"));
    editor.response.on_hover_text(tl!("Choose which buttons the transport shows"));
}

/// The current frame.
fn frame_field(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut f = app.doc.scene.anim.frame;
    let r = ui.add(egui::DragValue::new(&mut f).speed(0.25).max_decimals(2).suffix(" F"));
    set_name(ui, &r, tl!("Current frame"));
    if r.changed() && f.is_finite() {
        app.doc.set_frame(f);
    }
    crate::context_menu::attach(ui, &r, |ui| crate::time_bar::menu(app, ui));
}

/// The frame slider over the playback range, with a tick for every key of the selection.
fn slider(app: &mut ModelApp, ui: &mut egui::Ui, width: f32) {
    let time = app.doc.scene.anim.time;
    let (start, end) = (time.start, time.end.max(time.start + 1.0));
    let mut f = app.doc.scene.anim.frame;
    ui.spacing_mut().slider_width = width;
    let r = ui.add(egui::Slider::new(&mut f, start..=end).step_by(1.0).show_value(false));
    set_name(ui, &r, tl!("Frame slider"));
    // The slider snaps to whole frames, which would also "change" an in-between frame while the
    // timeline plays smoothly; only a drag, a click or a key on the slider moves the frame.
    let pressed = r.has_focus() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
    if r.changed() && (r.dragged() || r.clicked() || pressed) && f.is_finite() {
        app.doc.set_frame(f);
    }
    crate::context_menu::attach(ui, &r, |ui| crate::time_bar::menu(app, ui));
    let rect = r.rect;
    let span = (end - start).max(1e-9);
    let ticks: Vec<f32> = crate::time_bar::key_times(app)
        .iter()
        .filter(|t| (start..=end).contains(*t))
        .map(|t| rect.left() + 6.0 + ((t - start) / span) as f32 * (rect.width() - 12.0))
        .collect();
    let p = ui.painter();
    for x in ticks {
        p.line_segment([egui::pos2(x, rect.top() + 1.0), egui::pos2(x, rect.top() + 6.0)], egui::Stroke::new(2.0, KEY_TICK));
    }
}

/// Key ticks: a warm yellow, like the key sheet's diamonds, readable on the panel colour.
const KEY_TICK: egui::Color32 = egui::Color32::from_rgb(0xE8, 0xC0, 0x4A);

/// The scene's playback range: one undo step per change.
fn range_fields(app: &mut ModelApp, ui: &mut egui::Ui) {
    let time = app.doc.scene.anim.time;
    ui.label(tl!("Start"));
    if let Some(s) = crate::anim_ui::number(ui, tl!("Start"), time.start, 0.25, None, 0) {
        app.run(Command::Anim(AnimCommand::SetTimeRange { start: Some(s), end: Some(time.end.max(s)), fps: None }));
    }
    ui.label(tl!("End"));
    if let Some(e) = crate::anim_ui::number(ui, tl!("End"), time.end, 0.25, None, 0) {
        app.run(Command::Anim(AnimCommand::SetTimeRange { start: Some(time.start.min(e)), end: Some(e), fps: None }));
    }
}

/// The scene's frame rate.
fn rate_field(app: &mut ModelApp, ui: &mut egui::Ui) {
    let fps = app.doc.scene.anim.time.fps;
    let r = crate::anim_ui::number(ui, tl!("Frames per second"), fps, 0.1, Some((1.0, 1000.0)), 3);
    ui.label(tl!("fps"));
    if let Some(fps) = r {
        app.run(Command::Anim(AnimCommand::SetTimeRange { start: None, end: None, fps: Some(fps) }));
    }
}

/// The name of a playback mode.
pub fn mode_label(m: LoopMode) -> String {
    match m {
        LoopMode::Once => tl!("Play Once"),
        LoopMode::Loop => tl!("Loop"),
        LoopMode::PingPong => tl!("Back and Forth"),
    }
}

/// The playback mode: one button that cycles Play Once, Loop and Back and Forth.
fn mode_button(app: &mut ModelApp, ui: &mut egui::Ui) {
    let label = mode_label(app.anim.playback.mode);
    let r = ui.button(label.clone());
    set_name(ui, &r, crate::tlf!("{mode}, playback mode", mode = label.clone()));
    let a = AnimAction::CycleLoopMode;
    let r = r.on_hover_text(tip(app, a, &crate::tlf!("Playback mode: {mode}. Press for the next mode.", mode = label)));
    if r.clicked() {
        crate::anim_ui::act(app, a);
    }
}

/// Auto-Key, Key Transform and the Animation panel's toggle.
fn record(app: &mut ModelApp, ui: &mut egui::Ui) {
    let auto = app.doc.scene.anim.auto_key;
    let a = AnimAction::AutoKey;
    // Never colour alone: the glyph changes shape too (a ring while off, a disc while on).
    let (icon, state) = if auto { ("circle_filled", tl!("Auto-Key is on: edits set keys")) } else { ("circle", tl!("Auto-Key is off")) };
    let tooltip = tip(app, a, &state);
    if icon_button(ui, "auto-key", icon, tl!("Auto-Key"), tooltip, auto, auto) {
        crate::anim_ui::act(app, a);
    }
    let a = AnimAction::KeyTransform;
    let name = a.label();
    let tooltip = tip(app, a, &name);
    if icon_button(ui, "key", "key_linear", name, tooltip, false, false) {
        crate::anim_ui::act(app, a);
    }
    let a = AnimAction::TogglePanel;
    let tooltip = tip(app, a, &tl!("Show the key sheet and the curve editor"));
    if icon_button(ui, "panel", "panels_top_left", a.label(), tooltip, app.anim.open, false) {
        crate::anim_ui::act(app, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_shows_when_the_bar_is_long_enough() {
        // fixed 400 + (100 + 4) + (50 + 4) + (80 + 4) = 642.
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 40.0, 4.0, 642.0), [true; 3]);
    }

    #[test]
    fn the_mode_leaves_first_then_the_rate_then_the_range() {
        // Beside More (40 + 4): 400 + 44 + 104 + 54 = 602 keeps the range and the rate.
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 40.0, 4.0, 641.0), [true, true, false]);
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 40.0, 4.0, 601.0), [true, false, false]);
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 40.0, 4.0, 547.0), [false, false, false]);
        // A bar narrower than the fixed parts shows none and never a negative room.
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 40.0, 4.0, 10.0), [false, false, false]);
    }

    #[test]
    fn saved_hidden_buttons_are_cleaned() {
        let p = TransportPrefs { hidden: vec!["anim.next_key".into(), "nonsense".into(), "anim.next_key".into(), "anim.loop".into()] }.cleaned();
        assert_eq!(p.hidden, vec!["anim.next_key".to_string(), "anim.loop".to_string()]);
        assert!(!p.shows(Button::NextKey));
        assert!(p.shows(Button::PlayPause));
        let mut p = p;
        p.set_shown(Button::NextKey, true);
        assert!(p.shows(Button::NextKey));
    }
}
