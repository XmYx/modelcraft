//! The Capture Preview window: record the active view frame by frame, as numbered PNG files or an
//! H.264 MP4 movie (a quick preview of the animation, not a render).
//!
//! A capture steps the scene through the chosen frames. After each frame has been drawn (a
//! couple of window frames to let the viewport settle) it asks for a screenshot of the window,
//! cuts the active view out of it below the view's header, and writes it ([`crate::capture`]).
//! The status bar counts the frames; Esc or Stop ends the capture early (a half-written movie is
//! removed). The scene goes back to the frame it was on, and nothing is added to the undo history.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::{ColorImage, Key, Rect, RichText};

use crate::app::ModelApp;
use crate::capture::{MAX_FRAMES, Sink, crop};
use crate::panels::set_name;
use crate::theme;

/// Window frames drawn after a scene frame changes before its screenshot is taken.
const SETTLE: u8 = 2;

type Slot = Arc<Mutex<Option<Arc<ColorImage>>>>;

pub struct Job {
    sink: Sink,
    /// The frame being captured, the first and the last.
    frame: i64,
    first: i64,
    end: i64,
    settle: u8,
    waiting: bool,
    slot: Slot,
    /// The frame the scene was on.
    restore: f64,
    captured: usize,
}

pub struct State {
    pub open: bool,
    pub start: f64,
    pub end: f64,
    /// Where the active view was drawn last (points), below its header.
    pub view_rect: Option<Rect>,
    pub job: Option<Job>,
    pub focus_pending: bool,
    pub had_focus: bool,
    /// Pictures are handed in with [`deliver`] instead of asked of the integration (tests: a
    /// test harness with a GPU would otherwise answer screenshots by itself, and one without
    /// never would).
    pub hand_in: bool,
}

impl Default for State {
    fn default() -> Self {
        State { open: false, start: 0.0, end: 0.0, view_rect: None, job: None, focus_pending: false, had_focus: false, hand_in: false }
    }
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// The viewport tells where the active view is (called while it is drawn).
pub fn note_view(app: &mut ModelApp, rect: Rect) {
    let below_header = Rect::from_min_max(rect.min + egui::vec2(0.0, crate::view_header::HEADER_H), rect.max);
    app.capture.view_rect = Some(below_header);
}

pub fn toggle(app: &mut ModelApp) {
    let c = &mut app.capture;
    c.open = !c.open;
    if c.open {
        let time = app.doc.scene.anim.time;
        (c.start, c.end) = (time.start, time.end);
        c.focus_pending = true;
    }
    app.status = if c.open { tl!("Capture Preview shown") } else { tl!("Capture Preview hidden") };
}

/// Start capturing frames `start..=end` of the active view into `path` (`.mp4`: a movie; any
/// other name: numbered PNG files next to it).
pub fn start_to(app: &mut ModelApp, path: &Path) {
    if app.capture.busy() {
        app.status = tl!("A capture is running");
        return;
    }
    let (start, end) = (app.capture.start, app.capture.end);
    if !start.is_finite() || !end.is_finite() || end < start || start.abs() > 1e9 || end.abs() > 1e9 {
        app.status = tl!("The capture needs a first frame before the last");
        return;
    }
    let (first, last) = (start.round() as i64, end.round() as i64);
    let count = last.saturating_sub(first).saturating_add(1);
    if count <= 0 || count > MAX_FRAMES as i64 {
        app.status = crate::tlf!("A capture takes 1 to {max} frames", max = MAX_FRAMES);
        return;
    }
    app.anim.playback.stop();
    let restore = app.doc.scene.anim.frame;
    let sink = Sink::for_path(path, app.doc.scene.anim.time.fps);
    app.doc.set_frame(first as f64);
    app.capture.job =
        Some(Job { sink, frame: first, first, end: last, settle: SETTLE, waiting: false, slot: Arc::new(Mutex::new(None)), restore, captured: 0 });
    app.status = crate::tlf!("Capturing {count} frames to {file}", count = count, file = path.display().to_string());
}

/// End the capture; with `cancelled`, the message for the status bar.
fn end(app: &mut ModelApp, cancelled: Option<String>) {
    let Some(job) = app.capture.job.take() else { return };
    app.doc.set_frame(job.restore);
    let n = job.captured;
    app.status = match cancelled {
        Some(why) => {
            job.sink.abandon();
            why
        }
        None => match job.sink.finish(job.first) {
            Ok(p) => crate::tlf!("Captured {count} frames: {file}", count = n, file = p.display().to_string()),
            Err(e) => crate::tlf!("The capture failed: {error}", error = e),
        },
    };
}

/// Stop a running capture.
pub fn stop(app: &mut ModelApp) {
    let n = app.capture.job.as_ref().map_or(0, |j| j.captured);
    end(app, Some(crate::tlf!("Capture stopped after {count} frames", count = n)));
}

/// A screenshot of the window for the running capture: [`tick`] hands over what the
/// integration returns; tests hand pictures in directly.
pub fn deliver(app: &mut ModelApp, img: Arc<ColorImage>, pixels_per_point: f32) {
    let rect = app.capture.view_rect;
    let result: Result<bool, String> = {
        let Some(job) = &mut app.capture.job else { return };
        job.waiting = false;
        match rect.and_then(|r| crop(&img, r, pixels_per_point, job.sink.even())) {
            None => Err(tl!("The capture stopped: the view is not on the screen")),
            Some(picture) => match job.sink.add(job.frame, &picture) {
                Err(e) => Err(crate::tlf!("The capture failed: {error}", error = e)),
                Ok(()) => {
                    job.captured += 1;
                    if job.frame >= job.end {
                        Ok(true)
                    } else {
                        job.frame += 1;
                        job.settle = SETTLE;
                        Ok(false)
                    }
                }
            },
        }
    };
    match result {
        Err(message) => end(app, Some(message)),
        Ok(true) => end(app, None),
        Ok(false) => {
            let Some(job) = &app.capture.job else { return };
            let (frame, number, total) = (job.frame, job.captured + 1, job.end - job.first + 1);
            app.doc.set_frame(frame as f64);
            app.status = crate::tlf!("Capturing frame {number} of {total}", number = number, total = total);
        }
    }
}

/// Drive a running capture: called once per window frame.
pub fn tick(app: &mut ModelApp, ctx: &egui::Context) {
    let hand_in = app.capture.hand_in;
    let Some(job) = &mut app.capture.job else { return };
    if job.waiting {
        ctx.request_repaint();
        let img = job.slot.lock().ok().and_then(|mut s| s.take());
        if let Some(img) = img {
            deliver(app, img, ctx.pixels_per_point());
        }
        return;
    }
    if job.settle > 0 {
        job.settle -= 1;
        ctx.request_repaint();
        return;
    }
    if hand_in {
        // The picture is handed in by [`deliver`]; nothing to draw until then.
        return;
    }
    ctx.request_repaint();
    job.waiting = true;
    let slot = job.slot.clone();
    ctx.request_screenshot(move |img| {
        if let Ok(mut s) = slot.lock() {
            *s = Some(img);
        }
    });
}

pub fn escape(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    if app.capture.busy() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        stop(app);
        return true;
    }
    let c = &mut app.capture;
    if c.open && c.had_focus && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        c.open = false;
        c.had_focus = false;
        app.status = tl!("Capture Preview hidden");
        return true;
    }
    false
}

