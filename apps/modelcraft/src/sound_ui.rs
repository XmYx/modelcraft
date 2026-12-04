//! The soundtrack in the app: the linked file is decoded (craft-audio) on a worker thread, its
//! waveform is drawn under the Animation panel's ruler, and it plays (cpal) in step with playback;
//! stepping or scrubbing frames while stopped plays that frame's sound, so lip sync can be found
//! frame by frame.
//!
//! The scene keeps only the link, start frame, gain and mute (`anim set_sound`). A file that is
//! missing, too long or unreadable is reported in the panel and nothing plays.

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use egui::{Pos2, Rect, RichText, Sense, Stroke};
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::theme;

/// Largest sound file read.
pub const MAX_FILE_BYTES: u64 = 512 << 20;
/// Most samples kept after mixing to one channel (about 17 minutes at 48 kHz).
pub const MAX_SAMPLES: usize = 50_000_000;
/// Most waveform columns kept (one per scene frame).
pub const MAX_PEAKS: usize = 1_000_000;
/// How far playback may drift from the scene frame before it is moved back, in seconds.
const DRIFT: f64 = 0.08;

/// A decoded sound, mixed to one channel.
pub struct Decoded {
    pub rate: u32,
    pub mono: Vec<f32>,
}

impl Decoded {
    #[cfg(test)]
    pub fn seconds(&self) -> f64 {
        if self.rate == 0 { 0.0 } else { self.mono.len() as f64 / f64::from(self.rate) }
    }
}

/// Read and decode a sound file, mixed down to one channel.
pub fn decode_file(path: &std::path::Path) -> Result<Decoded, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE_BYTES {
        return Err(format!("the file is larger than {} MiB", MAX_FILE_BYTES >> 20));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    decode_bytes(&bytes, path.extension().and_then(|e| e.to_str()))
}

pub fn decode_bytes(bytes: &[u8], ext: Option<&str>) -> Result<Decoded, String> {
    let mut opts = craft_audio::DecodeOptions::default();
    opts.max_samples = (MAX_SAMPLES as u64).saturating_mul(2);
    let (_, buf) = craft_audio::decode_with(bytes, ext, &opts).map_err(|e| e.to_string())?;
    let n = buf.channels.iter().map(Vec::len).max().unwrap_or(0);
    if buf.sample_rate == 0 || n == 0 {
        return Err("the file has no sound".into());
    }
    if n > MAX_SAMPLES {
        return Err(format!("the sound has more than {MAX_SAMPLES} samples"));
    }
    let k = buf.channels.len() as f32;
    let mut mono = vec![0.0f32; n];
    for ch in &buf.channels {
        for (m, s) in mono.iter_mut().zip(ch) {
            *m += if s.is_finite() { *s / k } else { 0.0 };
        }
    }
    Ok(Decoded { rate: buf.sample_rate, mono })
}

/// The lowest and highest sample of each scene frame of `sound` at `fps`, from its first sample:
/// one column per frame, at most [`MAX_PEAKS`].
pub fn peaks(sound: &Decoded, fps: f64) -> Vec<[f32; 2]> {
    if !fps.is_finite() || fps <= 0.0 || sound.rate == 0 {
        return Vec::new();
    }
    let per = f64::from(sound.rate) / fps;
    let count = ((sound.mono.len() as f64 / per).ceil() as usize).min(MAX_PEAKS);
    (0..count)
        .map(|i| {
            let a = (i as f64 * per) as usize;
            let b = (((i + 1) as f64 * per) as usize).min(sound.mono.len());
            let s = sound.mono.get(a..b).unwrap_or(&[]);
            let lo = s.iter().copied().fold(0.0f32, f32::min);
            let hi = s.iter().copied().fold(0.0f32, f32::max);
            [lo.clamp(-1.0, 1.0), hi.clamp(-1.0, 1.0)]
        })
        .collect()
}

/// What the output stream reads.
#[derive(Default)]
pub struct Play {
    pub sound: Option<Arc<Decoded>>,
    /// Position in the sound, seconds.
    pub pos: f64,
    pub playing: bool,
    /// Stop when `pos` reaches this (a stepped frame).
    pub stop_at: Option<f64>,
    pub gain: f32,
}

