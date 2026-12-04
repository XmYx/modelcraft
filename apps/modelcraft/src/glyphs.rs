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
    /// Shading: a ball lit from the top left.
    Smooth,
    /// Shading: a ball cut into flat facets.
    Flat,
    /// Shading: a ball as its lines.
    Wireframe,
    /// Shading: two overlapping shapes, the one behind seen through the front.
    SeeThrough,
    /// Shading: a box drawn as its dashed corners.
    BoundingBox,
    /// A view that narrows into the distance.
    Perspective,
    /// A view whose sides stay parallel.
    Orthographic,
    /// Turning around a point.
    Orbit,
    /// Sliding sideways: four arrows from a centre.
    Pan,
    /// Moving closer: a magnifier.
    Zoom,
    /// The combined tool: move arrows inside a rotate ring, with scale ends.
    Transform,
    /// Play Backwards: the play triangle pointing to the start (the set has no reversed play).
    PlayBackwards,
    /// The gizmo's axes: three axis lines from one corner.
    Axes,
    /// A pivot point: a dot in a ring.
    Pivot,
    /// Play: a filled triangle pointing to the end, heavier than the frame steps around it.
    Play,
    /// Pause: two filled bars.
    Pause,
    /// Stop: a filled square.
    Stop,
    /// Unwrap: a box opened out flat, six squares in a cross.
    Unwrap,
}

