//! The render region, drawn and dragged with the pointer: in the Render View's picture and, after
//! Draw Render Region, in a viewport's render frame. A drag that starts inside the region moves
//! it; one that starts outside draws a new one. Each finished drag is one `set_render_settings`
//! command, so one undo step. The numeric path is the Region page of Render Settings and
//! `modelcraft-cli render --region`.

use egui::{Color32, Pos2, Rect, Response, Stroke, Ui};
use modelcraft_engine::{Command, StageCommand};

use crate::app::ModelApp;
use crate::theme;

/// A region drag in progress, in fractions of the frame (left, top, right, bottom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// A new region from this corner.
    Draw { from: [f32; 2], to: [f32; 2] },
    /// The region `start` moved by the pointer's travel since `grab`.
    Move { start: [f32; 4], grab: [f32; 2], now: [f32; 2] },
}

impl Drag {
    /// The region the drag makes now (clamped to the frame, never upside down).
    pub fn region(&self) -> [f32; 4] {
        match *self {
            Drag::Draw { from, to } => [from[0].min(to[0]), from[1].min(to[1]), from[0].max(to[0]), from[1].max(to[1])],
            Drag::Move { start, grab, now } => {
                let (w, h) = (start[2] - start[0], start[3] - start[1]);
                let x = (start[0] + now[0] - grab[0]).clamp(0.0, 1.0 - w);
                let y = (start[1] + now[1] - grab[1]).clamp(0.0, 1.0 - h);
                [x, y, x + w, y + h]
            }
        }
    }
}

/// Where the pointer drags the region and whether the viewports are waiting for one.
#[derive(Clone, Debug, Default)]
pub struct RegionTool {
    /// Draw Render Region is on: the next drag in a viewport draws the region.
    pub drawing: bool,
    /// The drag in progress and the view (`Some(i)`, a viewport) or the Render View (`None`)
    /// it is in.
    pub drag: Option<(Option<usize>, Drag)>,
}

/// The point `p` as fractions of `frame`, held inside it.
pub fn fraction(frame: Rect, p: Pos2) -> [f32; 2] {
    let w = frame.width().max(1.0);
    let h = frame.height().max(1.0);
    [((p.x - frame.left()) / w).clamp(0.0, 1.0), ((p.y - frame.top()) / h).clamp(0.0, 1.0)]
}

/// The screen rectangle of a region inside `frame`.
pub fn rect_of(frame: Rect, r: [f32; 4]) -> Rect {
    Rect::from_min_max(
        egui::pos2(frame.left() + r[0] * frame.width(), frame.top() + r[1] * frame.height()),
        egui::pos2(frame.left() + r[2] * frame.width(), frame.top() + r[3] * frame.height()),
    )
}

/// Set the project's region (`None`: the whole picture) as one undoable command.
pub fn set_region(app: &mut ModelApp, region: Option<[f32; 4]>) {
    let mut config = app.doc.scene.render.clone();
    config.region = region;
    let config = config.sanitized();
    if config.region == app.doc.scene.render.region {
        return;
    }
    app.run(Command::Stage(StageCommand::SetRenderSettings { config }));
    app.status = match app.doc.scene.render.region {
        Some(r) => crate::tlf!(
            "Render region: {left}, {top} to {right}, {bottom}",
            left = format!("{:.3}", r[0]),
            top = format!("{:.3}", r[1]),
            right = format!("{:.3}", r[2]),
            bottom = format!("{:.3}", r[3])
        ),
        None => tl!("Render region cleared: the whole picture renders"),
    };
}

