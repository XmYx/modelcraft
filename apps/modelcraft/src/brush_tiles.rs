//! The Brushes panel's brush tiles: a small picture over the brush's name, three to a row.
//!
//! Every picture is one idea, drawn in code (no picture files): a cross-section of the surface,
//! the line before the stroke dashed and the line after it solid (Draw raises a bump, Flatten
//! levels one, Pinch pulls a peak, Crease cuts a groove, Grab drags a lump sideways, Smooth evens
//! a jagged line, Mask shades one side, and so on). Original drawings.
//!
//! A tile is a toggle button: its name is the brush's name, its state whether it is the current
//! brush, Enter or Space picks it, and its context menu (the Menu key or Shift+F10) puts it on the
//! Quick Bar.

use egui::{Color32, Painter, Pos2, Rect, Sense, Stroke, vec2};
use modelcraft_engine::sculpt::BrushKind;

use crate::actions::Action;
use crate::app::ModelApp;
use crate::sculpt_groups_ui::{RegionTool, SculptAction};

/// What a tile shows: a brush, or one of the tools that add geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Brush(BrushKind),
    InsertPart,
    Tube,
}

/// A tile's height: the picture over one line of its name.
pub const TILE_HEIGHT: f32 = 56.0;

/// The tiles, three to a row, filling the panel's width.
pub fn grid(app: &mut ModelApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let gap = 4.0;
    let width = ((ui.available_width() - 2.0 * gap) / 3.0).floor().max(44.0);
    let mut entries: Vec<Picture> = modelcraft_engine::sculpt::brush::KINDS.iter().map(|k| Picture::Brush(*k)).collect();
    entries.extend([Picture::InsertPart, Picture::Tube]);
    for row in entries.chunks(3) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for pic in row {
                let (a, label, on) = match pic {
                    Picture::Brush(k) => (Action::Brush(*k), crate::actions::brush_label(*k), app.brush.kind == *k),
                    Picture::InsertPart | Picture::Tube => {
                        let t = if *pic == Picture::Tube { RegionTool::Tube } else { RegionTool::InsertPart };
                        (Action::Sculpt(SculptAction::Tool(t)), t.label(), app.doc.sculpt.is_some() && app.sculpt_groups.tool == t)
                    }
                };
                let keys = a.shortcut_text(app);
                let tip = if keys.is_empty() { a.label() } else { format!("{} ({keys})", a.label()) };
                let r = tile(ui, width, *pic, &label, on).on_hover_text(tip);
                if r.clicked() {
                    app.act(&ctx, a);
                }
                if matches!(pic, Picture::Brush(_)) {
                    crate::panels::action_menu(app, ui, &r, a);
                }
            }
        });
        ui.add_space((gap - ui.spacing().item_spacing.y).max(0.0));
    }
}

/// One tile: the picture, the name under it (shortened with an ellipsis when the tile is narrow;
/// the full name is the accessible name), and the suite's selected look when `on`.
fn tile(ui: &mut egui::Ui, width: f32, pic: Picture, label: &str, on: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, TILE_HEIGHT), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, label));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let visuals = ui.style().interact_selectable(&r, on);
    let (fill, stroke) = if on { (ui.visuals().selection.bg_fill, ui.visuals().selection.stroke) } else { (visuals.weak_bg_fill, visuals.bg_stroke) };
    ui.painter().rect(rect, 4.0, fill, stroke, egui::StrokeKind::Inside);
    let fg = if on { ui.visuals().selection.stroke.color } else { visuals.text_color() };
    let picture = Rect::from_min_size(rect.min + vec2(8.0, 5.0), vec2(width - 16.0, 28.0));
    draw(ui.painter(), picture, fg, pic);
    let text = egui::WidgetText::from(label).into_galley(ui, Some(egui::TextWrapMode::Truncate), width - 6.0, egui::TextStyle::Small);
    let at = egui::pos2(rect.center().x - text.size().x / 2.0, rect.bottom() - text.size().y - 4.0);
    ui.painter().galley(at, text, fg);
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), 4.0, Stroke::new(2.0, crate::theme::accent()), egui::StrokeKind::Outside);
    }
    r
}

