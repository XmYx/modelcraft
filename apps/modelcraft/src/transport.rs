//! The transport: the one row of playback controls, drawn by the time bar under the view.
//!
//! Left to right: the transport buttons (Go to Start, Previous Key, Previous Frame, Play
//! Backwards, Play / Pause, Stop, Next Frame, Next Key, Go to End, Loop, Add Marker, Set Range
//! Start Here, Set Range End Here) with a button editor that
//! hides the ones a user does not want, the current time (as frames, seconds or timecode), the
//! frame slider with a tick per key, the markers and the preview range (`markers_ui.rs`), the
//! playback range with the Preview Range switch, the frame rate, then the playback mode,
//! the speed and Every Frame, a More menu (cached playback, and whatever did not fit), then
//! Auto-Key (a record toggle: a ring while off, a red disc while on), Key Transform and the
//! Animation panel's toggle. When the bar is too narrow, the playback group, then the frame rate,
//! then the range move into More; the buttons, the current time and Auto-Key never do.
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

use craft_ui::primitives::IconSpec;
use modelcraft_engine::animation::SPEEDS;
use modelcraft_engine::animation::clock::MAX_FRAME;

use crate::actions::Action;
use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::panels::set_name;

/// The narrowest the frame slider gets before the range and rate fields leave the bar.
const SLIDER_MIN: f32 = 320.0;

/// What the transport remembers in the preferences.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportPrefs {
    /// The ids of the buttons left out of the row (the button editor).
    pub hidden: Vec<String>,
    /// How the current time reads.
    pub time_display: TimeDisplay,
}

/// How the current time reads: `24 F`, `1.00 s` or `00:00:01:00` at the scene's frame rate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeDisplay {
    #[default]
    Frames,
    Seconds,
    Timecode,
}

impl TimeDisplay {
    pub const ALL: [TimeDisplay; 3] = [TimeDisplay::Frames, TimeDisplay::Seconds, TimeDisplay::Timecode];

    pub fn label(self) -> String {
        match self {
            TimeDisplay::Frames => tl!("Frames"),
            TimeDisplay::Seconds => tl!("Seconds"),
            TimeDisplay::Timecode => tl!("Timecode"),
        }
    }

    /// The display after this one.
    pub fn next(self) -> TimeDisplay {
        match self {
            TimeDisplay::Frames => TimeDisplay::Seconds,
            TimeDisplay::Seconds => TimeDisplay::Timecode,
            TimeDisplay::Timecode => TimeDisplay::Frames,
        }
    }
}

/// A usable frame rate (24 for a broken one).
fn fps_of(fps: f64) -> f64 {
    if fps.is_finite() && fps > 0.0 { fps } else { 24.0 }
}

fn timecode_format(fps: f64) -> craft_timeline::TimeFormat {
    craft_timeline::TimeFormat::timecode(craft_timeline::rate::rate_from_f64(fps_of(fps))).display(craft_timeline::TimeDisplay::Timecode)
}

/// `frame` as text in display `d` at `fps`: `24 F`, `1.00 s` or `00:00:01:00` (the nearest frame).
pub fn format_time(frame: f64, d: TimeDisplay, fps: f64) -> String {
    let frame = if frame.is_finite() { frame.clamp(-MAX_FRAME, MAX_FRAME) } else { 0.0 };
    match d {
        TimeDisplay::Frames if (frame - frame.round()).abs() < 1e-6 => format!("{} F", frame.round() as i64),
        TimeDisplay::Frames => format!("{frame:.2} F"),
        TimeDisplay::Seconds => format!("{:.2} s", frame / fps_of(fps)),
        TimeDisplay::Timecode => craft_timeline::timecode::format_timecode_frames(frame.round() as i64, timecode_format(fps).rate, false),
    }
}

