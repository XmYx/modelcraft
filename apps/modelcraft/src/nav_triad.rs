//! The axis triad in a view's corner, as a navigation aid: each end of each axis is a small
//! button that turns the view to look along that axis (from the right, left, top, bottom, front
//! or back, flat), and the centre button returns to a perspective view. A drag that starts on the
//! triad orbits the view. The buttons have names, take the keyboard focus (Tab) and run with Enter
//! or Space, like any button; the pointer only has to click the coloured end.

use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use glam::Vec3;
use modelcraft_render::ViewPreset;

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
}

impl Side {
    /// The flat view preset that looks from this side.
    pub fn preset(self) -> ViewPreset {
        match self {
            Side::PosX => ViewPreset::Right,
            Side::NegX => ViewPreset::Left,
            Side::PosY => ViewPreset::Top,
            Side::NegY => ViewPreset::Bottom,
            Side::PosZ => ViewPreset::Front,
            Side::NegZ => ViewPreset::Back,
        }
    }
}

/// Turn view `i` to look from `side`; the view's header names the side (Front, Back, ...).
pub fn look_from(app: &mut ModelApp, i: usize, side: Side) {
    let i = i.min(3);
    app.set_view_of(i, side.preset());
    app.status = side.label();
}

/// The side of the square around the triad that a drag can start on.
pub const TRIAD_SIZE: f32 = 64.0;

/// Where the triad's centre sits in a view `rect`.
fn origin(rect: Rect) -> Pos2 {
    rect.left_bottom() + Vec2::new(40.0, -40.0)
}

/// The square around the triad that a drag can start on.
fn area(rect: Rect) -> Rect {
    Rect::from_center_size(origin(rect), Vec2::splat(TRIAD_SIZE))
}

/// A primary drag on the view `resp` that started on the triad orbits view `i`; returns whether
/// the drag belongs to the triad (the view's tools then leave it alone). It runs on the view's
/// own response, so a click or a right click over the triad still reaches the view and its ends.
pub fn drag_input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, i: usize, rect: Rect) -> bool {
    let id = egui::Id::unique(("nav-triad-dragging", i));
    let mut on = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if resp.drag_started_by(egui::PointerButton::Primary) {
        on = resp.interact_pointer_pos().is_some_and(|p| area(rect).contains(p - resp.drag_delta()));
    }
    if on && resp.dragged_by(egui::PointerButton::Primary) {
        let d = resp.drag_delta();
        if d != Vec2::ZERO {
            app.active_view = i;
            crate::viewport::orbit_view(app, i, d.x * 0.008, d.y * 0.008);
        }
    }
    if resp.drag_stopped() || !resp.dragged() {
        ui.data_mut(|d| d.remove::<bool>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, on));
    }
    on
}

/// Draw the triad of view `i` in the bottom left of `rect` and answer its buttons.
pub fn show(app: &mut ModelApp, ui: &egui::Ui, i: usize, rect: Rect) {
    let o = origin(rect);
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
    // The area a drag can start on (see `drag_input`), lit while the pointer is over it.
    if ui.input(|inp| inp.pointer.hover_pos()).is_some_and(|p| area(rect).contains(p)) {
        painter.circle_filled(o, TRIAD_SIZE * 0.5, theme::widget_hover().gamma_multiply(0.5));
    }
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
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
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
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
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
    use modelcraft_render::Camera;

    #[test]
    fn each_side_looks_along_its_axis_at_the_same_point() {
        for s in Side::ALL {
            let c = Camera::preset(s.preset());
            let back = c.back();
            assert!(back.dot(s.axis()) > 0.99, "{s:?}: the eye sits on the {s:?} side: {back:?}");
        }
    }
}
