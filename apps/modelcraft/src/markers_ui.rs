//! Markers and the preview range on the time bar's slider, and the Edit Marker dialog.
//!
//! Each marker is a small flag over the slider in its display colour, and a node of its own in
//! the accessibility tree ("Marker Contact at 24 F, Green"). A flag can be dragged, or focused
//! and moved with the arrow keys (Shift for ten frames); Enter edits it and Delete removes it. The
//! preview range is a lighter band over the slider with a handle at each end that moves the same
//! ways. Every change is one scene command, so one undo step.

use egui::{Color32, Pos2, Rect, Sense, Stroke, pos2, vec2};
use modelcraft_engine::scene::markers::{COLORS, MAX_NAME, Marker};
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::panels::set_name;

/// Side of a marker flag and of a preview-range handle, in points.
const FLAG: f32 = 9.0;

/// The marker being edited in the Edit Marker dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerEdit {
    pub id: u32,
    pub name: String,
    pub color: u8,
    pub frame: f64,
    /// Put the keyboard in the name field when the dialog first shows.
    focus: bool,
}

/// The eight display colours, readable on the panel colour in both themes.
pub fn color(c: u8) -> Color32 {
    match c % COLORS {
        0 => Color32::from_rgb(0xE5, 0x4B, 0x4B),
        1 => Color32::from_rgb(0xF0, 0x8A, 0x24),
        2 => Color32::from_rgb(0xE8, 0xC0, 0x4A),
        3 => Color32::from_rgb(0x4C, 0xB8, 0x5A),
        4 => Color32::from_rgb(0x3E, 0xB8, 0xC8),
        5 => Color32::from_rgb(0x4A, 0x86, 0xE8),
        6 => Color32::from_rgb(0x9C, 0x6A, 0xE0),
        _ => Color32::from_rgb(0xE0, 0x6A, 0xB4),
    }
}

/// The name of display colour `c`, so a colour is never told by its look alone.
pub fn color_name(c: u8) -> String {
    match c % COLORS {
        0 => tl!("Red"),
        1 => tl!("Orange"),
        2 => tl!("Yellow"),
        3 => tl!("Green"),
        4 => tl!("Cyan"),
        5 => tl!("Blue"),
        6 => tl!("Purple"),
        _ => tl!("Pink"),
    }
}

/// How a marker reads to a screen reader and in its tooltip.
pub fn marker_name(m: &Marker) -> String {
    let frame = crate::transport::format_time(m.frame, crate::transport::TimeDisplay::Frames, 24.0);
    if m.name.is_empty() {
        crate::tlf!("Marker at {frame}, {color}", frame = frame, color = color_name(m.color))
    } else {
        crate::tlf!("Marker {name} at {frame}, {color}", name = m.name.clone(), frame = frame, color = color_name(m.color))
    }
}

/// Paint a marker flag with its top-left at `at`.
pub fn paint_flag(p: &egui::Painter, at: Pos2, c: u8, focused: bool) {
    let r = Rect::from_min_size(at, vec2(FLAG, FLAG));
    let points = vec![r.left_top(), r.right_top(), pos2(r.center().x, r.bottom())];
    p.add(egui::Shape::convex_polygon(points, color(c), Stroke::new(1.0, Color32::from_black_alpha(160))));
    if focused {
        p.rect_stroke(r.expand(2.0), 2.0, Stroke::new(2.0, crate::theme::accent()), egui::StrokeKind::Outside);
    }
}

/// What a focused handle was asked to do this pass.
struct Keys {
    step: f64,
    edit: bool,
    remove: bool,
}

fn keys(ui: &egui::Ui, r: &egui::Response) -> Keys {
    if !r.has_focus() {
        return Keys { step: 0.0, edit: false, remove: false };
    }
    ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
    ui.input_mut(|i| {
        let mut step = 0.0;
        for (m, s) in [(egui::Modifiers::NONE, 1.0), (egui::Modifiers::SHIFT, 10.0)] {
            if i.consume_key(m, egui::Key::ArrowLeft) {
                step -= s;
            }
            if i.consume_key(m, egui::Key::ArrowRight) {
                step += s;
            }
        }
        let edit = i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        let remove = i.consume_key(egui::Modifiers::NONE, egui::Key::Delete);
        Keys { step, edit, remove }
    })
}