/// Typed time as a frame, in any of the three displays whatever `d` is: `01:00:02:03` or
/// `0:2:03` is timecode, `1.5s` seconds, `36F` frames; a bare number is read in display `d`.
/// `current` is the frame a relative timecode (`+10`) counts from. `None` for anything else.
pub fn parse_time(text: &str, d: TimeDisplay, fps: f64, current: f64) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() || t.len() > 64 {
        return None;
    }
    let fps = fps_of(fps);
    let timecode = |s: &str| {
        let current = if current.is_finite() { current.clamp(-MAX_FRAME, MAX_FRAME).round() as i64 } else { 0 };
        craft_timeline::timecode::parse_frames(s, &timecode_format(fps), current).ok().map(|f| f as f64)
    };
    let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let frame = if t.contains([':', ';']) {
        timecode(t)?
    } else if let Some(s) = t.strip_suffix(['s', 'S']) {
        number(s)? * fps
    } else if let Some(f) = t.strip_suffix(['F', 'f']) {
        number(f)?
    } else {
        match d {
            TimeDisplay::Frames => number(t)?,
            TimeDisplay::Seconds => number(t)? * fps,
            TimeDisplay::Timecode => timecode(t)?,
        }
    };
    frame.is_finite().then(|| frame.clamp(-MAX_FRAME, MAX_FRAME))
}

/// A speed as the menu writes it: `¼×`, `½×`, `1×`, `2×`, `4×`.
pub fn speed_text(s: f64) -> String {
    if s == 0.25 {
        "¼×".into()
    } else if s == 0.5 {
        "½×".into()
    } else {
        format!("{s}×")
    }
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
    PlayBackwards,
    PlayPause,
    Stop,
    NextFrame,
    NextKey,
    GoToEnd,
    Loop,
    AddMarker,
    MarkIn,
    MarkOut,
}

impl Button {
    /// The row, in order.
    pub const ALL: &[Button] = &[
        Button::GoToStart,
        Button::PrevKey,
        Button::PrevFrame,
        Button::PlayBackwards,
        Button::PlayPause,
        Button::Stop,
        Button::NextFrame,
        Button::NextKey,
        Button::GoToEnd,
        Button::Loop,
        Button::AddMarker,
        Button::MarkIn,
        Button::MarkOut,
    ];

    /// The marker and range-mark buttons, which leave a narrow bar before the others.
    pub fn is_mark(self) -> bool {
        matches!(self, Button::AddMarker | Button::MarkIn | Button::MarkOut)
    }

    /// The command the button runs.
    pub fn action(self) -> AnimAction {
        match self {
            Button::GoToStart => AnimAction::FirstFrame,
            Button::PrevKey => AnimAction::PrevKey,
            Button::PrevFrame => AnimAction::PrevFrame,
            Button::PlayBackwards => AnimAction::PlayBackwards,
            Button::PlayPause => AnimAction::PlayPause,
            Button::Stop => AnimAction::Stop,
            Button::NextFrame => AnimAction::NextFrame,
            Button::NextKey => AnimAction::NextKey,
            Button::GoToEnd => AnimAction::LastFrame,
            Button::Loop => AnimAction::LoopPlayback,
            Button::AddMarker => AnimAction::AddMarker,
            Button::MarkIn => AnimAction::SetRangeStart,
            Button::MarkOut => AnimAction::SetRangeEnd,
        }
    }

    /// The id the preferences keep: the command's.
    pub fn id(self) -> &'static str {
        self.action().id()
    }

    /// The accessible name: the command's, except Play / Pause, which says what a press does.
    pub fn name(self, app: &ModelApp) -> String {
        let p = &app.anim.playback;
        match self {
            Button::PlayPause if p.playing && !p.backwards() => tl!("Pause"),
            Button::PlayPause => tl!("Play"),
            b => b.action().label(),
        }
    }

    /// Whether the button shows its on look.
    fn on(self, app: &ModelApp) -> bool {
        let p = &app.anim.playback;
        match self {
            Button::PlayPause => p.playing && !p.backwards(),
            Button::PlayBackwards => p.playing && p.backwards(),
            Button::Loop => app.anim.playback.mode != LoopMode::Once,
            _ => false,
        }
    }

    /// Which cluster of the row the button sits in: the backward steps, play and stop, the
    /// forward steps, loop, and the marker and range marks.
    fn cluster(self) -> u8 {
        match self {
            Button::GoToStart | Button::PrevKey | Button::PrevFrame => 0,
            Button::PlayBackwards | Button::PlayPause | Button::Stop => 1,
            Button::NextFrame | Button::NextKey | Button::GoToEnd => 2,
            Button::Loop => 3,
            Button::AddMarker | Button::MarkIn | Button::MarkOut => 4,
        }
    }

    fn icon(self, app: &ModelApp) -> IconSpec<'static> {
        use crate::glyphs::{Glyph, spec};
        let p = &app.anim.playback;
        // Play, Play Backwards and Stop are filled, so they stand out from the outlined steps.
        match self {
            Button::PlayBackwards if p.playing && p.backwards() => spec(Glyph::Pause),
            Button::PlayBackwards => spec(Glyph::PlayBackwards),
            Button::PlayPause if p.playing && !p.backwards() => spec(Glyph::Pause),
            Button::PlayPause => spec(Glyph::Play),
            Button::Stop => spec(Glyph::Stop),
            b => svg(crate::action_icons::icon(Action::Anim(b.action())).unwrap_or("square")),
        }
    }
}

