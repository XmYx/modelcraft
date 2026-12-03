//! The axis triad in a view's corner, as a navigation aid: each end of each axis is a small
//! button that turns the view to look along that axis (from the right, left, top, bottom, front
//! or back, flat), and the centre button returns to a perspective view. The buttons have names,
//! take the keyboard focus (Tab) and run with Enter or Space, like any button; the pointer only
//! has to click the coloured end.

use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use glam::Vec3;
use modelcraft_render::{Camera, ViewPreset};

use crate::app::ModelApp;
use crate::theme;

/// Where the triad looks from: an axis and a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl Side {
    pub const ALL: [Side; 6] = [Side::PosX, Side::NegX, Side::PosY, Side::NegY, Side::PosZ, Side::NegZ];

    fn axis(self) -> Vec3 {
        match self {
            Side::PosX => Vec3::X,
            Side::NegX => Vec3::NEG_X,
            Side::PosY => Vec3::Y,
            Side::NegY => Vec3::NEG_Y,
            Side::PosZ => Vec3::Z,
            Side::NegZ => Vec3::NEG_Z,
        }
    }

    /// The button's accessible name and tooltip.
    pub fn label(self) -> String {
        match self {
            Side::PosX => tl!("View from the right (+X)"),
            Side::NegX => tl!("View from the left (−X)"),
            Side::PosY => tl!("View from the top (+Y)"),
            Side::NegY => tl!("View from the bottom (−Y)"),
            Side::PosZ => tl!("View from the front (+Z)"),
            Side::NegZ => tl!("View from the back (−Z)"),
        }
    }

    /// The flat camera that looks at the same point from this side, as far away.
    pub fn camera(self, now: &Camera) -> Camera {
        let (preset, turn, flip) = match self {
            Side::PosX => (ViewPreset::Right, 0.0, false),
            Side::NegX => (ViewPreset::Right, std::f32::consts::PI, false),
            Side::PosY => (ViewPreset::Top, 0.0, false),
            Side::NegY => (ViewPreset::Top, 0.0, true),
            Side::PosZ => (ViewPreset::Front, 0.0, false),
            Side::NegZ => (ViewPreset::Front, std::f32::consts::PI, false),
        };
        let mut c = Camera::preset(preset);
        c.yaw += turn;
        if flip {
            c.pitch = -c.pitch;
        }
        c.target = now.target;
        c.distance = now.distance;
        c
    }
}

/// Turn view `i` to look from `side`. The named presets (front, right, top) keep their names in
/// the view's header.
pub fn look_from(app: &mut ModelApp, i: usize, side: Side) {
    let i = i.min(3);
    match side {
        Side::PosX => app.set_view_of(i, ViewPreset::Right),
        Side::PosY => app.set_view_of(i, ViewPreset::Top),
        Side::PosZ => app.set_view_of(i, ViewPreset::Front),
        other => {
            let cam = other.camera(&app.views[i].camera);
            app.views[i].camera = cam;
        }
    }
    app.status = side.label();
}

/// Draw the triad of view `i` in the bottom left of `rect` and answer its buttons.
pub fn show(app: &mut ModelApp, ui: &egui::Ui, i: usize, rect: Rect) {
    let o = rect.left_bottom() + Vec2::new(40.0, -40.0);
    let cam = app.views[i].camera;
    let view = cam.view();
    let painter = ui.painter_at(rect);
    let colour = |s: Side| match s {
        Side::PosX | Side::NegX => theme::axis_x(),
        Side::PosY | Side::NegY => theme::axis_y(),
        Side::PosZ | Side::NegZ => theme::axis_z(),
    };
    // Far ends first, so the ends that point at the viewer are drawn (and hit) on top.
    let mut ends: Vec<(Side, Pos2, f32)> = Side::ALL
        .iter()
        .map(|s| {
            let v = view.transform_vector3(s.axis());
            (*s, o + Vec2::new(v.x, -v.y) * 26.0, v.z)
        })
        .collect();
    ends.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut chosen = None;
    for (side, at, _) in &ends {
        let c = colour(*side);
        let positive = matches!(side, Side::PosX | Side::PosY | Side::PosZ);
        if positive {
            painter.line_segment([o, *at], Stroke::new(2.0, c));
        }
        let id = egui::Id::unique(("nav-triad", i, *side as u8));
        let r = ui.interact(Rect::from_center_size(*at, Vec2::splat(16.0)), id, Sense::click());
        let name = side.label();
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
        let lit = r.hovered() || r.has_focus();
        if positive {
            painter.circle_filled(*at, 7.0, c);
            let letter = match side {
                Side::PosX => "X",
                Side::PosY => "Y",
                _ => "Z",
            };
            painter.text(*at, egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(10.0), Color32::BLACK);
        } else {
            painter.circle_stroke(*at, 5.0, Stroke::new(1.5, c));
        }
        if lit {
            painter.circle_stroke(*at, 9.0, Stroke::new(1.5, theme::accent()));
        }
        if r.clicked() {
            chosen = Some(*side);
        }
        let _ = r.on_hover_text(name);
    }
    // The centre: back to a perspective view.
    let id = egui::Id::unique(("nav-triad-centre", i));
    let r = ui.interact(Rect::from_center_size(o, Vec2::splat(12.0)), id, Sense::click());
    let name = tl!("Perspective view");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
    painter.circle_filled(o, 4.0, if r.hovered() || r.has_focus() { theme::accent() } else { theme::text_dim() });
    let centre = r.clicked();
    let _ = r.on_hover_text(name);
    if let Some(side) = chosen {
        app.active_view = i;
        look_from(app, i, side);
    } else if centre {
        app.active_view = i;
        app.set_view_of(i, ViewPreset::Perspective);
        app.status = tl!("Perspective view");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_looks_along_its_axis_at_the_same_point() {
        let now = Camera { target: Vec3::new(1.0, 2.0, 3.0), distance: 7.0, ..Default::default() };
        for s in Side::ALL {
            let c = s.camera(&now);
            assert_eq!(c.target, now.target);
            assert_eq!(c.distance, now.distance);
            let back = c.back();
            assert!(back.dot(s.axis()) > 0.99, "{s:?}: the eye sits on the {s:?} side: {back:?}");
        }
    }
}