impl Play {
    /// Fill `out` (interleaved, `channels` per frame, at `rate`) from the sound and advance.
    pub fn fill(&mut self, out: &mut [f32], channels: usize, rate: u32) {
        let sound = self.sound.clone().filter(|_| self.playing && rate > 0 && channels > 0);
        let Some(sound) = sound else {
            out.iter_mut().for_each(|s| *s = 0.0);
            return;
        };
        let step = 1.0 / f64::from(rate);
        for frame in out.chunks_mut(channels.max(1)) {
            if self.stop_at.is_some_and(|end| self.pos >= end) {
                self.playing = false;
                self.stop_at = None;
            }
            let i = self.pos * f64::from(sound.rate);
            let v = if self.playing && i >= 0.0 { sound.mono.get(i as usize).copied().unwrap_or(0.0) * self.gain } else { 0.0 };
            frame.iter_mut().for_each(|s| *s = v.clamp(-1.0, 1.0));
            if self.playing {
                self.pos += step;
            }
        }
    }
}

type Loaded = (String, Result<Arc<Decoded>, String>);

#[derive(Default)]
pub struct SoundUi {
    /// The path the decoded sound (or the error) belongs to.
    loaded: Option<String>,
    pub decoded: Option<Arc<Decoded>>,
    pub error: Option<String>,
    pending: Option<(String, Receiver<Loaded>)>,
    /// Waveform columns for a frame rate.
    peaks: Option<(u64, Arc<Vec<[f32; 2]>>)>,
    pub play: Arc<Mutex<Play>>,
    stream: Option<cpal::Stream>,
    pub stream_error: Option<String>,
    /// Never open an output device (tests).
    pub silent: bool,
    /// The frame the scene was on at the last tick, to play a stepped frame.
    last_frame: Option<f64>,
}

impl SoundUi {
    /// The waveform for `fps`, computed once per sound and rate.
    pub fn peaks(&mut self, fps: f64) -> Option<Arc<Vec<[f32; 2]>>> {
        let d = self.decoded.clone()?;
        let key = fps.to_bits();
        if self.peaks.as_ref().is_none_or(|(k, _)| *k != key) {
            self.peaks = Some((key, Arc::new(peaks(&d, fps))));
        }
        self.peaks.as_ref().map(|(_, p)| p.clone())
    }
}

/// Start decoding `path` on a worker thread unless it is already loaded or loading.
fn load(s: &mut SoundUi, path: &str) {
    if s.loaded.as_deref() == Some(path) || s.pending.as_ref().is_some_and(|(p, _)| p == path) {
        return;
    }
    let (tx, rx) = channel();
    let owned = path.to_string();
    let spawned = std::thread::Builder::new().name("sound-decode".into()).spawn(move || {
        let r = decode_file(std::path::Path::new(&owned)).map(Arc::new);
        let _ = tx.send((owned, r));
    });
    match spawned {
        Ok(_) => s.pending = Some((path.to_string(), rx)),
        Err(e) => take(s, (path.to_string(), Err(e.to_string()))),
    }
}

/// Wait for a decode in progress (tests).
#[cfg(test)]
pub fn finish_loading(app: &mut ModelApp) {
    if let Some((_, rx)) = app.sound.pending.take()
        && let Ok(loaded) = rx.recv()
    {
        take(&mut app.sound, loaded);
    }
}

fn take(s: &mut SoundUi, (path, r): Loaded) {
    s.loaded = Some(path);
    s.peaks = None;
    match r {
        Ok(d) => {
            s.decoded = Some(d);
            s.error = None;
        }
        Err(e) => {
            s.decoded = None;
            s.error = Some(e);
        }
    }
    if let Ok(mut p) = s.play.lock() {
        p.sound = s.decoded.clone();
    }
}