/// `name` with the command's shortcut, as a tooltip.
fn tip(app: &ModelApp, a: AnimAction, name: &str) -> String {
    let chord = Action::Anim(a).shortcut_text(app);
    if chord.is_empty() { name.to_string() } else { format!("{name} ({chord})") }
}

/// An icon of the suite's set.
fn svg(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new(name))
}

/// The suite's icon button: `name` is its accessible name, `tip` its tooltip, `on` its selected
/// look.
fn icon_button(ui: &mut egui::Ui, salt: &'static str, icon: IconSpec<'static>, name: String, tip: String, on: bool) -> bool {
    craft_ui::buttons::IconButton::new(icon).label(name).tooltip(tip).selected(on).id_salt(("transport", salt)).show(ui).clicked()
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
            Extra::Range => 180.0,
            Extra::Rate => 70.0,
            Extra::Mode => 240.0,
        }
    }

    fn draw(self, app: &mut ModelApp, ui: &mut egui::Ui) {
        match self {
            Extra::Range => range_fields(app, ui),
            Extra::Rate => rate_field(app, ui),
            Extra::Mode => playback_group(app, ui),
        }
    }
}

/// Which of the optional groups fit beside the fixed ones in `room`. `fixed` is the width of
/// everything that always shows (the More button among it), `widths` the optional groups'
/// widths in [`Extra::ALL`] order and `gap` the space between two groups: the leading ones
/// that fit.
pub(crate) fn fit_extras(fixed: f32, widths: [f32; 3], gap: f32, room: f32) -> [bool; 3] {
    let mut left = room - fixed;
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

/// How many of the squeezable parts (the unit word, the button editor, the marker buttons, in
/// that order) must leave a bar of `room` for the always-shown parts, `fixed` wide, to fit;
/// `savings` are their widths.
pub(crate) fn squeeze_level(fixed: f32, savings: [f32; 3], room: f32) -> usize {
    let mut need = fixed;
    for (i, s) in savings.iter().enumerate() {
        if need <= room {
            return i;
        }
        need -= s;
    }
    3
}

/// The transport row, laid out along the rest of the current row of `ui`.
pub fn bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    let gap = ui.spacing().item_spacing.x;
    let room = ui.available_width();
    // The always-shown parts: buttons and their editor, the current frame, the slider at its
    // narrowest, the record group, and the rules between them.
    let record_w = known_width(ui, "record", 100.0);
    let more_w = known_width(ui, "more", 60.0);
    let (unit_w, editor_w, marks_w) = (known_width(ui, "unit", 60.0), known_width(ui, "editor", 28.0), known_width(ui, "marks", 110.0));
    let fixed =
        known_width(ui, "buttons", 330.0) + marks_w + editor_w + known_width(ui, "time", 80.0) + unit_w + SLIDER_MIN + more_w + record_w + 8.0 * gap + 12.0;
    // Too narrow for even these: the unit word goes, then the button editor and then the marker
    // buttons move into More; the playback buttons, the time and Auto-Key stay.
    let squeeze = squeeze_level(fixed, [unit_w + gap, editor_w + gap, marks_w + gap], room);
    let (show_unit, show_editor, show_marks) = (squeeze < 1, squeeze < 2, squeeze < 3);
    let saved: f32 = [unit_w + gap, editor_w + gap, marks_w + gap].iter().take(squeeze).sum();
    let widths = Extra::ALL.map(|e| known_width(ui, e.key(), e.guess()));
    let shown = fit_extras(fixed - saved, widths, gap, room);

    group(app, ui, "buttons", |app, ui| buttons(app, ui, false));
    if show_marks {
        ui.separator();
        group(app, ui, "marks", |app, ui| buttons(app, ui, true));
    }
    if show_editor {
        group(app, ui, "editor", |app, ui| editor(app, ui, false));
    }
    ui.separator();
    group(app, ui, "time", time_field);
    if show_unit {
        group(app, ui, "unit", unit_button);
    }
    // The scene range sits at the slider's two ends; the slider takes what is left.
    let range_on_bar = shown[0];
    if range_on_bar {
        group(app, ui, "range-start", range_start);
    }
    let extras: f32 = widths.iter().zip(shown).filter(|(_, s)| *s).map(|(w, _)| w + gap).sum();
    let start_w = if range_on_bar { known_width(ui, "range-start", 50.0) + gap } else { 0.0 };
    let right = extras - start_w + more_w + gap + record_w + 2.0 * gap + 6.0;
    let slider_w = (ui.available_width() - right).max(60.0);
    slider(app, ui, slider_w);
    if range_on_bar {
        group(app, ui, "range-end", range_end);
        let w = known_width(ui, "range-start", 50.0) + gap + known_width(ui, "range-end", 80.0);
        ui.data_mut(|d| d.insert_temp(width_id("range"), w));
    }
    for (e, s) in Extra::ALL.iter().zip(shown).skip(1) {
        if s {
            group(app, ui, e.key(), |app, ui| e.draw(app, ui));
        }
    }
    group(app, ui, "more", |app, ui| {
        let r = ui.menu_button(tl!("More"), |ui| {
            for (e, s) in Extra::ALL.iter().zip(shown) {
                if !s {
                    ui.horizontal(|ui| e.draw(app, ui));
                    ui.separator();
                }
            }
            if !show_marks {
                let marks: Vec<Button> = Button::ALL.iter().copied().filter(|b| b.is_mark() && app.time_bar.prefs.shows(*b)).collect();
                for b in marks {
                    crate::panels::action_button(app, ui, Action::Anim(b.action()));
                }
                ui.separator();
            }
            if !show_editor {
                editor(app, ui, true);
                ui.separator();
            }
            cache_entries(app, ui);
        });
        if app.time_bar.open_more {
            egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r.response));
        }
        set_name(ui, &r.response, tl!("More time controls"));
        r.response.on_hover_text(tl!("Cached playback, and the time controls that do not fit on the bar"));
    });
    ui.separator();
    group(app, ui, "record", record);
}