/// Every glyph (the tests draw each one).
#[cfg(test)]
pub const ALL: [Glyph; 25] = [
    Glyph::Cube,
    Glyph::Sphere,
    Glyph::Cylinder,
    Glyph::Cone,
    Glyph::Plane,
    Glyph::Torus,
    Glyph::Extrude,
    Glyph::Smooth,
    Glyph::Flat,
    Glyph::Wireframe,
    Glyph::SeeThrough,
    Glyph::BoundingBox,
    Glyph::Perspective,
    Glyph::Orthographic,
    Glyph::Orbit,
    Glyph::Pan,
    Glyph::Zoom,
    Glyph::Transform,
    Glyph::PlayBackwards,
    Glyph::Axes,
    Glyph::Pivot,
    Glyph::Play,
    Glyph::Pause,
    Glyph::Stop,
    Glyph::Unwrap,
];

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
            Glyph::Smooth => &Glyph::Smooth,
            Glyph::Flat => &Glyph::Flat,
            Glyph::Wireframe => &Glyph::Wireframe,
            Glyph::SeeThrough => &Glyph::SeeThrough,
            Glyph::BoundingBox => &Glyph::BoundingBox,
            Glyph::Perspective => &Glyph::Perspective,
            Glyph::Orthographic => &Glyph::Orthographic,
            Glyph::Orbit => &Glyph::Orbit,
            Glyph::Pan => &Glyph::Pan,
            Glyph::Zoom => &Glyph::Zoom,
            Glyph::Transform => &Glyph::Transform,
            Glyph::PlayBackwards => &Glyph::PlayBackwards,
            Glyph::Axes => &Glyph::Axes,
            Glyph::Pivot => &Glyph::Pivot,
            Glyph::Play => &Glyph::Play,
            Glyph::Pause => &Glyph::Pause,
            Glyph::Stop => &Glyph::Stop,
            Glyph::Unwrap => &Glyph::Unwrap,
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
        Glyph::Smooth => {
            // A ball: its outline and a shading crescent on the side away from the light.
            let rad = r.width() * 0.46;
            p.circle_stroke(ctr, rad, s);
            // The crescent as a strip of triangles between the outline and an inner arc moved
            // towards the light (egui fills only convex paths).
            let arc = |k: usize, scale: f32, shift: f32| {
                let a = -0.15 * std::f32::consts::PI + 0.8 * std::f32::consts::PI * k as f32 / 12.0;
                ctr + vec2(-shift, -shift) * rad + vec2(a.cos(), a.sin()) * rad * scale
            };
            let shade = c.gamma_multiply(0.55);
            let mut mesh = egui::Mesh::default();
            for k in 0..=12 {
                mesh.colored_vertex(arc(k, 1.0, 0.0), shade);
                mesh.colored_vertex(arc(k, 0.82, 0.18), shade);
            }
            for k in 0..12u32 {
                let b = 2 * k;
                mesh.add_triangle(b, b + 1, b + 2);
                mesh.add_triangle(b + 1, b + 3, b + 2);
            }
            p.add(egui::Shape::mesh(mesh));
        }
        Glyph::Flat => {
            // An octagon with facet lines to its centre.
            let rad = r.width() * 0.48;
            let pts: Vec<egui::Pos2> = (0..8)
                .map(|i| {
                    let a = std::f32::consts::TAU * (i as f32 + 0.5) / 8.0;
                    ctr + vec2(a.cos(), a.sin()) * rad
                })
                .collect();
            for q in pts.iter().step_by(2) {
                p.line_segment([ctr, *q], s);
            }
            p.add(egui::Shape::closed_line(pts, s));
        }
        Glyph::Wireframe => {
            p.circle_stroke(ctr, r.width() * 0.48, s);
            ellipse(ctr, r.width() * 0.48, r.height() * 0.16);
            ellipse(ctr, r.width() * 0.16, r.height() * 0.48);
        }
        Glyph::SeeThrough => {
            p.rect_stroke(Rect::from_min_max(pt(0.0, 0.0), pt(0.62, 0.62)), 1.0, s, egui::StrokeKind::Inside);
            p.circle_stroke(pt(0.62, 0.62), r.width() * 0.36, Stroke::new(1.0, c.gamma_multiply(0.7)));
        }
        Glyph::BoundingBox => {
            // The eight corners of a box, two short strokes each.
            let k = 0.28;
            for (x, y, dx, dy) in [(0.0, 0.0, 1.0, 1.0), (1.0, 0.0, -1.0, 1.0), (0.0, 1.0, 1.0, -1.0), (1.0, 1.0, -1.0, -1.0)] {
                p.line_segment([pt(x, y), pt(x + k * dx, y)], s);
                p.line_segment([pt(x, y), pt(x, y + k * dy)], s);
            }
        }
        Glyph::Perspective => {
            // A frame and a smaller one behind it, joined at the corners.
            p.rect_stroke(Rect::from_min_max(pt(0.0, 0.0), pt(1.0, 1.0)), 0.0, s, egui::StrokeKind::Inside);
            p.rect_stroke(Rect::from_min_max(pt(0.33, 0.33), pt(0.67, 0.67)), 0.0, s, egui::StrokeKind::Inside);
            for (a, b) in [((0.0, 0.0), (0.33, 0.33)), ((1.0, 0.0), (0.67, 0.33)), ((0.0, 1.0), (0.33, 0.67)), ((1.0, 1.0), (0.67, 0.67))] {
                p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], s);
            }
        }
        Glyph::Orthographic => {
            // A box seen at an angle with parallel sides.
            p.rect_stroke(Rect::from_min_max(pt(0.0, 0.3), pt(0.7, 1.0)), 0.0, s, egui::StrokeKind::Inside);
            p.line_segment([pt(0.0, 0.3), pt(0.3, 0.0)], s);
            p.line_segment([pt(0.7, 0.3), pt(1.0, 0.0)], s);
            p.line_segment([pt(0.7, 1.0), pt(1.0, 0.7)], s);
            p.line_segment([pt(0.3, 0.0), pt(1.0, 0.0)], s);
            p.line_segment([pt(1.0, 0.0), pt(1.0, 0.7)], s);
        }
        Glyph::Orbit => {
            // A dot and a curved arrow three quarters of the way round it.
            p.circle_filled(ctr, 2.0, c);
            let rad = r.width() * 0.42;
            let start = 0.75 * std::f32::consts::PI;
            let sweep = 1.5 * std::f32::consts::PI;
            let arc: Vec<egui::Pos2> = (0..=18)
                .map(|i| {
                    let a = start + sweep * i as f32 / 18.0;
                    ctr + vec2(a.cos(), a.sin()) * rad
                })
                .collect();
            let end = start + sweep;
            let tip = ctr + vec2(end.cos(), end.sin()) * rad;
            let along = vec2(-end.sin(), end.cos());
            let out = vec2(end.cos(), end.sin());
            p.add(egui::Shape::line(arc, s));
            p.line_segment([tip, tip - along * 3.5 + out * 2.5], s);
            p.line_segment([tip, tip - along * 3.5 - out * 2.5], s);
        }
        Glyph::Pan => {
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let end = ctr + vec2(dx, dy) * r.width() * 0.5;
                p.line_segment([ctr, end], s);
                let side = vec2(-dy, dx) * 3.0;
                let back = vec2(dx, dy) * -3.0;
                p.line_segment([end, end + back + side], s);
                p.line_segment([end, end + back - side], s);
            }
        }
        Glyph::Zoom => {
            let lens = pt(0.42, 0.42);
            let rad = r.width() * 0.34;
            p.circle_stroke(lens, rad, s);
            p.line_segment([lens + vec2(rad, rad) * 0.72, pt(1.0, 1.0)], Stroke::new(2.0, c));
            p.line_segment([lens - vec2(rad * 0.5, 0.0), lens + vec2(rad * 0.5, 0.0)], s);
            p.line_segment([lens - vec2(0.0, rad * 0.5), lens + vec2(0.0, rad * 0.5)], s);
        }
        Glyph::Play => {
            let q = r.shrink(r.width().min(r.height()) * 0.2);
            p.add(egui::Shape::convex_polygon(vec![q.left_top(), q.right_center(), q.left_bottom()], c, Stroke::NONE));
        }
        Glyph::Pause => {
            let q = r.shrink(r.width().min(r.height()) * 0.22);
            let w = q.width() * 0.34;
            p.rect_filled(Rect::from_min_size(q.min, vec2(w, q.height())), 1.0, c);
            p.rect_filled(Rect::from_min_size(egui::pos2(q.right() - w, q.top()), vec2(w, q.height())), 1.0, c);
        }
        Glyph::Stop => {
            // A square as large as the play triangle, with barely rounded corners, so it never
            // reads as a record dot.
            p.rect_filled(r.shrink(r.width().min(r.height()) * 0.2), 0.5, c);
        }
        Glyph::PlayBackwards => {
            // Filled, like the set's play glyph, in the middle of the square.
            let q = r.shrink(r.width().min(r.height()) * 0.2);
            p.add(egui::Shape::convex_polygon(vec![q.right_top(), q.left_center(), q.right_bottom()], c, Stroke::NONE));
        }
        Glyph::Transform => {
            p.circle_stroke(ctr, r.width() * 0.5, Stroke::new(1.0, c));
            for (dx, dy) in [(1.0, 0.0), (0.0, -1.0)] {
                let end = ctr + vec2(dx, dy) * r.width() * 0.36;
                p.line_segment([ctr, end], s);
                let side = vec2(-dy, dx) * 2.5;
                p.line_segment([end, end - vec2(dx, dy) * 3.0 + side], s);
                p.line_segment([end, end - vec2(dx, dy) * 3.0 - side], s);
            }
            let corner = ctr + vec2(-1.0, 1.0) * r.width() * 0.3;
            p.line_segment([ctr, corner], s);
            p.rect_filled(Rect::from_center_size(corner, vec2(3.5, 3.5)), 0.0, c);
        }
        Glyph::Axes => {
            // Three axis lines from the lower left: right, up and out towards the viewer.
            let o = pt(0.25, 0.8);
            for end in [pt(1.0, 0.8), pt(0.25, 0.0), pt(0.0, 1.0)] {
                p.line_segment([o, end], s);
            }
            p.circle_filled(pt(1.0, 0.8), 1.6, c);
            p.circle_filled(pt(0.25, 0.0), 1.6, c);
        }
        Glyph::Pivot => {
            p.circle_stroke(ctr, r.width() * 0.42, s);
            p.circle_filled(ctr, r.width() * 0.16, c);
        }
        Glyph::Unwrap => {
            // Four squares in a row, one above and one below the second: a box's net.
            let cell = r.width() / 4.0;
            let top = ctr.y - 1.5 * cell;
            let sq = |col: f32, row: f32| Rect::from_min_size(egui::pos2(l + col * cell, top + row * cell), vec2(cell, cell));
            for (col, row) in [(0.0, 1.0), (1.0, 1.0), (2.0, 1.0), (3.0, 1.0), (1.0, 0.0), (1.0, 2.0)] {
                p.rect_stroke(sq(col, row), 0.0, Stroke::new(1.2, c), egui::StrokeKind::Inside);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_has_a_static_value_of_itself() {
        for g in ALL {
            assert_eq!(*g.as_static(), g);
        }
    }
}