fn pick_file() -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter(tl!("MP4 movie"), &["mp4"]).add_filter(tl!("PNG pictures"), &["png"]).set_file_name("preview.mp4").save_file()
}

pub fn show(app: &mut ModelApp, ctx: &egui::Context) {
    if !app.capture.open {
        return;
    }
    let mut open = true;
    crate::window_places::place(
        &app.window_places,
        ctx,
        "capture-preview",
        egui::Window::new(tl!("Capture Preview")).id(egui::Id::unique("capture-preview")).open(&mut open).default_width(320.0).collapsible(false),
    )
    .show(ctx, |ui| {
        crate::window_places::seen(&mut app.window_places, ui.ctx(), "capture-preview", egui::Id::unique("capture-preview"));
        ui.label(
            RichText::new(tl!("Records the active view frame by frame: an MP4 movie, or numbered PNG pictures for any other file name."))
                .color(theme::text_dim())
                .small(),
        );
        let busy = app.capture.busy();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                ui.label(tl!("First frame"));
                let r = ui.add(egui::DragValue::new(&mut app.capture.start).speed(1.0).max_decimals(0));
                set_name(ui, &r, tl!("First frame"));
                if std::mem::take(&mut app.capture.focus_pending) {
                    r.request_focus();
                }
                ui.label(tl!("Last frame"));
                let r = ui.add(egui::DragValue::new(&mut app.capture.end).speed(1.0).max_decimals(0));
                set_name(ui, &r, tl!("Last frame"));
            });
            if ui.button(tl!("Use Playback Range")).clicked() {
                let time = app.doc.scene.anim.time;
                (app.capture.start, app.capture.end) = (time.start, time.end);
            }
        });
        ui.separator();
        if busy {
            let (n, total) = app.capture.job.as_ref().map_or((0, 0), |j| (j.captured, j.end - j.first + 1));
            ui.add(egui::ProgressBar::new(n as f32 / total.max(1) as f32).text(crate::tlf!("{count} of {total} frames", count = n, total = total)));
            if ui.button(tl!("Stop Capture")).clicked() {
                stop(app);
            }
        } else if ui.button(tl!("Capture to File…")).clicked()
            && let Some(path) = pick_file()
        {
            start_to(app, &path);
        }
        let layer = ui.layer_id();
        app.capture.had_focus = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)).is_some_and(|r| r.layer_id == layer);
    });
    if !open {
        app.capture.open = false;
        app.capture.had_focus = false;
    }
}