/// The transport buttons the user keeps: the playback ones, or (`marks`) the marker and range
/// ones.
fn buttons(app: &mut ModelApp, ui: &mut egui::Ui, marks: bool) {
    let mut last: Option<u8> = None;
    for &b in Button::ALL {
        if !app.time_bar.prefs.shows(b) || b.is_mark() != marks {
            continue;
        }
        // A small gap between the clusters: back | play | forward | loop.
        if last.is_some_and(|c| c != b.cluster()) {
            ui.add_space(6.0);
        }
        last = Some(b.cluster());
        let a = b.action();
        let name = b.name(app);
        let tooltip = tip(app, a, &name);
        let on = b.on(app);
        if icon_button(ui, b.id(), b.icon(app), name, tooltip, on) {
            crate::anim_ui::act(app, a);
        }
    }
}

/// The button editor: a "+" menu on the bar, or a submenu of More on a narrow bar.
fn editor(app: &mut ModelApp, ui: &mut egui::Ui, in_more: bool) {
    let label = if in_more { tl!("Transport Buttons") } else { "+".to_string() };
    let editor = ui.menu_button(label, |ui| editor_entries(app, ui));
    set_name(ui, &editor.response, tl!("Transport buttons"));
    editor.response.on_hover_text(tl!("Choose which buttons the transport shows"));
}

