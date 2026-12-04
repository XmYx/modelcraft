//! The Clips view of the Animation panel: motion clips and the strips that place them on the
//! timeline.
//!
//! Make Clip from Selection (palette, Animate menu, the view's button) lifts the selected
//! objects' keys into a clip and puts a strip of it where they were. Each strip is a bar on the
//! panel's time axis, dragged sideways to move it, and a row of numbers: start, speed, cycles,
//! weight, blend in and blend out, a mute switch and Remove. Every change is one `anim` command.

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, vec2};
use modelcraft_engine::{AnimCommand, Command};

use crate::app::ModelApp;
use crate::panels::set_name;
use crate::theme;

/// Height of one strip bar.
const BAR_H: f32 = 18.0;
/// Most strips drawn (the rest stay reachable through the command).
const MAX_ROWS: usize = 200;

/// The Clips view's own state: the name for the next clip, the clip "Add Strip" places, and a
/// strip being dragged (its index and where it started).
#[derive(Default)]
pub struct State {
    pub name: String,
    pub chosen: Option<u32>,
    pub drag: Option<(usize, f64)>,
}

/// Place the chosen clip again as a strip at the current frame.
pub fn add_strip(app: &mut ModelApp) {
    match app.clips.chosen {
        Some(clip) => {
            app.run(Command::Anim(AnimCommand::AddStrip { clip, start: None, speed: None, cycles: None }));
        }
        None => app.status = tl!("Make a clip first"),
    }
}

/// Remove the chosen clip and its strips.
pub fn remove_clip(app: &mut ModelApp) {
    match app.clips.chosen {
        Some(clip) => {
            app.run(Command::Anim(AnimCommand::RemoveClip { clip }));
        }
        None => app.status = tl!("There is no clip to remove"),
    }
}

/// Make a clip of the selected objects' keys under the typed name, or "Clip N".
pub fn make_clip(app: &mut ModelApp) {
    let ids: Vec<_> = app.selection.iter().copied().filter(|id| app.doc.scene.anim.is_animated(*id)).collect();
    if ids.is_empty() {
        app.status = tl!("Select objects with keys to make a clip of them");
        return;
    }
    let typed = app.clips.name.trim().to_string();
    let name = if typed.is_empty() {
        (1..=modelcraft_engine::scene::clips::MAX_CLIPS + 1)
            .map(|i| crate::tlf!("Clip {number}", number = i))
            .find(|n| !app.doc.scene.anim.clips.clips.iter().any(|c| &c.name == n))
            .unwrap_or_default()
    } else {
        typed
    };
    if app.run(Command::Anim(AnimCommand::MakeClip { name: name.clone(), ids, start: None, end: None, keep_keys: false })) {
        app.clips.name.clear();
        app.clips.chosen = app.doc.scene.anim.clips.clips.last().map(|c| c.id);
        app.status = crate::tlf!("Clip {name} made; its strip plays where the keys were", name = name);
    }
}

/// A number field that commits once: returns the new value when a drag ends or a value is typed.
fn number(ui: &mut egui::Ui, name: String, current: f64, speed: f64, range: (f64, f64)) -> Option<f64> {
    let id = ui.scope_id().with(("clip-number", &name));
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(current);
    let r = ui.add(egui::DragValue::new(&mut v).speed(speed).range(range.0..=range.1).max_decimals(3));
    set_name(ui, &r, name);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(id));
    ((r.drag_stopped() || r.changed()) && (v - current).abs() > 1e-9).then_some(v)
}

#[derive(Default)]
struct StripEdit {
    start: Option<f64>,
    speed: Option<f64>,
    cycles: Option<f64>,
    weight: Option<f64>,
    blend_in: Option<f64>,
    blend_out: Option<f64>,
    mute: Option<bool>,
}

fn set_strip(app: &mut ModelApp, index: usize, f: impl FnOnce(&mut StripEdit)) {
    let mut e = StripEdit::default();
    f(&mut e);
    app.run(Command::Anim(AnimCommand::SetStrip {
        index,
        start: e.start,
        speed: e.speed,
        cycles: e.cycles,
        weight: e.weight,
        blend_in: e.blend_in,
        blend_out: e.blend_out,
        mute: e.mute,
    }));
}