fn bump(x: f32, centre: f32, width: f32) -> f32 {
    let t = (x - centre) / width;
    (-t * t).exp()
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 1 between `a` and `b`, easing to 0 over `soft` outside them.
fn plateau(x: f32, a: f32, b: f32, soft: f32) -> f32 {
    smoothstep(a - soft, a, x) * (1.0 - smoothstep(b, b + soft, x))
}

/// A sawtooth between 0 and 1 (a jagged surface).
fn jag(x: f32) -> f32 {
    let f = x.fract();
    if f < 0.5 { 2.0 * f } else { 2.0 - 2.0 * f }
}

/// A lump that leans: a slow rise before `centre`, a steep fall after it.
fn lean(x: f32, centre: f32, rise: f32, fall: f32) -> f32 {
    let w = if x < centre { rise } else { fall };
    bump(x, centre, w)
}

/// Paint `pic` into `r` in colour `c`: the surface before the stroke dashed, after it solid.
pub fn draw(p: &Painter, r: Rect, c: Color32, pic: Picture) {
    use std::f32::consts::PI;
    let solid = Stroke::new(1.6, c);
    let dim = Stroke::new(1.0, c.gamma_multiply(0.55));
    // The surface sits at `base`; heights are in units of the picture's height, upwards.
    let base = 0.72;
    let at = |x: f32, h: f32| egui::pos2(r.left() + x * r.width(), r.top() + (base - h) * r.height());
    let curve = |f: &dyn Fn(f32) -> f32, dashed: bool| {
        let n = 32;
        let pts: Vec<Pos2> = (0..=n).map(|i| i as f32 / n as f32).map(|x| at(x, f(x))).collect();
        if dashed {
            for (i, w) in pts.windows(2).enumerate() {
                if i % 2 == 0 {
                    p.line_segment([w[0], w[1]], dim);
                }
            }
        } else {
            p.add(egui::Shape::line(pts, solid));
        }
    };
    let arrow = |from: Pos2, to: Pos2| {
        p.line_segment([from, to], Stroke::new(1.2, c));
        let d = (to - from).normalized();
        let side = vec2(-d.y, d.x) * 2.5;
        p.line_segment([to, to - d * 3.5 + side], Stroke::new(1.2, c));
        p.line_segment([to, to - d * 3.5 - side], Stroke::new(1.2, c));
    };
    let flat = |_: f32| 0.0;
    let k = match pic {
        Picture::Brush(k) => k,
        Picture::InsertPart => {
            curve(&flat, false);
            let centre = at(0.5, 0.28);
            let rad = r.height() * 0.26;
            p.circle_stroke(centre, rad, solid);
            p.line_segment([centre - vec2(rad * 0.5, 0.0), centre + vec2(rad * 0.5, 0.0)], solid);
            p.line_segment([centre - vec2(0.0, rad * 0.5), centre + vec2(0.0, rad * 0.5)], solid);
            return;
        }
        Picture::Tube => {
            curve(&flat, false);
            let (a, b) = (at(0.18, 0.3), at(0.82, 0.3));
            let rad = r.height() * 0.14;
            p.line_segment([a - vec2(0.0, rad), b - vec2(0.0, rad)], solid);
            p.line_segment([a + vec2(0.0, rad), b + vec2(0.0, rad)], solid);
            p.circle_stroke(a, rad, solid);
            p.circle_stroke(b, rad, solid);
            return;
        }
    };
    match k {
        BrushKind::Draw => {
            curve(&flat, true);
            curve(&|x| 0.38 * bump(x, 0.5, 0.17), false);
        }
        BrushKind::Clay => {
            curve(&flat, true);
            curve(&|x| plateau(x, 0.25, 0.75, 0.14) * (0.2 + 0.03 * (x * 9.0 * PI).sin()), false);
        }
        BrushKind::Smooth => {
            curve(&|x| 0.16 * jag(x * 7.0) - 0.05, true);
            curve(&|_| 0.03, false);
        }
        BrushKind::Inflate => {
            curve(&|x| 0.18 * bump(x, 0.5, 0.13), true);
            curve(&|x| 0.42 * bump(x, 0.5, 0.25), false);
        }
        BrushKind::Grab => {
            curve(&|x| 0.32 * bump(x, 0.3, 0.11), true);
            curve(&|x| 0.32 * bump(x, 0.68, 0.11), false);
            arrow(at(0.32, 0.55), at(0.66, 0.55));
        }
        BrushKind::Pinch => {
            curve(&|x| 0.3 * bump(x, 0.5, 0.2), true);
            curve(&|x| 0.42 * (-(x - 0.5).abs() / 0.07).exp(), false);
        }
        BrushKind::Flatten => {
            curve(&|x| 0.28 * bump(x, 0.35, 0.12) - 0.18 * bump(x, 0.72, 0.1), true);
            curve(&|_| 0.06, false);
        }
        BrushKind::Crease => {
            curve(&flat, true);
            curve(&|x| -0.42 * (-(x - 0.5).abs() / 0.05).exp(), false);
        }
        BrushKind::Mask => {
            // One side shaded: the masked part a stroke leaves alone.
            let shade = Rect::from_min_max(at(0.0, 0.3), at(0.5, -0.25));
            p.rect_filled(shade, 2.0, c.gamma_multiply(0.35));
            curve(&flat, false);
        }
        BrushKind::Pull => {
            curve(&flat, true);
            curve(&|x| 0.45 * bump(x, 0.5, 0.09), false);
            arrow(at(0.75, 0.05), at(0.75, 0.6));
        }
        BrushKind::Plateau => {
            curve(&flat, true);
            curve(&|x| 0.36 * plateau(x, 0.35, 0.65, 0.05), false);
        }
        BrushKind::Trim => {
            curve(&|x| 0.42 * bump(x, 0.5, 0.2), true);
            curve(&|x| (0.42 * bump(x, 0.5, 0.2)).min(0.18), false);
        }
        BrushKind::Fill => {
            curve(&|x| -0.32 * bump(x, 0.5, 0.15), true);
            curve(&|x| (-0.32 * bump(x, 0.5, 0.15)).max(-0.04), false);
        }
        BrushKind::Polish => {
            curve(&|x| 0.26 * bump(x, 0.5, 0.22) + 0.06 * jag(x * 9.0), true);
            curve(&|x| 0.2 * plateau(x, 0.3, 0.7, 0.16), false);
        }
        BrushKind::Buildup => {
            curve(&flat, true);
            for h in [0.14, 0.26, 0.38] {
                curve(&move |x| h * plateau(x, 0.3, 0.7, 0.14), false);
            }
        }
        BrushKind::SurfaceGrab => {
            curve(&|x| 0.12 * (x * 4.0 * PI).sin(), true);
            curve(&|x| 0.12 * (x * 4.0 * PI - 1.2).sin(), false);
            arrow(at(0.3, -0.25), at(0.7, -0.25));
        }
        BrushKind::Gouge => {
            curve(&flat, true);
            curve(&|x| -0.4 * plateau(x, 0.43, 0.57, 0.05), false);
        }
        BrushKind::Slide => {
            curve(&|x| 0.3 * bump(x, 0.48, 0.13), true);
            curve(&|x| 0.3 * lean(x, 0.6, 0.2, 0.06), false);
            arrow(at(0.62, 0.55), at(0.86, 0.55));
        }
        BrushKind::Bulge => {
            curve(&|x| 0.15 * bump(x, 0.5, 0.18), true);
            curve(&|x| 1.3 * (0.08 - (x - 0.5) * (x - 0.5)).max(0.0).sqrt(), false);
        }
        BrushKind::Rotate => {
            curve(&|x| 0.32 * bump(x, 0.42, 0.1), true);
            curve(&|x| 0.32 * lean(x, 0.55, 0.18, 0.07), false);
            // A curved arrow over the top: the lump turns.
            let centre = at(0.5, 0.2);
            let rad = r.height() * 0.42;
            let arc: Vec<Pos2> = (0..=10).map(|i| -0.85 * PI + 0.7 * PI * i as f32 / 10.0).map(|a| centre + vec2(a.cos(), a.sin()) * rad).collect();
            if let (Some(a), Some(b)) = (arc.get(9).copied(), arc.last().copied()) {
                p.add(egui::Shape::line(arc, Stroke::new(1.2, c)));
                arrow(a, b);
            }
        }
        BrushKind::ElasticMove => {
            curve(&flat, true);
            curve(&|x| 0.22 * bump(x, 0.6, 0.3), false);
            arrow(at(0.3, 0.5), at(0.62, 0.5));
        }
        BrushKind::Scrape => {
            curve(&|x| 0.3 * bump(x, 0.4, 0.14) + 0.18 * bump(x, 0.75, 0.08), true);
            curve(&|x| (0.3 * bump(x, 0.4, 0.14) + 0.18 * bump(x, 0.75, 0.08)).min(0.08), false);
            arrow(at(0.4, 0.5), at(0.4, 0.16));
        }
        BrushKind::Restore => {
            curve(&|x| 0.34 * bump(x, 0.5, 0.15) - 0.1 * bump(x, 0.2, 0.08), true);
            curve(&flat, false);
            arrow(at(0.62, 0.45), at(0.62, 0.08));
        }
        BrushKind::Cloth => {
            curve(&flat, true);
            curve(&|x| -0.06 - 0.16 * (x * 3.0 * PI).sin().abs(), false);
        }
    }
}