fn editor_entries(app: &mut ModelApp, ui: &mut egui::Ui) {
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
}

/// The current time.
fn time_field(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut f = app.doc.scene.anim.frame;
    let (d, fps, current) = (app.time_bar.prefs.time_display, app.doc.scene.anim.time.fps, f);
    let field =
        egui::DragValue::new(&mut f).speed(0.25).custom_formatter(move |v, _| format_time(v, d, fps)).custom_parser(move |s| parse_time(s, d, fps, current));
    let r = ui.add(field);
    // The same name whatever the display: it is the frame the field moves.
    set_name(ui, &r, tl!("Current frame"));
    let r = r.on_hover_text(tl!("The current time. Type frames (36F), seconds (1.5s) or timecode (00:00:01:12)."));
    if r.changed() && f.is_finite() {
        app.doc.set_frame(f);
    }
    crate::context_menu::attach(ui, &r, |ui| {
        display_entries(app, ui);
        ui.separator();
        crate::time_bar::menu(app, ui);
    });
}

/// The unit word beside the time, which switches the display; it leaves a narrow bar first (the
/// field's context menu and Switch Time Display stay).
fn unit_button(app: &mut ModelApp, ui: &mut egui::Ui) {
    let d = app.time_bar.prefs.time_display;
    let unit = ui.add(egui::Button::new(egui::RichText::new(d.label()).small()).frame(false));
    set_name(ui, &unit, crate::tlf!("{display}, time display", display = d.label()));
    let a = AnimAction::SwitchTimeDisplay;
    let unit = unit.on_hover_text(tip(app, a, &crate::tlf!("The time reads in {display}. Press for the next display.", display = d.label())));
    if unit.clicked() {
        crate::anim_ui::act(app, a);
    }
    crate::context_menu::attach(ui, &unit, |ui| display_entries(app, ui));
}

/// A choice of the three displays, for the context menus of the time field.
fn display_entries(app: &mut ModelApp, ui: &mut egui::Ui) {
    for d in TimeDisplay::ALL {
        if ui.radio(app.time_bar.prefs.time_display == d, d.label()).clicked() {
            set_display(app, d);
            ui.close();
        }
    }
}

/// Show the current time in `d` and keep the choice.
pub fn set_display(app: &mut ModelApp, d: TimeDisplay) {
    app.time_bar.prefs.time_display = d;
    app.store_prefs();
    app.status = crate::tlf!("The current time reads in {display}", display = d.label());
}

/// Cached playback and its memory, in the More menu.
fn cache_entries(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut cached = app.anim.cached;
    let size = match app.doc.eval.playback_cache() {
        Some(c) => crate::tlf!("{count} cached, {mb} MB", count = c.len(), mb = c.used() / 1_048_576),
        None => tl!("Nothing cached"),
    };
    let r = ui.checkbox(&mut cached, tl!("Cached Playback"));
    let r = r.on_hover_text(crate::tlf!("Frames played once play back from memory until something changes ({size})", size = size.clone()));
    if r.changed() {
        crate::anim_ui::act(app, AnimAction::CachedPlayback);
    }
    if app.anim.cached {
        ui.label(egui::RichText::new(size).small().color(crate::theme::text_dim()));
    }
    if ui.button(AnimAction::ClearPlaybackCache.label()).clicked() {
        crate::anim_ui::act(app, AnimAction::ClearPlaybackCache);
    }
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
    crate::markers_ui::overlay(app, ui, rect, start, end);
}

/// Key ticks: a warm yellow, like the key sheet's diamonds, readable on the panel colour.
const KEY_TICK: egui::Color32 = egui::Color32::from_rgb(0xE8, 0xC0, 0x4A);