/// A focusable, draggable handle at `rect` named `name`.
fn handle(ui: &mut egui::Ui, id: egui::Id, rect: Rect, name: String) -> egui::Response {
    let r = ui.interact(rect, id, Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone()));
    set_name(ui, &r, name.clone());
    r.on_hover_text(name)
}

/// The frame under `x` on a slider over `rect` from `start` to `end` (the slider's 6-point inset).
fn frame_at(rect: Rect, start: f64, end: f64, x: f32) -> f64 {
    let w = (rect.width() - 12.0).max(1.0);
    (start + f64::from((x - rect.left() - 6.0) / w) * (end - start)).round()
}

fn x_of(rect: Rect, start: f64, end: f64, t: f64) -> f32 {
    rect.left() + 6.0 + ((t - start) / (end - start).max(1e-9)) as f32 * (rect.width() - 12.0)
}

/// Where a handle was dropped or moved by keyboard this pass, if it moved.
fn moved_to(ui: &egui::Ui, r: &egui::Response, k: &Keys, rect: Rect, start: f64, end: f64, from: f64) -> Option<f64> {
    let to = if r.drag_stopped() {
        r.interact_pointer_pos().or(ui.input(|i| i.pointer.latest_pos())).map(|p| frame_at(rect, start, end, p.x))
    } else if k.step != 0.0 {
        Some(from + k.step)
    } else {
        None
    };
    to.filter(|f| f.is_finite() && *f != from)
}

/// Draw the preview band, its handles and the marker flags over the time bar's slider at `rect`,
/// which runs from `start` to `end`, and handle their keys and drags.
pub fn overlay(app: &mut ModelApp, ui: &mut egui::Ui, rect: Rect, start: f64, end: f64) {
    if let Some(p) = app.doc.scene.anim.preview {
        let (a, b) = (x_of(rect, start, end, p.start).max(rect.left()), x_of(rect, start, end, p.end).min(rect.right()));
        if b >= a {
            let band = Rect::from_min_max(pos2(a, rect.top() + 2.0), pos2(b, rect.bottom() - 2.0));
            ui.painter().rect_filled(band, 2.0, crate::theme::accent().gamma_multiply(0.22));
        }
        for (is_start, frame) in [(true, p.start), (false, p.end)] {
            let x = x_of(rect, start, end, frame).clamp(rect.left(), rect.right());
            let hr = Rect::from_center_size(pos2(x, rect.bottom() - FLAG / 2.0), vec2(FLAG, FLAG));
            let name = if is_start {
                crate::tlf!("Preview range start, frame {frame}", frame = frame_text(frame))
            } else {
                crate::tlf!("Preview range end, frame {frame}", frame = frame_text(frame))
            };
            let r = handle(ui, egui::Id::unique(("preview-handle", is_start)), hr, name);
            let k = keys(ui, &r);
            let color = if r.has_focus() { crate::theme::accent() } else { crate::theme::text() };
            ui.painter().rect_filled(hr.shrink(1.5), 1.0, color);
            if let Some(f) = moved_to(ui, &r, &k, rect, start, end, frame) {
                let cmd = if is_start {
                    AnimCommand::SetPreviewRange { start: Some(f), end: None }
                } else {
                    AnimCommand::SetPreviewRange { start: None, end: Some(f) }
                };
                app.run(Command::Anim(cmd));
            }
            if k.remove {
                crate::anim_ui::act(app, crate::anim_ui::AnimAction::ClearPreviewRange);
            }
        }
    }
    let markers: Vec<Marker> = app.doc.scene.anim.markers.all().iter().filter(|m| (start..=end).contains(&m.frame)).take(512).cloned().collect();
    for m in markers {
        let x = x_of(rect, start, end, m.frame);
        let fr = Rect::from_min_size(pos2(x - FLAG / 2.0, rect.top() - 1.0), vec2(FLAG, FLAG));
        let r = handle(ui, egui::Id::unique(("marker-flag", m.id)), fr, marker_name(&m));
        let k = keys(ui, &r);
        let drawn = if r.dragged() { r.interact_pointer_pos().map_or(fr.min, |p| pos2(p.x - FLAG / 2.0, fr.top())) } else { fr.min };
        paint_flag(ui.painter(), drawn, m.color, r.has_focus());
        if let Some(f) = moved_to(ui, &r, &k, rect, start, end, m.frame) {
            app.run(Command::Anim(AnimCommand::EditMarker { id: m.id, frame: Some(f), name: None, color: None }));
        }
        if r.double_clicked() || k.edit {
            open_editor(app, m.id);
        }
        if k.remove {
            app.run(Command::Anim(AnimCommand::RemoveMarker { id: m.id }));
            app.status = tl!("Marker removed");
        }
        if r.clicked() {
            app.doc.set_frame(m.frame);
        }
    }
}