/// The Clips view; `x0..x1` is the panel's time axis showing frames `t0..t1`.
pub fn view(app: &mut ModelApp, ui: &mut egui::Ui, x0: f32, x1: f32, t0: f64, t1: f64) {
    let px = ((x1 - x0) as f64 / (t1 - t0).max(1e-6)).max(1e-6);
    let x_of = |t: f64| x0 + ((t - t0) * px) as f32;
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.clips.name).hint_text(tl!("Clip name")).desired_width(130.0));
        set_name(ui, &r, tl!("Clip name"));
        let clips: Vec<(u32, String)> = app.doc.scene.anim.clips.clips.iter().map(|c| (c.id, c.name.clone())).collect();
        if app.clips.chosen.is_none_or(|c| !clips.iter().any(|(id, _)| *id == c)) {
            app.clips.chosen = clips.first().map(|(id, _)| *id);
        }
        if let Some(chosen) = app.clips.chosen {
            let label = ui.label(tl!("Clip"));
            let shown = clips.iter().find(|(id, _)| *id == chosen).map(|(_, n)| n.clone()).unwrap_or_default();
            let mut pick = chosen;
            egui::ComboBox::from_id_salt("clip-pick")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (id, n) in &clips {
                        ui.selectable_value(&mut pick, *id, n.clone());
                    }
                })
                .response
                .labelled_by(label.id);
            app.clips.chosen = Some(pick);
        }
    });
    let strips: Vec<_> = app.doc.scene.anim.clips.strips.iter().take(MAX_ROWS).cloned().collect();
    if strips.is_empty() {
        ui.label(RichText::new(tl!("No strips. Select animated objects and make a clip; place clips again with Add Strip.")).color(theme::text_dim()));
        return;
    }
    egui::ScrollArea::vertical().id_salt("clip-strips").show(ui, |ui| {
        for (i, s) in strips.iter().enumerate() {
            let Some(clip) = app.doc.scene.anim.clips.clip(s.clip).cloned() else { continue };
            let name = crate::tlf!("{clip} strip {number}", clip = clip.name, number = i + 1);
            // The bar on the time axis: dragged sideways, it moves the strip's start (whole frames).
            let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H + 4.0), Sense::drag());
            if resp.drag_started() {
                app.clips.drag = Some((i, s.start));
            }
            let moved = app.clips.drag.filter(|(d, _)| *d == i).map(|(_, from)| (from + resp.total_drag_delta().map_or(0.0, |d| d.x as f64) / px).round());
            let start = moved.unwrap_or(s.start);
            let end = s.end(clip.length()) - s.start + start;
            let left = x_of(start).max(row.left());
            let bar = Rect::from_min_max(Pos2::new(left, row.top() + 2.0), Pos2::new(x_of(end).min(row.right()).max(left + 2.0), row.bottom() - 2.0));
            let fill = if s.mute { theme::text_dim().gamma_multiply(0.3) } else { theme::accent().gamma_multiply(0.45) };
            let painter = ui.painter_at(row);
            painter.rect_filled(bar, 3.0, fill);
            painter.rect_stroke(bar, 3.0, Stroke::new(1.0, theme::accent()), StrokeKind::Inside);
            painter.text(bar.left_center() + vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, &clip.name, egui::FontId::proportional(11.0), Color32::WHITE);
            let bar_name = crate::tlf!("{name} on the timeline", name = name);
            ui.ctx().accesskit_node_builder(resp.id, |n| n.set_label(bar_name));
            if resp.drag_stopped() {
                app.clips.drag = None;
                if let Some(to) = moved.filter(|to| (to - s.start).abs() > 1e-9) {
                    set_strip(app, i, |e| e.start = Some(to));
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(name.clone()).strong());
                let fields: [(String, f64, f64, (f64, f64), u8); 6] = [
                    (crate::tlf!("{name} start", name = name), s.start, 1.0, (-1e7, 1e7), 0),
                    (crate::tlf!("{name} speed", name = name), s.speed, 0.01, (0.01, 100.0), 1),
                    (crate::tlf!("{name} cycles", name = name), s.cycles, 0.05, (0.0, 1000.0), 2),
                    (crate::tlf!("{name} weight", name = name), s.weight, 0.01, (0.0, 1.0), 3),
                    (crate::tlf!("{name} blend in", name = name), s.blend_in, 0.5, (0.0, 1e6), 4),
                    (crate::tlf!("{name} blend out", name = name), s.blend_out, 0.5, (0.0, 1e6), 5),
                ];
                for (label, value, speed, range, which) in fields {
                    ui.label(label.clone());
                    if let Some(v) = number(ui, label, value, speed, range) {
                        set_strip(app, i, |e| match which {
                            0 => e.start = Some(v),
                            1 => e.speed = Some(v),
                            2 => e.cycles = Some(v),
                            3 => e.weight = Some(v),
                            4 => e.blend_in = Some(v),
                            _ => e.blend_out = Some(v),
                        });
                    }
                }
                let mut mute = s.mute;
                if ui.checkbox(&mut mute, crate::tlf!("Mute {name}", name = name)).changed() {
                    set_strip(app, i, |e| e.mute = Some(mute));
                }
                if ui.button(crate::tlf!("Remove {name}", name = name)).clicked() {
                    app.run(Command::Anim(AnimCommand::RemoveStrip { index: i }));
                }
            });
            ui.separator();
        }
    });
}