/// The range's start, at the slider's left end: an unlabelled number field named "Range start".
/// One undo step per change.
fn range_start(app: &mut ModelApp, ui: &mut egui::Ui) {
    let time = app.doc.scene.anim.time;
    let r = ui.scope(|ui| crate::anim_ui::number(ui, tl!("Range start"), time.start, 0.25, None, 0));
    r.response.on_hover_text(tl!("Range start"));
    if let Some(s) = r.inner {
        app.run(Command::Anim(AnimCommand::SetTimeRange { start: Some(s), end: Some(time.end.max(s)), fps: None }));
    }
}

/// The range's end, at the slider's right end, and the Preview Range switch as an icon toggle.
fn range_end(app: &mut ModelApp, ui: &mut egui::Ui) {
    let time = app.doc.scene.anim.time;
    let r = ui.scope(|ui| crate::anim_ui::number(ui, tl!("Range end"), time.end, 0.25, None, 0));
    r.response.on_hover_text(tl!("Range end"));
    if let Some(e) = r.inner {
        app.run(Command::Anim(AnimCommand::SetTimeRange { start: Some(time.start.min(e)), end: Some(e), fps: None }));
    }
    let a = AnimAction::TogglePreviewRange;
    let on = app.doc.scene.anim.preview.is_some();
    let tooltip = tip(
        app,
        a,
        &tl!("Preview Range: play, go to the start and go to the end within the In and Out frames set by Set Range Start Here and Set Range End Here"),
    );
    if icon_button(ui, "preview-range", svg("crop_overlay_grid"), a.label(), tooltip, on) {
        crate::anim_ui::act(app, a);
    }
}