fn frame_text(f: f64) -> String {
    if (f - f.round()).abs() < 1e-6 { format!("{}", f.round() as i64) } else { format!("{f:.2}") }
}

/// The marker on the current frame (within half a frame), if any.
pub fn at_playhead(app: &ModelApp) -> Option<Marker> {
    app.doc.scene.anim.markers.near(app.doc.scene.anim.frame, 0.5).cloned()
}

/// Open the Edit Marker dialog for marker `id`.
pub fn open_editor(app: &mut ModelApp, id: u32) {
    if let Some(m) = app.doc.scene.anim.markers.get(id) {
        app.time_bar.marker_edit = Some(MarkerEdit { id, name: m.name.clone(), color: m.color, frame: m.frame, focus: true });
    }
}

/// The Edit Marker dialog: name, colour and frame by keyboard; Enter in the name or Apply keeps
/// them as one undo step, Escape or Cancel leaves the marker as it was.
pub fn dialog(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut edit) = app.time_bar.marker_edit.take() else { return };
    let mut open = true;
    let (mut apply, mut cancel, mut remove) = (false, false, false);
    egui::Window::new(tl!("Edit Marker")).id(egui::Id::unique("edit-marker")).open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
        egui::Grid::new("edit-marker-grid").num_columns(2).show(ui, |ui| {
            ui.label(tl!("Name"));
            let r = ui.add(egui::TextEdit::singleline(&mut edit.name).char_limit(MAX_NAME).desired_width(220.0));
            set_name(ui, &r, tl!("Marker name"));
            if std::mem::take(&mut edit.focus) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                apply = true;
            }
            ui.end_row();
            ui.label(tl!("Colour"));
            // A radio button per colour, each named, so the choice reads without the colour.
            ui.horizontal_wrapped(|ui| {
                for c in 0..COLORS {
                    let r = ui.radio_value(&mut edit.color, c, color_name(c));
                    ui.painter().circle_filled(r.rect.left_center() + egui::vec2(6.0, 0.0), 3.0, color(c));
                }
            });
            ui.end_row();
            ui.label(tl!("Frame"));
            let r = ui.add(egui::DragValue::new(&mut edit.frame).speed(0.25).max_decimals(2));
            set_name(ui, &r, tl!("Marker frame"));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            apply |= ui.button(tl!("Apply")).clicked();
            cancel |= ui.button(tl!("Cancel")).clicked();
            remove |= ui.button(tl!("Remove Marker")).clicked();
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
    });
    if remove {
        app.run(Command::Anim(AnimCommand::RemoveMarker { id: edit.id }));
        return;
    }
    if apply {
        let frame = edit.frame.is_finite().then_some(edit.frame);
        if app.run(Command::Anim(AnimCommand::EditMarker { id: edit.id, frame, name: Some(edit.name.clone()), color: Some(edit.color) })) {
            app.status = tl!("Marker changed");
        }
        return;
    }
    if open && !cancel {
        app.time_bar.marker_edit = Some(edit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_has_its_own_name_and_look() {
        let names: std::collections::BTreeSet<String> = (0..COLORS).map(color_name).collect();
        assert_eq!(names.len(), COLORS as usize);
        let looks: std::collections::BTreeSet<[u8; 4]> = (0..COLORS).map(|c| color(c).to_array()).collect();
        assert_eq!(looks.len(), COLORS as usize);
    }

    #[test]
    fn slider_positions_and_frames_agree() {
        let rect = Rect::from_min_size(pos2(100.0, 0.0), vec2(212.0, 20.0));
        assert_eq!(x_of(rect, 0.0, 100.0, 50.0), 206.0);
        assert_eq!(frame_at(rect, 0.0, 100.0, 206.0), 50.0);
        assert_eq!(frame_at(rect, 0.0, 100.0, 106.0), 0.0);
    }
}
