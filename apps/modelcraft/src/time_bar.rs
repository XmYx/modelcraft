//! The time bar: a slim transport strip that stays under the viewport.
//!
//! The Animation panel holds the key sheet and the curve editor; the time bar is what remains
//! when it is closed: go to the start, the previous key, play, the next key and the end, a frame
//! slider with a tick for every key of the selection, the current frame, Auto-Key, Key Transform
//! and a button that opens the Animation panel. It is on by default (View ▸ Time Bar) and hides
//! itself while the Animation panel is open, whose own transport row says the same.

use egui::{Color32, Pos2, Sense, Stroke, vec2};
use modelcraft_engine::scene::ObjectId;

use crate::anim_ui::AnimAction;
use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Height of the strip in points.
pub const HEIGHT: f32 = 28.0;
/// At most this many key ticks are kept; more keys than pixels would only cost time.
pub const MAX_TICKS: usize = 2048;

/// The bar's switch and its cached key times.
#[derive(Default)]
pub struct TimeBar {
    /// Hidden from View ▸ Time Bar.
    pub hidden: bool,
    /// Key times of the selection, kept while the document and the selection do not change.
    cache: Option<KeyCache>,
    /// How many times the key times were collected (tests check the cache holds).
    pub collected: u64,
}

struct KeyCache {
    revision: u64,
    selection: Vec<ObjectId>,
    times: Vec<f64>,
}

/// Whether the bar shows in the current frame.
pub fn visible(app: &ModelApp) -> bool {
    !app.time_bar.hidden && !app.anim.open
}

/// Key times of the selected objects (all objects when nothing is selected), at most
/// [`MAX_TICKS`], recomputed only when the document or the selection changed.
pub fn key_times(app: &mut ModelApp) -> &[f64] {
    let revision = app.doc.revision;
    let fresh = app.time_bar.cache.as_ref().is_some_and(|c| c.revision == revision && c.selection == app.selection);
    if !fresh {
        let mut times = app.doc.scene.anim.key_times(&app.selection);
        times.truncate(MAX_TICKS);
        app.time_bar.collected += 1;
        app.time_bar.cache = Some(KeyCache { revision, selection: app.selection.clone(), times });
    }
    app.time_bar.cache.as_ref().map(|c| c.times.as_slice()).unwrap_or(&[])
}

#[derive(Clone, Copy)]
enum Glyph {
    First,
    PrevKey,
    Play,
    Pause,
    NextKey,
    Last,
}

/// A small button with a drawn transport glyph; its accessible name is the action's label.
fn glyph_button(ui: &mut egui::Ui, glyph: Glyph, name: String, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 20.0), Sense::click());
    let resp = resp.on_hover_text(name.clone());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
    set_name(ui, &resp, name);
    let visuals = ui.style().interact_selectable(&resp, on);
    ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, 3.0, Stroke::new(2.0, theme::accent()), egui::StrokeKind::Inside);
    }
    let c = visuals.fg_stroke.color;
    let m = rect.center();
    let p = ui.painter();
    let tri = |left: bool, x: f32| {
        let (a, b) = if left { (x + 3.5, x - 3.5) } else { (x - 3.5, x + 3.5) };
        p.add(egui::Shape::convex_polygon(vec![Pos2::new(a, m.y - 5.0), Pos2::new(b, m.y), Pos2::new(a, m.y + 5.0)], c, Stroke::NONE));
    };
    let bar = |x: f32| {
        p.line_segment([Pos2::new(x, m.y - 5.0), Pos2::new(x, m.y + 5.0)], Stroke::new(2.0, c));
    };
    match glyph {
        Glyph::First => {
            bar(m.x - 5.0);
            tri(true, m.x + 1.0);
        }
        Glyph::Last => {
            tri(false, m.x - 1.0);
            bar(m.x + 5.0);
        }
        Glyph::PrevKey => {
            tri(true, m.x - 3.0);
            tri(true, m.x + 3.0);
        }
        Glyph::NextKey => {
            tri(false, m.x - 3.0);
            tri(false, m.x + 3.0);
        }
        Glyph::Play => tri(false, m.x),
        Glyph::Pause => {
            bar(m.x - 3.0);
            bar(m.x + 3.0);
        }
    }
    resp
}

/// Draw the bar at the bottom of `ui` (the viewport pane), if it is shown.
pub fn show(app: &mut ModelApp, ui: &mut egui::Ui) {
    if !visible(app) {
        return;
    }
    egui::Panel::bottom("time-bar")
        .exact_size(HEIGHT)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(theme::panel()).inner_margin(egui::Margin::symmetric(6, 3)))
        .show(ui, |ui| {
            crate::radial::note_zone(ui.ctx(), crate::radial::Zone::Timeline, ui.max_rect());
            bar(app, ui)
        });
}