/// The scene's range in the More menu of a narrow bar, with labels.
fn range_fields(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(tl!("Range start"));
    range_start(app, ui);
    ui.label(tl!("Range end"));
    range_end(app, ui);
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

/// The playback mode, the speed and Every Frame.
fn playback_group(app: &mut ModelApp, ui: &mut egui::Ui) {
    mode_button(app, ui);
    let speed = app.anim.playback.speed();
    let text = speed_text(speed);
    let r = ui.menu_button(text.clone(), |ui| {
        for s in SPEEDS {
            if ui.radio(speed == s, speed_text(s)).clicked() {
                app.anim.playback.set_speed(s);
                app.status = crate::tlf!("Playback speed {speed}", speed = speed_text(s));
                ui.close();
            }
        }
        ui.separator();
        crate::context_menu::entries(app, ui, [Action::Anim(AnimAction::Faster), Action::Anim(AnimAction::Slower)]);
    });
    set_name(ui, &r.response, crate::tlf!("{speed}, playback speed", speed = text));
    r.response.on_hover_text(tl!("Playback speed. Sound plays only at 1× forwards."));
    let every = app.anim.playback.every_frame;
    let a = AnimAction::EveryFrame;
    let r = ui.add(egui::Button::selectable(every, tl!("Every Frame")));
    let r = r.on_hover_text(tip(app, a, &tl!("Show every frame, one per screen update, however long it takes; off, playback keeps time and skips frames")));
    if r.clicked() {
        crate::anim_ui::act(app, a);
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
    // Never colour alone: the glyph changes shape too (a ring while off, a disc in the theme's
    // danger colour while on), and the on state is the button's selected state in the tree. The
    // disc is painted over the button, since its selected look recolours the icon.
    let state = if auto { tl!("Auto-Key is on: edits set keys") } else { tl!("Auto-Key is off") };
    let tooltip = tip(app, a, &state);
    let b = craft_ui::buttons::IconButton::new(svg("circle")).label(tl!("Auto-Key")).tooltip(tooltip).selected(auto).id_salt(("transport", "auto-key"));
    let r = b.show(ui);
    if auto {
        let rect = r.response.rect;
        ui.painter().circle_filled(rect.center(), rect.width().min(rect.height()) * 0.24, crate::theme::palette().bad);
    }
    if r.clicked() {
        crate::anim_ui::act(app, a);
    }
    let a = AnimAction::KeyTransform;
    let name = a.label();
    let tooltip = tip(app, a, &name);
    if icon_button(ui, "key", svg("key_linear"), name, tooltip, false) {
        crate::anim_ui::act(app, a);
    }
    let a = AnimAction::TogglePanel;
    let tooltip = tip(app, a, &tl!("Show the key sheet and the curve editor"));
    if icon_button(ui, "panel", svg("panels_top_left"), a.label(), tooltip, app.anim.open) {
        crate::anim_ui::act(app, a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_then_the_editor_then_the_marks_leave_a_narrow_bar() {
        assert_eq!(squeeze_level(500.0, [60.0, 30.0, 110.0], 500.0), 0);
        assert_eq!(squeeze_level(500.0, [60.0, 30.0, 110.0], 440.0), 1);
        assert_eq!(squeeze_level(500.0, [60.0, 30.0, 110.0], 410.0), 2);
        assert_eq!(squeeze_level(500.0, [60.0, 30.0, 110.0], 300.0), 3);
        assert_eq!(squeeze_level(500.0, [60.0, 30.0, 110.0], 10.0), 3);
    }

    #[test]
    fn the_playback_group_leaves_first_then_the_rate_then_the_range() {
        // fixed 400; (100 + 4) + (50 + 4) + (80 + 4) = 242.
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 4.0, 642.0), [true; 3]);
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 4.0, 641.0), [true, true, false]);
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 4.0, 557.0), [true, false, false]);
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 4.0, 503.0), [false, false, false]);
        // A bar narrower than the fixed parts shows none.
        assert_eq!(fit_extras(400.0, [100.0, 50.0, 80.0], 4.0, 10.0), [false, false, false]);
    }

    #[test]
    fn time_reads_and_parses_in_every_display() {
        assert_eq!(format_time(24.0, TimeDisplay::Frames, 24.0), "24 F");
        assert_eq!(format_time(3.5, TimeDisplay::Frames, 24.0), "3.50 F");
        assert_eq!(format_time(24.0, TimeDisplay::Seconds, 24.0), "1.00 s");
        assert_eq!(format_time(36.0, TimeDisplay::Timecode, 24.0), "00:00:01:12");
        assert_eq!(format_time(f64::NAN, TimeDisplay::Frames, f64::NAN), "0 F");
        // Each display's text reads back, whatever the field shows.
        for d in TimeDisplay::ALL {
            assert_eq!(parse_time("00:00:01:12", d, 24.0, 0.0), Some(36.0));
            assert_eq!(parse_time("1.5s", d, 24.0, 0.0), Some(36.0));
            assert_eq!(parse_time("36 F", d, 24.0, 0.0), Some(36.0));
            assert_eq!(parse_time(&format_time(48.0, d, 24.0), d, 24.0, 0.0), Some(48.0), "{d:?}");
        }
        // A bare number is read in the field's display.
        assert_eq!(parse_time("2", TimeDisplay::Frames, 24.0, 0.0), Some(2.0));
        assert_eq!(parse_time("2", TimeDisplay::Seconds, 24.0, 0.0), Some(48.0));
        assert_eq!(parse_time("100", TimeDisplay::Timecode, 24.0, 0.0), Some(24.0), "bare digits are HHMMSSFF");
        // Nonsense and huge input give nothing or stay in range.
        for bad in ["", "abc", "1:x", "nan", "infs", &"9".repeat(80)] {
            assert_eq!(parse_time(bad, TimeDisplay::Frames, 24.0, 0.0), None, "{bad:?}");
        }
        assert_eq!(parse_time("1e300", TimeDisplay::Frames, 24.0, 0.0), Some(MAX_FRAME));
        assert_eq!(speed_text(0.25), "¼×");
        assert_eq!(speed_text(2.0), "2×");
    }

    #[test]
    fn saved_hidden_buttons_are_cleaned() {
        let p = TransportPrefs { hidden: vec!["anim.next_key".into(), "nonsense".into(), "anim.next_key".into(), "anim.loop".into()], ..Default::default() }
            .cleaned();
        assert_eq!(p.hidden, vec!["anim.next_key".to_string(), "anim.loop".to_string()]);
        assert!(!p.shows(Button::NextKey));
        assert!(p.shows(Button::PlayPause));
        let mut p = p;
        p.set_shown(Button::NextKey, true);
        assert!(p.shows(Button::NextKey));
    }
}