fn open_stream(play: Arc<Mutex<Play>>) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device().ok_or_else(|| tl!("no sound output device"))?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = usize::from(supported.channels()).max(1);
    let rate = supported.sample_rate().max(1);
    let config: cpal::StreamConfig = supported.into();
    let error = |e: cpal::Error| log::warn!("sound output: {e}");
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |out: &mut [f32], _| match play.lock() {
                Ok(mut p) => p.fill(out, channels, rate),
                Err(_) => out.iter_mut().for_each(|s| *s = 0.0),
            },
            error,
            None,
        ),
        cpal::SampleFormat::I16 => {
            let mut buf: Vec<f32> = Vec::new();
            device.build_output_stream(
                config,
                move |out: &mut [i16], _| {
                    buf.resize(out.len(), 0.0);
                    match play.lock() {
                        Ok(mut p) => p.fill(&mut buf, channels, rate),
                        Err(_) => buf.iter_mut().for_each(|s| *s = 0.0),
                    }
                    for (o, s) in out.iter_mut().zip(&buf) {
                        *o = (s * f32::from(i16::MAX)) as i16;
                    }
                },
                error,
                None,
            )
        }
        other => return Err(format!("the sound output uses {other:?} samples")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn ensure_stream(s: &mut SoundUi) {
    if s.silent || s.stream.is_some() || s.stream_error.is_some() {
        return;
    }
    match open_stream(s.play.clone()) {
        Ok(st) => s.stream = Some(st),
        Err(e) => s.stream_error = Some(e),
    }
}

/// Keep the sound in step with the scene: load a newly linked file, play while the timeline
/// plays, and play one frame when the frame is stepped while stopped. Called every frame.
pub fn tick(app: &mut ModelApp) {
    let Some(track) = app.doc.scene.anim.sound.clone() else {
        if app.sound.loaded.is_some() || app.sound.pending.is_some() {
            app.sound.loaded = None;
            app.sound.pending = None;
            app.sound.decoded = None;
            app.sound.error = None;
            app.sound.peaks = None;
            if let Ok(mut p) = app.sound.play.lock() {
                *p = Play::default();
            }
        }
        return;
    };
    load(&mut app.sound, &track.path);
    if let Some((_, rx)) = &app.sound.pending
        && let Ok(loaded) = rx.try_recv()
    {
        app.sound.pending = None;
        take(&mut app.sound, loaded);
    }
    let (frame, fps) = (app.doc.scene.anim.frame, app.doc.scene.anim.time.fps);
    let at = if fps > 0.0 { (frame - track.start) / fps } else { 0.0 };
    let has = app.sound.decoded.is_some() && !track.mute;
    // Sound plays at normal speed forwards only; faster, slower or backwards playback is silent.
    let playing = app.anim.playback.playing && app.anim.playback.rate == 1.0 && has;
    let stepped = app.sound.last_frame.is_some_and(|f| f != frame) && !app.anim.playback.playing && has;
    app.sound.last_frame = Some(frame);
    if playing || stepped {
        ensure_stream(&mut app.sound);
    }
    if let Ok(mut p) = app.sound.play.lock() {
        p.gain = track.gain;
        if playing {
            if !p.playing || p.stop_at.is_some() || (p.pos - at).abs() > DRIFT {
                p.pos = at;
                p.stop_at = None;
            }
            p.playing = true;
        } else if stepped {
            p.pos = at;
            p.stop_at = Some(at + 1.0 / fps.max(1.0));
            p.playing = true;
        } else if p.stop_at.is_none() {
            p.playing = false;
        }
    }
}

/// Link a sound file to the timeline (at the start of the playback range when there was none).
pub fn link(app: &mut ModelApp, path: &std::path::Path) {
    let start = if app.doc.scene.anim.sound.is_some() { None } else { Some(app.doc.scene.anim.time.start) };
    let cmd = AnimCommand::SetSound { path: Some(path.to_string_lossy().into_owned()), start, gain: None, mute: None };
    if app.run(Command::Anim(cmd)) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        app.status = crate::tlf!("Sound linked: {file}", file = name);
    }
}

pub fn pick_and_link(app: &mut ModelApp) {
    let kinds = ["wav", "aif", "aiff", "mp3", "m4a", "aac", "opus", "ogg"];
    if let Some(path) = rfd::FileDialog::new().add_filter(tl!("Sound"), &kinds).pick_file() {
        link(app, &path);
    }
}