/// Follow a pointer drag over `frame` on `resp` (in `place`: a viewport index or the Render
/// View). Returns the region to keep when the drag ends.
pub fn follow(app: &mut ModelApp, resp: &Response, frame: Rect, place: Option<usize>) -> Option<[f32; 4]> {
    let at = resp.interact_pointer_pos().map(|p| fraction(frame, p));
    // A drag is recognised once the pointer has travelled a little: it starts where the button
    // went down.
    let origin = resp.ctx.input(|i| i.pointer.press_origin()).map(|p| fraction(frame, p));
    let tool = &mut app.render_ui.region;
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = origin.or(at)
    {
        let inside = app.doc.scene.render.region.filter(|r| p[0] >= r[0] && p[0] <= r[2] && p[1] >= r[1] && p[1] <= r[3]);
        tool.drag = Some((
            place,
            match inside {
                Some(start) => Drag::Move { start, grab: p, now: p },
                None => Drag::Draw { from: p, to: p },
            },
        ));
    }
    let Some((_, drag)) = tool.drag.as_mut().filter(|(p, _)| *p == place) else { return None };
    if let Some(p) = at {
        match drag {
            Drag::Draw { to, .. } => *to = p,
            Drag::Move { now, .. } => *now = p,
        }
    }
    if resp.drag_stopped() {
        let r = drag.region();
        tool.drag = None;
        // A click without travel is no region: keep what there was.
        return (r[2] - r[0] > 1e-3 && r[3] - r[1] > 1e-3).then_some(r);
    }
    None
}

/// The region being dragged in `place`, or the project's own.
pub fn shown(app: &ModelApp, place: Option<usize>) -> Option<[f32; 4]> {
    match app.render_ui.region.drag {
        Some((p, d)) if p == place => Some(d.region()),
        _ => app.doc.scene.render.region,
    }
}

/// Draw a region over `frame`: the parts outside dimmed and the region outlined.
pub fn paint(ui: &Ui, frame: Rect, region: [f32; 4], clip: Rect) {
    let p = ui.painter().with_clip_rect(clip);
    let r = rect_of(frame, region);
    let shade = Color32::from_black_alpha(110);
    for band in [
        Rect::from_min_max(frame.min, egui::pos2(frame.right(), r.top())),
        Rect::from_min_max(egui::pos2(frame.left(), r.bottom()), frame.max),
        Rect::from_min_max(egui::pos2(frame.left(), r.top()), egui::pos2(r.left(), r.bottom())),
        Rect::from_min_max(egui::pos2(r.right(), r.top()), egui::pos2(frame.right(), r.bottom())),
    ] {
        if band.is_positive() {
            p.rect_filled(band, 0.0, shade);
        }
    }
    // Two strokes, dark under light, so the outline reads on any picture.
    p.rect_stroke(r, 0.0, Stroke::new(3.0, Color32::from_black_alpha(200)), egui::StrokeKind::Middle);
    p.rect_stroke(r, 0.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Middle);
}

/// Viewport input: while Draw Render Region is on, a primary drag in view `i` draws or moves the
/// region inside the render frame instead of navigating. Returns whether it took the pointer.
pub fn viewport_input(app: &mut ModelApp, resp: &Response, i: usize, rect: Rect) -> bool {
    let active = app.render_ui.region.drawing || app.render_ui.region.drag.is_some_and(|(p, _)| p == Some(i));
    if !active {
        return false;
    }
    let frame = frame_of(app, rect);
    if let Some(r) = follow(app, resp, frame, Some(i)) {
        app.render_ui.region.drawing = false;
        set_region(app, Some(r));
    }
    true
}

/// The render frame of a view of `rect` (the picture's aspect, the view's full height).
pub fn frame_of(app: &ModelApp, rect: Rect) -> Rect {
    let aspect = app.render_view.width.max(1) as f32 / app.render_view.height.max(1) as f32;
    crate::view_extras::gate(rect, aspect)
}

/// Draw the region in view `i` when the project has one or one is being drawn: in the active
/// view (the one renders look through without a camera) and in views showing safe frames.
pub fn viewport_overlay(app: &ModelApp, ui: &Ui, i: usize, rect: Rect) {
    let drawing = app.render_ui.region.drawing;
    if !(drawing || i == app.active_view || crate::view_extras::safe_frames_of(app, i)) {
        return;
    }
    let Some(region) = shown(app, Some(i)) else {
        if drawing {
            let frame = frame_of(app, rect);
            ui.painter().with_clip_rect(rect).rect_stroke(frame, 0.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
        }
        return;
    };
    let frame = frame_of(app, rect);
    paint(ui, frame, region, rect);
}
