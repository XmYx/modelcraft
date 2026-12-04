//! Pictures the suite's icon set does not have (it is made for 2D apps: no cube, sphere or
//! extrusion), drawn in code: original line drawings on the icon's square, strokes in the colour
//! the button gives, in the spirit of the suite's line icons. No picture files.
//!
//! Each [`Glyph`] is a craft-ui value glyph, so a suite button shows it like any other icon
//! ([`spec`]); [`draw`] paints one into a rectangle of a hand-drawn control.

use egui::{Color32, Painter, Rect, Stroke, vec2};

/// The pictures drawn here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Cube,
    Sphere,
    Cylinder,
    Cone,
    Plane,
    Torus,
    /// A face pulled out of a surface: Extrude.
    Extrude,
}

impl Glyph {
    /// The glyph as a `'static` value, for an icon spec that outlives the frame.
    fn as_static(self) -> &'static Glyph {
        match self {
            Glyph::Cube => &Glyph::Cube,
            Glyph::Sphere => &Glyph::Sphere,
            Glyph::Cylinder => &Glyph::Cylinder,
            Glyph::Cone => &Glyph::Cone,
            Glyph::Plane => &Glyph::Plane,
            Glyph::Torus => &Glyph::Torus,
            Glyph::Extrude => &Glyph::Extrude,
        }
    }
}

impl craft_ui::contract::MemoProps for Glyph {
    fn key(&self, key: &mut craft_ui::contract::MemoKey) {
        craft_ui::contract::MemoProps::key(&(*self as u8), key);
    }
}

impl craft_ui::primitives::Glyph for Glyph {
    fn paint(&self, painter: &Painter, _tokens: &craft_ui::style::UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        draw(painter, rect, color, *self);
    }
}

/// The glyph as a suite icon, for craft-ui buttons and the toolbar strips.
pub fn spec(g: Glyph) -> craft_ui::primitives::IconSpec<'static> {
    craft_ui::primitives::IconSpec::glyph(g.as_static())
}

/// Paint `g` into the square `r` in colour `c`.
pub fn draw(p: &Painter, r: Rect, c: Color32, g: Glyph) {
    let s = Stroke::new(1.5, c);
    let (l, t) = (r.left(), r.top());
    let ctr = r.center();
    let pt = |x: f32, y: f32| egui::pos2(l + x * r.width(), t + y * r.height());
    let ellipse = |center: egui::Pos2, rx: f32, ry: f32| {
        let pts: Vec<egui::Pos2> = (0..24)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / 24.0;
                center + vec2(a.cos() * rx, a.sin() * ry)
            })
            .collect();
        p.add(egui::Shape::closed_line(pts, s));
    };
    match g {
        Glyph::Cube => {
            p.rect_stroke(Rect::from_min_max(pt(0.0, 0.25), pt(0.75, 1.0)), 0.0, s, egui::StrokeKind::Inside);
            p.rect_stroke(Rect::from_min_max(pt(0.25, 0.0), pt(1.0, 0.75)), 0.0, s, egui::StrokeKind::Inside);
            p.line_segment([pt(0.0, 0.25), pt(0.25, 0.0)], s);
            p.line_segment([pt(0.75, 1.0), pt(1.0, 0.75)], s);
        }
        Glyph::Sphere => {
            p.circle_stroke(ctr, r.width() * 0.5, s);
            ellipse(ctr, r.width() * 0.5, r.height() * 0.18);
        }
        Glyph::Cylinder => {
            ellipse(pt(0.5, 0.15), r.width() * 0.45, r.height() * 0.15);
            p.line_segment([pt(0.05, 0.15), pt(0.05, 0.85)], s);
            p.line_segment([pt(0.95, 0.15), pt(0.95, 0.85)], s);
            p.add(egui::Shape::line(
                (0..=12)
                    .map(|i| {
                        let a = std::f32::consts::PI * i as f32 / 12.0;
                        pt(0.5 + a.cos() * 0.45, 0.85 + a.sin() * 0.15)
                    })
                    .collect(),
                s,
            ));
        }
        Glyph::Cone => {
            p.line_segment([pt(0.5, 0.0), pt(0.05, 0.85)], s);
            p.line_segment([pt(0.5, 0.0), pt(0.95, 0.85)], s);
            ellipse(pt(0.5, 0.85), r.width() * 0.45, r.height() * 0.15);
        }
        Glyph::Plane => {
            p.add(egui::Shape::closed_line(vec![pt(0.2, 0.3), pt(1.0, 0.3), pt(0.8, 0.9), pt(0.0, 0.9)], s));
        }
        Glyph::Torus => {
            ellipse(ctr, r.width() * 0.5, r.height() * 0.3);
            ellipse(ctr, r.width() * 0.2, r.height() * 0.1);
        }
        Glyph::Extrude => {
            // The base face on the ground, the same face lifted, the sides joining them and an
            // arrow out of the top.
            p.add(egui::Shape::closed_line(vec![pt(0.05, 0.8), pt(0.6, 0.8), pt(0.95, 0.62), pt(0.4, 0.62)], s));
            p.add(egui::Shape::closed_line(vec![pt(0.05, 0.45), pt(0.6, 0.45), pt(0.95, 0.27), pt(0.4, 0.27)], s));
            p.line_segment([pt(0.05, 0.45), pt(0.05, 0.8)], s);
            p.line_segment([pt(0.6, 0.45), pt(0.6, 0.8)], s);
            p.line_segment([pt(0.95, 0.27), pt(0.95, 0.62)], s);
            p.line_segment([pt(0.5, 0.36), pt(0.5, 0.0)], s);
            p.line_segment([pt(0.5, 0.0), pt(0.38, 0.12)], s);
            p.line_segment([pt(0.5, 0.0), pt(0.62, 0.12)], s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_has_a_static_value_of_itself() {
        for g in [Glyph::Cube, Glyph::Sphere, Glyph::Cylinder, Glyph::Cone, Glyph::Plane, Glyph::Torus, Glyph::Extrude] {
            assert_eq!(*g.as_static(), g);
        }
    }
}