/// The waveform strip under the ruler, between `x0` and `x1` for frames `t0..t1`, with the
/// sound's name and state for the accessibility tree.
pub fn waveform(app: &mut ModelApp, ui: &mut egui::Ui, x0: f32, x1: f32, t0: f64, t1: f64) {
    let Some(track) = app.doc.scene.anim.sound.clone() else { return };
    let fps = app.doc.scene.anim.time.fps;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::hover());
    let state = if let Some(e) = &app.sound.error {
        crate::tlf!("cannot be played: {error}", error = e.clone())
    } else if app.sound.decoded.is_none() {
        tl!("loading")
    } else if track.mute {
        tl!("muted")
    } else {
        tl!("on")
    };
    let label = crate::tlf!("Sound {file} from frame {frame}, {state}", file = track.file_name(), frame = track.start, state = state);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    let p = ui.painter_at(rect);
    p.text(Pos2::new(rect.left() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, track.file_name(), egui::FontId::proportional(11.0), theme::text_dim());
    let strip = Rect::from_min_max(Pos2::new(x0, rect.top() + 2.0), Pos2::new(x1.max(x0 + 1.0), rect.bottom() - 2.0));
    p.rect_filled(strip, 2.0, theme::panel_deep());
    let Some(cols) = app.sound.peaks(fps) else {
        let note = app.sound.error.clone().unwrap_or_else(|| tl!("loading"));
        p.text(strip.center(), egui::Align2::CENTER_CENTER, note, egui::FontId::proportional(11.0), theme::text_dim());
        return;
    };
    let colour = if track.mute { theme::text_dim() } else { theme::accent() };
    let span = (t1 - t0).max(1e-6);
    let (mid, half) = (strip.center().y, strip.height() * 0.5);
    // One line per pixel column: the loudest frame under it.
    let width = (strip.width() as usize).clamp(1, 8192);
    for px in 0..width {
        let fa = t0 + span * px as f64 / width as f64 - track.start;
        let fb = t0 + span * (px + 1) as f64 / width as f64 - track.start;
        if fb < 0.0 {
            continue;
        }
        let (a, b) = (fa.max(0.0) as usize, (fb.ceil().max(0.0) as usize).min(cols.len()));
        if a >= cols.len() {
            break;
        }
        let (lo, hi) = cols.get(a..b.max(a + 1)).unwrap_or(&[]).iter().fold((0.0f32, 0.0f32), |(l, h), c| (l.min(c[0]), h.max(c[1])));
        let x = strip.left() + px as f32 + 0.5;
        p.line_segment([Pos2::new(x, mid - hi * half), Pos2::new(x, mid - lo * half)], Stroke::new(1.0, colour));
    }
}

/// The sound controls at the end of the Animation panel's transport row.
/// The speaker toggle on the Animation pane's toolbar: with a sound linked it mutes and unmutes
/// it (one undo step); without one it asks for a file.
pub fn toggle(app: &mut ModelApp) {
    match app.doc.scene.anim.sound.as_ref().map(|s| s.mute) {
        Some(mute) => {
            if app.run(Command::Anim(AnimCommand::SetSound { path: None, start: None, gain: None, mute: Some(!mute) })) {
                app.status = if mute { tl!("Sound on") } else { tl!("Sound muted") };
            }
        }
        None => pick_and_link(app),
    }
}

/// The sound's entries in the Animation pane's options menu: Add Sound…, or Mute, the start
/// frame, the gain and Remove.
pub fn menu_entries(app: &mut ModelApp, ui: &mut egui::Ui) {
    let Some(track) = app.doc.scene.anim.sound.clone() else {
        if ui.button(tl!("Add Sound…")).clicked() {
            pick_and_link(app);
            ui.close();
        }
        return;
    };
    let mut mute = track.mute;
    if ui.checkbox(&mut mute, tl!("Mute Sound")).changed() {
        app.run(Command::Anim(AnimCommand::SetSound { path: None, start: None, gain: None, mute: Some(mute) }));
    }
    ui.horizontal(|ui| {
        ui.label(tl!("Sound starts at frame"));
        let mut start = track.start;
        let r = ui.add(egui::DragValue::new(&mut start).speed(1.0).max_decimals(2));
        crate::panels::set_name(ui, &r, tl!("Sound starts at frame"));
        if (r.drag_stopped() || (r.changed() && !r.dragged())) && start != track.start {
            app.run(Command::Anim(AnimCommand::SetSound { path: None, start: Some(start), gain: None, mute: None }));
        }
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Sound gain"));
        let mut gain = track.gain;
        let r = ui.add(egui::DragValue::new(&mut gain).speed(0.01).range(0.0..=2.0).max_decimals(2));
        crate::panels::set_name(ui, &r, tl!("Sound gain"));
        if (r.drag_stopped() || (r.changed() && !r.dragged())) && gain != track.gain {
            app.run(Command::Anim(AnimCommand::SetSound { path: None, start: None, gain: Some(gain), mute: None }));
        }
    });
    if ui.button(tl!("Remove Sound")).clicked() {
        app.run(Command::Anim(AnimCommand::RemoveSound));
        ui.close();
    }
    if let Some(e) = &app.sound.stream_error {
        ui.label(RichText::new(crate::tlf!("No sound output: {error}", error = e.clone())).color(theme::text_dim()).small());
    }
}