fn bar(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        for (g, a) in [(Glyph::First, AnimAction::FirstFrame), (Glyph::PrevKey, AnimAction::PrevKey)] {
            if glyph_button(ui, g, a.label(), false).clicked() {
                crate::anim_ui::act(app, a);
            }
        }
        let playing = app.anim.playback.playing;
        let (g, name) = if playing { (Glyph::Pause, tl!("Pause")) } else { (Glyph::Play, tl!("Play")) };
        if glyph_button(ui, g, name, playing).clicked() {
            crate::anim_ui::act(app, AnimAction::PlayPause);
        }
        for (g, a) in [(Glyph::NextKey, AnimAction::NextKey), (Glyph::Last, AnimAction::LastFrame)] {
            if glyph_button(ui, g, a.label(), false).clicked() {
                crate::anim_ui::act(app, a);
            }
        }
        ui.separator();
        frame_field(app, ui);
        // The right-hand controls are laid out first so the slider takes what is left.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let open = AnimAction::TogglePanel;
            if ui.button(open.label()).on_hover_text(tl!("Open the key sheet and the curve editor under the view")).clicked() {
                crate::anim_ui::act(app, open);
            }
            if ui.button(tl!("Key Transform")).clicked() {
                crate::anim_ui::act(app, AnimAction::KeyTransform);
            }
            let auto = app.doc.scene.anim.auto_key;
            if ui
                .add(egui::Button::selectable(auto, tl!("Auto-Key")))
                .on_hover_text(tl!("Edits to transforms and animated values set keys at the current frame"))
                .clicked()
            {
                crate::anim_ui::act(app, AnimAction::AutoKey);
            }
            ui.separator();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| slider(app, ui));
        });
    });
}

fn frame_field(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut f = app.doc.scene.anim.frame;
    let r = ui.add(egui::DragValue::new(&mut f).speed(0.25).max_decimals(2).suffix(" F"));
    set_name(ui, &r, tl!("Current frame"));
    if r.changed() && f.is_finite() {
        app.doc.set_frame(f);
    }
    crate::context_menu::attach(ui, &r, |ui| menu(app, ui));
}

/// The time bar's context menu (on the frame field and the slider): playback, keys at this
/// frame, and the panel.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    use crate::actions::Action;
    let a = |x: AnimAction| Action::Anim(x);
    crate::context_menu::entries(
        app,
        ui,
        [a(AnimAction::PlayPause), a(AnimAction::FirstFrame), a(AnimAction::PrevKey), a(AnimAction::NextKey), a(AnimAction::LastFrame)],
    );
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::KeyTransform), a(AnimAction::AutoKey), a(AnimAction::PasteKeys)]);
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::CachedPlayback), a(AnimAction::CameraSequencer)]);
    ui.separator();
    crate::context_menu::entries(app, ui, [a(AnimAction::TogglePanel), Action::TimeBar]);
}

fn slider(app: &mut ModelApp, ui: &mut egui::Ui) {
    let time = app.doc.scene.anim.time;
    let (start, end) = (time.start, time.end.max(time.start + 1.0));
    let mut f = app.doc.scene.anim.frame;
    ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(60.0);
    let r = ui.add(egui::Slider::new(&mut f, start..=end).step_by(1.0).show_value(false));
    set_name(ui, &r, tl!("Frame slider"));
    // The slider snaps to whole frames, which would also "change" an in-between frame while the
    // timeline plays smoothly; only a drag, a click or a key on the slider moves the frame.
    let pressed = r.has_focus() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })));
    if r.changed() && (r.dragged() || r.clicked() || pressed) && f.is_finite() {
        app.doc.set_frame(f);
    }
    crate::context_menu::attach(ui, &r, |ui| menu(app, ui));
    // Key ticks over the slider's track.
    let rect = r.rect;
    let span = (end - start).max(1e-9);
    let ticks: Vec<f32> =
        key_times(app).iter().filter(|t| (start..=end).contains(*t)).map(|t| rect.left() + 6.0 + ((t - start) / span) as f32 * (rect.width() - 12.0)).collect();
    let p = ui.painter();
    for x in ticks {
        p.line_segment([Pos2::new(x, rect.top() + 1.0), Pos2::new(x, rect.top() + 6.0)], Stroke::new(2.0, KEY_TICK));
    }
}

/// Key ticks: a warm yellow, like the key sheet's diamonds, readable on the panel colour.
const KEY_TICK: Color32 = Color32::from_rgb(0xE8, 0xC0, 0x4A);
