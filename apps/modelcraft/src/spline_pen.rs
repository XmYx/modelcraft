//! The pen tool and point editing for splines.
//!
//! With a spline selected its points show in the viewport (squares), and its Bezier handles
//! (dots on lines) for the selected points. Drag a point or a handle to move it, click to select
//! (Shift adds), double-click the curve to insert a point, Delete removes the selected points.
//! The pen tool adds a point with each click and pulls out a smooth handle when the click is
//! dragged; clicking the first point of a segment with at least three points closes it, Enter
//! ends the segment, Backspace takes the last point back, Escape or a right click stops.
//!
//! Dragging across empty space draws a box that selects the points inside it (Shift adds to the
//! selection, Ctrl takes away); Select All, None and Invert Points and Move Points by Numbers are
//! in the Spline menu and the command palette.
//!
//! New and dragged points snap: to the points of other splines and to the vertices, edges and
//! surfaces of other objects, as View ▸ Snapping and Axes chooses (Snap to Vertices covers spline
//! points), else to the grid of the move step while Snap is on (Ctrl turns it the other way for
//! one drag or click).
//!
//! Every change is a `spline edit` command, so it is undoable, journaled and scriptable. The
//! pointer is never the only way: Properties lists the points with numeric fields, buttons add,
//! insert and delete them, and a combo sets the handle mode.

use std::sync::Arc;

use egui::{Pos2, Rect, Stroke};
use glam::{Mat4, Vec3};
use modelcraft_engine::curves::{CurveKind, HandleMode, Knot, KnotRef, Side, Spline, SplineEdit};
use modelcraft_engine::scene::snap::{self, SnapHit};
use modelcraft_engine::scene::splines::SplineSource;
use modelcraft_engine::scene::{ObjectId, ObjectKind, Scene};
use modelcraft_engine::{Command, SplineCommand};
use modelcraft_render::{Camera, ViewPreset};

use crate::app::ModelApp;
use crate::theme;

/// How near (in points on screen) the pointer must be to pick a point or a handle.
const POINT_REACH: f32 = 9.0;
/// How near to the first point a click closes the segment.
const CLOSE_REACH: f32 = 10.0;
/// A pen press moved further than this (in points) before release pulls out a handle.
const HANDLE_DRAG: f32 = 4.0;
/// Most points whose handles are drawn when none is selected.
const HANDLES_FOR_ALL: usize = 200;
/// Most points drawn as squares (past this many, the rest are drawn as handles only).
const MAX_MARKS: usize = 20_000;
/// How near (in points on screen) a point of another spline must be to snap to it.
const SNAP_REACH: f32 = 12.0;
/// Most points of other splines looked at for a snap.
const MAX_SNAP_POINTS: usize = 200_000;

/// What the pen is doing.
pub struct Pen {
    /// The spline being drawn (made on the first click when there is none).
    pub target: Option<ObjectId>,
    /// The segment being drawn; none: the next click starts a new one.
    pub segment: Option<usize>,
    press: Option<Press>,
}

struct Press {
    view: usize,
    at: Pos2,
}

/// A grabbed point or handle being moved: the scene as it was and where the grab began.
struct Drag {
    view: usize,
    object: ObjectId,
    what: Grab,
    base: Box<Scene>,
    /// The plane facing the camera through the grabbed point (world), and where the pointer's ray
    /// met it at the start.
    plane: (Vec3, Vec3),
    start: Vec3,
    /// The length of the undo history when the grab began: a change since then means the preview
    /// is no longer on top of the scene it was made from.
    undo_len: usize,
    /// Grid snapping for this drag (the Snap toggle, turned the other way by Ctrl).
    grid: bool,
}

/// A box being drawn across the view to select points: the view and where the drag began.
struct BoxSelect {
    view: usize,
    from: Pos2,
}

/// How a box changes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxMode {
    Replace,
    Add,
    Remove,
}

enum Grab {
    Knots(Vec<KnotRef>),
    Handle(KnotRef, Side),
}

/// Pointer state of the spline tools; kept in the app.
pub struct SplineUi {
    pub pen: Option<Pen>,
    /// The selected points of `owner`.
    pub selected: Vec<KnotRef>,
    /// The segment Properties lists.
    pub segment: usize,
    /// How big a chamfer or fillet is (scene units).
    pub corner: f32,
    /// How far Offset moves a curve and how wide Outline makes it (scene units).
    pub offset: f32,
    /// Move Points by Numbers: the offset typed, while the window is open.
    pub move_by: Option<MoveWindow>,
    owner: Option<ObjectId>,
    drag: Option<Drag>,
    boxing: Option<BoxSelect>,
}

/// The Move Points by Numbers window.
pub struct MoveWindow {
    pub by: Vec3,
    pub focus_pending: bool,
}

impl Default for SplineUi {
    fn default() -> Self {
        SplineUi { pen: None, selected: Vec::new(), segment: 0, corner: 0.2, offset: 0.1, move_by: None, owner: None, drag: None, boxing: None }
    }
}

impl SplineUi {
    pub fn pen_on(&self) -> bool {
        self.pen.is_some()
    }
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Knot(KnotRef),
    Handle(KnotRef, Side),
    /// The curve itself: segment and parameter.
    Curve(usize, f32),
}

// ---------------------------------------------------------------- helpers

pub(crate) fn spline_of(app: &mut ModelApp, id: ObjectId) -> Option<Arc<Spline>> {
    Some(app.doc.eval.spline(&app.doc.scene, id)?.spline.clone())
}

/// The selected object when it is a spline.
pub fn active_spline(app: &ModelApp) -> Option<ObjectId> {
    app.active().filter(|id| app.doc.scene.is_spline(*id))
}

/// Forget the selected points when another object is active.
fn sync_owner(app: &mut ModelApp) {
    let now = active_spline(app);
    if app.spline.owner != now {
        app.spline.owner = now;
        app.spline.selected.clear();
        app.spline.segment = 0;
        app.spline.boxing = None;
        cancel_drag(app);
    }
    // Points that no longer exist (undo, removal) drop out of the selection.
    if let Some(id) = now
        && let Some(s) = spline_of(app, id)
    {
        app.spline.selected.retain(|k| s.segments.get(k.segment).is_some_and(|g| k.knot < g.knots.len()));
        app.spline.segment = app.spline.segment.min(s.segments.len().saturating_sub(1));
    }
}

fn ray_plane(cam: &Camera, rect: Rect, at: Pos2, plane: (Vec3, Vec3)) -> Option<Vec3> {
    let ray = crate::viewport::world_ray(cam, rect, at);
    let denom = ray.dir.dot(plane.1);
    if denom.abs() < 1e-6 {
        return None;
    }
    let t = (plane.0 - ray.origin).dot(plane.1) / denom;
    let p = ray.origin + ray.dir * t;
    (t > 0.0 && p.is_finite()).then_some(p)
}

/// The plane the pen draws on: through `anchor`, across the view's direction in a straight view
/// and the ground in the perspective view.
fn pen_plane(preset: ViewPreset, anchor: Vec3) -> (Vec3, Vec3) {
    let normal = match preset {
        ViewPreset::Front | ViewPreset::Back => Vec3::Z,
        ViewPreset::Right | ViewPreset::Left => Vec3::X,
        ViewPreset::Top | ViewPreset::Bottom | ViewPreset::Perspective => Vec3::Y,
    };
    (anchor, normal)
}

fn world_of(app: &ModelApp, id: ObjectId) -> Mat4 {
    app.doc.scene.world_matrix(id)
}

fn screen(cam: &Camera, rect: Rect, w: Mat4, p: Vec3) -> Option<Pos2> {
    crate::viewport::to_screen(cam, rect, w.transform_point3(p))
}

// ---------------------------------------------------------------- picking

/// The point, handle or curve under `at` for the active spline. Handles of selected points (or of
/// every point of a small spline) come first, then points, then the curve.
pub fn pick(app: &mut ModelApp, view: usize, rect: Rect, at: Pos2) -> Option<Hit> {
    let id = active_spline(app)?;
    let spline = spline_of(app, id)?;
    let cam = app.views.get(view)?.camera;
    let w = world_of(app, id);
    let few = spline.knot_count() <= HANDLES_FOR_ALL;
    let mut best: Option<(f32, Hit)> = None;
    let mut consider = |d: f32, h: Hit, bias: f32| {
        if d <= POINT_REACH && best.is_none_or(|(b, _)| d - bias < b) {
            best = Some((d - bias, h));
        }
    };
    for (si, seg) in spline.segments.iter().enumerate() {
        let handles = seg.effective_handles();
        for (ki, k) in seg.knots.iter().enumerate() {
            let r = KnotRef { segment: si, knot: ki };
            if let Some(p) = screen(&cam, rect, w, k.pos) {
                consider(p.distance(at), Hit::Knot(r), 2.0);
            }
            if seg.kind == CurveKind::Bezier && (few || app.spline.selected.contains(&r)) {
                let (hin, hout) = handles.get(ki).copied().unwrap_or_default();
                for (side, off) in [(Side::In, hin), (Side::Out, hout)] {
                    if off.length_squared() > 1e-12
                        && let Some(p) = screen(&cam, rect, w, k.pos + off)
                    {
                        consider(p.distance(at), Hit::Handle(r, side), 0.0);
                    }
                }
            }
        }
    }
    if best.is_some() {
        return best.map(|(_, h)| h);
    }
    // The curve: the nearest point of any segment within reach on screen.
    let mut curve: Option<(f32, Hit)> = None;
    for (si, seg) in spline.segments.iter().enumerate() {
        let pieces = seg.pieces();
        for (pi, piece) in pieces.iter().enumerate() {
            let mut prev: Option<(Pos2, f32)> = None;
            for s in 0..=12 {
                let t = s as f32 / 12.0;
                let p = modelcraft_engine::curves::eval_piece(piece, t);
                let Some(sp) = screen(&cam, rect, w, p) else {
                    prev = None;
                    continue;
                };
                if let Some((q, tq)) = prev {
                    let ab = sp - q;
                    let f = ((at - q).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                    let d = (q + ab * f).distance(at);
                    if d <= POINT_REACH * 0.8 && curve.is_none_or(|(b, _)| d < b) {
                        curve = Some((d, Hit::Curve(si, pi as f32 + tq + (t - tq) * f)));
                    }
                }
                prev = Some((sp, t));
            }
        }
    }
    curve.map(|(_, h)| h)
}

// ---------------------------------------------------------------- selecting, deleting, inserting

pub fn select_knot(app: &mut ModelApp, k: KnotRef, add: bool) {
    let sel = &mut app.spline.selected;
    if add {
        match sel.iter().position(|s| *s == k) {
            Some(p) => {
                sel.remove(p);
            }
            None => sel.push(k),
        }
    } else {
        *sel = vec![k];
    }
    app.spline.segment = k.segment;
}

/// Every point of the active spline.
fn all_knots(app: &mut ModelApp) -> Vec<KnotRef> {
    let Some(id) = active_spline(app) else { return Vec::new() };
    let Some(s) = spline_of(app, id) else { return Vec::new() };
    s.segments.iter().enumerate().flat_map(|(si, g)| (0..g.knots.len()).map(move |ki| KnotRef { segment: si, knot: ki })).collect()
}

/// Change the selection by a box's points.
pub fn apply_box(selected: &mut Vec<KnotRef>, inside: &[KnotRef], mode: BoxMode) {
    match mode {
        BoxMode::Replace => *selected = inside.to_vec(),
        BoxMode::Add => {
            for k in inside {
                if !selected.contains(k) {
                    selected.push(*k);
                }
            }
        }
        BoxMode::Remove => selected.retain(|k| !inside.contains(k)),
    }
}

/// Which points to select: all, none, or the ones not selected now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    All,
    None,
    Invert,
}

/// Select all, none or the other points of the active spline, and say how many are selected.
pub fn select_points(app: &mut ModelApp, which: Which) {
    sync_owner(app);
    if active_spline(app).is_none() {
        app.status = tl!("Select a spline first");
        return;
    }
    let all = all_knots(app);
    app.spline.selected = match which {
        Which::All => all,
        Which::None => Vec::new(),
        Which::Invert => all.into_iter().filter(|k| !app.spline.selected.contains(k)).collect(),
    };
    if let Some(k) = app.spline.selected.first() {
        app.spline.segment = k.segment;
    }
    app.status = crate::tlf!("{count} points selected", count = app.spline.selected.len());
}

/// Move the selected points of the active spline by `by` (in the spline's own space): one undo step.
pub fn move_points(app: &mut ModelApp, by: Vec3) -> bool {
    sync_owner(app);
    let Some(id) = active_spline(app) else {
        app.status = tl!("Select a spline first");
        return false;
    };
    if app.spline.selected.is_empty() {
        app.status = tl!("Select the points to move first");
        return false;
    }
    if !by.is_finite() || by.length_squared() < 1e-14 {
        app.status = tl!("Nothing to move: the offset is zero");
        return false;
    }
    let knots = app.spline.selected.clone();
    app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::Translate { knots, by } }))
}

/// Delete the selected points of the active spline. Returns whether there was anything to delete
/// (so Delete falls through to deleting objects when no point is selected).
pub fn delete_points(app: &mut ModelApp) -> bool {
    sync_owner(app);
    let Some(id) = active_spline(app) else { return false };
    if app.spline.selected.is_empty() {
        return false;
    }
    let knots = std::mem::take(&mut app.spline.selected);
    app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::Remove { knots } }));
    true
}

/// Insert a point on the curve at the segment and parameter.
pub fn insert_point(app: &mut ModelApp, id: ObjectId, segment: usize, u: f32) {
    if app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::Insert { segment, u } })) {
        // The new point is the one after the piece's start.
        let knot = (u.floor() as usize + 1).min(spline_of(app, id).and_then(|s| s.segments.get(segment).map(|g| g.knots.len().saturating_sub(1))).unwrap_or(0));
        app.spline.selected = vec![KnotRef { segment, knot }];
    }
}

// ---------------------------------------------------------------- snapping

/// The points of every other spline in view, in world space (at most [`MAX_SNAP_POINTS`]).
fn other_spline_points(app: &mut ModelApp, skip: ObjectId) -> Vec<Vec3> {
    let ids: Vec<ObjectId> = app.doc.scene.objects().iter().map(|o| o.id).filter(|id| *id != skip).collect();
    let mut out = Vec::new();
    for id in ids {
        if !app.doc.scene.is_spline(id) || !app.doc.scene.visible(id) {
            continue;
        }
        let Some(s) = spline_of(app, id) else { continue };
        let w = world_of(app, id);
        for k in s.segments.iter().flat_map(|g| g.knots.iter()) {
            if out.len() >= MAX_SNAP_POINTS {
                return out;
            }
            out.push(w.transform_point3(k.pos));
        }
    }
    out
}

/// Where a point the pointer puts at `world` (under `at`) lands: on a point of another spline,
/// on a vertex, edge or surface of another object (the targets of View ▸ Snapping and Axes; Snap
/// to Vertices covers spline points), else on the grid of the move step when `grid` is on. `keep`
/// is the axis the drawing plane faces, left as it is by the grid. The hit (for the marker) is
/// returned with the point.
#[allow(clippy::too_many_arguments)]
fn snap_point(app: &mut ModelApp, view: usize, rect: Rect, at: Pos2, world: Vec3, keep: Option<Vec3>, grid: bool, skip: ObjectId) -> (Vec3, Option<SnapHit>) {
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return (world, None) };
    let targets = app.snaps.targets;
    if targets.vertex {
        let pts = other_spline_points(app, skip);
        let project = |p: Vec3| crate::viewport::to_screen(&cam, rect, p).map(|s| glam::Vec2::new(s.x, s.y));
        if let Some(h) = snap::nearest_point(&pts, &project, glam::Vec2::new(at.x, at.y), SNAP_REACH) {
            return (h.point, Some(h));
        }
    }
    if let Some(h) = crate::snap_ui::geometry_snap(app, targets, &[skip], &cam, rect, at)
        && h.point.is_finite()
    {
        return (h.point, Some(h));
    }
    if grid {
        return (snap::to_grid(world, app.snap_steps.0, keep), None);
    }
    (world, None)
}

// ---------------------------------------------------------------- moving

fn begin_drag(app: &mut ModelApp, view: usize, rect: Rect, at: Pos2, hit: Hit, add: bool, grid: bool) -> bool {
    let Some(id) = active_spline(app) else { return false };
    let Some(spline) = spline_of(app, id) else { return false };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return false };
    let w = world_of(app, id);
    let (what, grab_local) = match hit {
        Hit::Knot(k) => {
            if !app.spline.selected.contains(&k) {
                select_knot(app, k, add);
            }
            let Some(p) = spline.segments.get(k.segment).and_then(|s| s.knots.get(k.knot)).map(|n| n.pos) else { return false };
            (Grab::Knots(app.spline.selected.clone()), p)
        }
        Hit::Handle(k, side) => {
            let Some(seg) = spline.segments.get(k.segment) else { return false };
            let Some(kn) = seg.knots.get(k.knot) else { return false };
            let (hin, hout) = seg.effective_handles().get(k.knot).copied().unwrap_or_default();
            (Grab::Handle(k, side), kn.pos + if side == Side::In { hin } else { hout })
        }
        Hit::Curve(..) => return false,
    };
    let origin = w.transform_point3(grab_local);
    let plane = (origin, cam.back());
    let Some(start) = ray_plane(&cam, rect, at, plane) else { return false };
    app.spline.drag = Some(Drag { view, object: id, what, base: Box::new(app.doc.scene.clone()), plane, start, undo_len: app.doc.undo.len(), grid });
    true
}

/// Where the grabbed point is with the pointer at `at` (world space), snapped when the grab is of
/// points: `None` when the pointer's ray misses the plane.
fn drag_target(app: &mut ModelApp, d: &Drag, rect: Rect, at: Pos2) -> Option<Vec3> {
    let cam = app.views.get(d.view)?.camera;
    let now = ray_plane(&cam, rect, at, d.plane)?;
    app.snaps.hint = None;
    if !matches!(d.what, Grab::Knots(_)) {
        return Some(now);
    }
    // The grabbed point starts at the plane's origin.
    let moved = d.plane.0 + (now - d.start);
    let (p, hit) = snap_point(app, d.view, rect, at, moved, None, d.grid, d.object);
    app.snaps.hint = hit;
    Some(d.start + (p - d.plane.0))
}

/// The edit a drag stands for with the grabbed point's pointer position at `now` (world space).
fn drag_edit(d: &Drag, now: Vec3, spline: &Spline) -> Option<SplineEdit> {
    let w = d.base.world_matrix(d.object);
    let inv = w.inverse();
    if !inv.is_finite() {
        return None;
    }
    match &d.what {
        Grab::Knots(k) => Some(SplineEdit::Translate { knots: k.clone(), by: inv.transform_vector3(now - d.start) }),
        Grab::Handle(k, side) => {
            let seg = spline.segments.get(k.segment)?;
            let kn = seg.knots.get(k.knot)?;
            let target = inv.transform_point3(now);
            Some(SplineEdit::SetHandle { at: *k, side: *side, offset: target - kn.pos })
        }
    }
}

/// Abandon a drag: the scene goes back to what it was before the grab (the preview was never a
/// command, so nothing else knows about it). When something else has changed the document since
/// (a command ran), the scene is left alone: the preview is gone with the command's own snapshot.
pub fn cancel_drag(app: &mut ModelApp) {
    let Some(d) = app.spline.drag.take() else { return };
    app.snaps.hint = None;
    if app.doc.undo.len() == d.undo_len {
        app.doc.scene = *d.base;
    }
}

/// Show the drag as a preview on the scene (no undo step).
fn preview_drag(app: &mut ModelApp, rect: Rect, at: Pos2) {
    let Some(d) = app.spline.drag.take() else { return };
    let base_spline = match d.base.get(d.object).map(|o| &o.kind) {
        Some(ObjectKind::Spline { source, .. }) => source.spline(),
        _ => {
            return;
        }
    };
    if let Some(edit) = drag_target(app, &d, rect, at).and_then(|now| drag_edit(&d, now, &base_spline)) {
        let mut moved = (*base_spline).clone();
        if moved.apply(&edit).is_ok() {
            let mut scene = (*d.base).clone();
            if let Ok(o) = scene.edit(d.object)
                && let ObjectKind::Spline { source, .. } = &mut o.kind
            {
                *source = SplineSource::Curve { spline: Arc::new(moved) };
            }
            app.doc.scene = scene;
        }
    }
    app.spline.drag = Some(d);
}

fn finish_drag(app: &mut ModelApp, rect: Rect, at: Pos2) {
    let Some(d) = app.spline.drag.take() else { return };
    let base_spline = match d.base.get(d.object).map(|o| &o.kind) {
        Some(ObjectKind::Spline { source, .. }) => source.spline(),
        _ => return,
    };
    let edit = drag_target(app, &d, rect, at).and_then(|now| drag_edit(&d, now, &base_spline));
    app.snaps.hint = None;
    if app.doc.undo.len() != d.undo_len {
        return;
    }
    app.doc.scene = *d.base;
    if let Some(edit) = edit
        && edit_changes(&edit)
    {
        app.run(Command::Spline(SplineCommand::Edit { id: d.object, edit }));
    }
}

fn edit_changes(e: &SplineEdit) -> bool {
    match e {
        SplineEdit::Translate { by, .. } => by.length_squared() > 1e-14,
        _ => true,
    }
}

// ---------------------------------------------------------------- the pen

/// Switch the pen on or off. The pen adds to the selected spline when it has its own points, and
/// starts a new spline otherwise.
pub fn toggle_pen(app: &mut ModelApp) {
    if app.spline.pen.take().is_some() {
        app.status = tl!("Pen off");
        return;
    }
    let target =
        active_spline(app).filter(|id| matches!(app.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Spline { source: SplineSource::Curve { .. }, .. })));
    let segment = target.and_then(|id| {
        let s = spline_of(app, id)?;
        let last = s.segments.len().checked_sub(1)?;
        (!s.segments[last].closed).then_some(last)
    });
    app.spline.pen = Some(Pen { target, segment, press: None });
    app.status = tl!("Pen: click to add points, drag to pull a handle, Enter ends the curve, click the first point to close it, Escape stops.");
}

/// Add the point a pen click made: `press` where the button went down, `release` where it came up.
/// Returns whether a point was added (or a segment closed).
pub fn pen_place(app: &mut ModelApp, view: usize, rect: Rect, press: Pos2, release: Pos2, grid: bool) -> bool {
    let Some(pen) = &app.spline.pen else { return false };
    let (mut target, mut segment) = (pen.target, pen.segment);
    let Some((cam, preset)) = app.views.get(view).map(|v| (v.camera, v.preset)) else { return false };
    // The spline to draw into: made on the first click.
    if target.is_none() {
        if !app.run(Command::Spline(SplineCommand::Add { kind: "empty".into(), parent: None, name: None })) {
            return false;
        }
        target = app.selection.first().copied();
        segment = None;
    }
    let Some(id) = target.filter(|id| app.doc.scene.is_spline(*id)) else {
        app.spline.pen = None;
        return false;
    };
    let Some(spline) = spline_of(app, id) else { return false };
    // An undo or a delete may have taken the curve being drawn away: start another then.
    let segment = segment.filter(|s| spline.segments.get(*s).is_some_and(|g| !g.closed));
    let w = world_of(app, id);
    let inv = w.inverse();
    let last =
        segment.and_then(|s| spline.segments.get(s)).and_then(|s| s.knots.last()).map_or_else(|| w.transform_point3(Vec3::ZERO), |k| w.transform_point3(k.pos));
    let plane = pen_plane(preset, last);
    let (Some(p0), Some(p1)) = (ray_plane(&cam, rect, press, plane), ray_plane(&cam, rect, release, plane)) else {
        app.status = tl!("The pen cannot reach the drawing plane from this angle; turn the view");
        return false;
    };
    // Clicking the first point of the segment closes it.
    if let Some(si) = segment
        && let Some(seg) = spline.segments.get(si)
        && seg.knots.len() >= 3
        && let Some(first) = seg.knots.first()
        && let Some(sp) = screen(&cam, rect, w, first.pos)
        && sp.distance(press) <= CLOSE_REACH
    {
        let ok = app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::SetClosed { segment: si, closed: true } }));
        if let Some(pen) = &mut app.spline.pen {
            pen.target = Some(id);
            pen.segment = None;
        }
        return ok;
    }
    // The new point snaps; a pulled handle keeps its own direction and length.
    let (p0s, _) = snap_point(app, view, rect, press, p0, Some(plane.1), grid, id);
    app.snaps.hint = None;
    let p1 = p1 + (p0s - p0);
    let p0 = p0s;
    let local = inv.transform_point3(p0);
    if !local.is_finite() {
        app.status = tl!("The spline's transform cannot take a point there");
        return false;
    }
    let knot = if press.distance(release) > HANDLE_DRAG {
        let h = inv.transform_vector3(p1 - p0);
        Knot { pos: local, tan_in: -h, tan_out: h, mode: HandleMode::Mirrored }
    } else {
        Knot::new(local)
    };
    let seg_index = segment.unwrap_or(spline.segments.len());
    let ok = app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::Append { segment: seg_index, knot, kind: CurveKind::Bezier } }));
    if ok {
        app.selection = vec![id];
        app.spline.selected = vec![KnotRef { segment: seg_index, knot: spline.segments.get(seg_index).map_or(0, |s| s.knots.len()) }];
        app.spline.owner = Some(id);
        if let Some(pen) = &mut app.spline.pen {
            pen.target = Some(id);
            pen.segment = Some(seg_index);
        }
    }
    ok
}

/// Take back the last point the pen added.
pub fn pen_undo_point(app: &mut ModelApp) {
    let Some(pen) = &app.spline.pen else { return };
    let (Some(id), Some(si)) = (pen.target, pen.segment) else { return };
    let Some(spline) = spline_of(app, id) else { return };
    let Some(n) = spline.segments.get(si).map(|s| s.knots.len()) else { return };
    if n == 0 {
        return;
    }
    if app.run(Command::Spline(SplineCommand::Edit { id, edit: SplineEdit::Remove { knots: vec![KnotRef { segment: si, knot: n - 1 }] } }))
        && n == 1
        && let Some(pen) = &mut app.spline.pen
    {
        pen.segment = None;
    }
}

/// End the curve being drawn: the next click starts another segment.
pub fn pen_end_segment(app: &mut ModelApp) {
    if let Some(pen) = &mut app.spline.pen {
        pen.segment = None;
    }
}

// ---------------------------------------------------------------- input

/// The pen's keys, taken before the shortcuts so that Escape stops it instead of clearing the
/// selection: Escape stops, Enter ends the curve, Backspace takes the last point back. Returns
/// whether a key was used.
pub fn keys(app: &mut ModelApp, ctx: &egui::Context) -> bool {
    let pressed = |k: egui::Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    // Escape in the middle of a drag cancels just the drag.
    if app.spline.drag.is_some() && pressed(egui::Key::Escape) {
        cancel_drag(app);
        app.status = tl!("Move cancelled");
        return true;
    }
    if app.spline.boxing.is_some() && pressed(egui::Key::Escape) {
        app.spline.boxing = None;
        return true;
    }
    if app.spline.move_by.is_some() && pressed(egui::Key::Escape) {
        app.spline.move_by = None;
        app.status = tl!("Cancelled");
        return true;
    }
    if app.spline.pen.is_none() || ctx.text_edit_focused() {
        return false;
    }
    // Enter and Backspace belong to a focused control; the pen takes them only from the viewport.
    let on_viewport = ctx.memory(|m| m.focused()).is_none_or(|f| (0..4usize).any(|i| f == egui::Id::unique(("viewport", i))));
    if pressed(egui::Key::Escape) {
        app.spline.pen = None;
        app.status = tl!("Pen off");
        return true;
    }
    if on_viewport && pressed(egui::Key::Enter) {
        pen_end_segment(app);
        app.status = tl!("Curve ended; the next click starts another");
        return true;
    }
    if on_viewport && pressed(egui::Key::Backspace) {
        pen_undo_point(app);
        return true;
    }
    false
}

/// Pointer and keyboard input of the spline tools. Returns `true` when they took it.
pub fn input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    sync_owner(app);
    if app.spline.pen.is_some() {
        return pen_input(app, ui, resp, view, rect);
    }
    if active_spline(app).is_none() {
        return false;
    }
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command));
    let grid = app.snap != ctrl;
    let pointer = resp.interact_pointer_pos().or_else(|| resp.hover_pos());
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        let start = at - resp.drag_delta();
        match pick(app, view, rect, start) {
            Some(hit @ (Hit::Knot(_) | Hit::Handle(..))) => {
                if begin_drag(app, view, rect, start, hit, shift, grid) {
                    return true;
                }
            }
            // Across empty space (or along the curve): a box selecting points.
            _ => {
                if editable_points(app) {
                    app.spline.boxing = Some(BoxSelect { view, from: start });
                    return true;
                }
            }
        }
    }
    if let Some(b) = app.spline.boxing.as_ref().filter(|b| b.view == view) {
        if resp.drag_stopped() {
            let from = b.from;
            app.spline.boxing = None;
            if let Some(to) = pointer {
                let mode = if ctrl {
                    BoxMode::Remove
                } else if shift {
                    BoxMode::Add
                } else {
                    BoxMode::Replace
                };
                box_select(app, view, rect, Rect::from_two_pos(from, to), mode);
            }
        }
        return true;
    }
    if app.spline.drag.as_ref().is_some_and(|d| d.view == view) {
        if let Some(at) = pointer {
            if resp.drag_stopped() {
                finish_drag(app, rect, at);
            } else {
                preview_drag(app, rect, at);
            }
        }
        return true;
    }
    if resp.double_clicked()
        && let Some(at) = resp.interact_pointer_pos()
        && let Some(Hit::Curve(seg, u)) = pick(app, view, rect, at)
        && let Some(id) = active_spline(app)
    {
        insert_point(app, id, seg, u);
        return true;
    }
    if resp.clicked_by(egui::PointerButton::Primary)
        && let Some(at) = resp.interact_pointer_pos()
    {
        match pick(app, view, rect, at) {
            Some(Hit::Knot(k)) => {
                select_knot(app, k, shift);
                return true;
            }
            Some(Hit::Handle(..)) => return true,
            _ => {
                if !shift {
                    app.spline.selected.clear();
                }
            }
        }
    }
    false
}

/// Whether the active spline has points of its own to select (a primitive's are made by its settings).
fn editable_points(app: &mut ModelApp) -> bool {
    let Some(id) = active_spline(app) else { return false };
    matches!(app.doc.scene.get(id).map(|o| &o.kind), Some(ObjectKind::Spline { source: SplineSource::Curve { .. }, .. }))
        && spline_of(app, id).is_some_and(|s| s.knot_count() > 0)
}

/// Select the active spline's points inside `sel` (screen points).
pub fn box_select(app: &mut ModelApp, view: usize, rect: Rect, sel: Rect, mode: BoxMode) {
    let Some(id) = active_spline(app) else { return };
    let Some(spline) = spline_of(app, id) else { return };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let w = world_of(app, id);
    let mut inside = Vec::new();
    for (si, seg) in spline.segments.iter().enumerate() {
        for (ki, k) in seg.knots.iter().enumerate() {
            if screen(&cam, rect, w, k.pos).is_some_and(|p| sel.contains(p)) {
                inside.push(KnotRef { segment: si, knot: ki });
            }
        }
    }
    apply_box(&mut app.spline.selected, &inside, mode);
    if let Some(k) = app.spline.selected.first() {
        app.spline.segment = k.segment;
    }
    app.status = crate::tlf!("{count} points selected", count = app.spline.selected.len());
}

fn pen_input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, view: usize, rect: Rect) -> bool {
    let (pressed, released, pos, ctrl) =
        ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.interact_pos(), i.modifiers.command));
    let grid = app.snap != ctrl;
    if resp.clicked_by(egui::PointerButton::Secondary) {
        app.spline.pen = None;
        app.status = tl!("Pen off");
        return true;
    }
    if pressed
        && resp.hovered()
        && let Some(at) = pos
        && let Some(pen) = &mut app.spline.pen
    {
        pen.press = Some(Press { view, at });
    }
    if released
        && let Some(release) = pos
        && let Some(pen) = &mut app.spline.pen
        && let Some(p) = pen.press.take_if(|p| p.view == view)
    {
        pen_place(app, view, rect, p.at, release, grid);
    } else if resp.hovered()
        && let Some(at) = resp.hover_pos()
        && let Some(id) = app.spline.pen.as_ref().and_then(|p| p.target)
        && app.snaps.targets.any()
    {
        // The marker shows where a click would snap.
        let any = Vec3::ZERO;
        app.snaps.hint = snap_point(app, view, rect, at, any, None, false, id).1;
    }
    true
}

// ---------------------------------------------------------------- overlay

/// Points, handles and the pen's rubber band over the viewport.
pub fn overlay(app: &mut ModelApp, painter: &egui::Painter, view: usize, rect: Rect) {
    let Some(id) = active_spline(app) else { return };
    let Some(spline) = spline_of(app, id) else { return };
    let Some(cam) = app.views.get(view).map(|v| v.camera) else { return };
    let w = world_of(app, id);
    let few = spline.knot_count() <= HANDLES_FOR_ALL;
    let mut drawn = 0usize;
    for (si, seg) in spline.segments.iter().enumerate() {
        let handles = seg.effective_handles();
        for (ki, k) in seg.knots.iter().enumerate() {
            let r = KnotRef { segment: si, knot: ki };
            let selected = app.spline.selected.contains(&r);
            let Some(p) = screen(&cam, rect, w, k.pos) else { continue };
            if seg.kind == CurveKind::Bezier && (selected || few) {
                let (hin, hout) = handles.get(ki).copied().unwrap_or_default();
                for off in [hin, hout] {
                    if off.length_squared() > 1e-12
                        && let Some(q) = screen(&cam, rect, w, k.pos + off)
                    {
                        let c = if selected { theme::select() } else { theme::text_dim() };
                        painter.line_segment([p, q], Stroke::new(1.0, c.gamma_multiply(0.7)));
                        painter.circle_filled(q, 3.0, c);
                    }
                }
            }
            drawn += 1;
            if drawn > MAX_MARKS {
                continue;
            }
            let half = if selected { 4.5 } else { 3.5 };
            let r = Rect::from_center_size(p, egui::vec2(half * 2.0, half * 2.0));
            if selected {
                painter.rect_filled(r, 0.0, theme::select());
            } else {
                painter.rect_filled(r, 0.0, egui::Color32::from_rgb(30, 32, 35));
                painter.rect_stroke(r, 0.0, Stroke::new(1.2, egui::Color32::from_rgb(220, 225, 230)), egui::StrokeKind::Inside);
            }
        }
        // A B-spline's control polygon: the knots are not on the curve.
        if seg.kind == CurveKind::BSpline {
            let pts: Vec<Pos2> = seg.knots.iter().filter_map(|k| screen(&cam, rect, w, k.pos)).collect();
            let mut line = pts.clone();
            if seg.closed
                && let Some(f) = pts.first()
            {
                line.push(*f);
            }
            painter.add(egui::Shape::line(line, Stroke::new(1.0, theme::text_dim().gamma_multiply(0.6))));
        }
    }
    // The selection box.
    if let Some(b) = app.spline.boxing.as_ref().filter(|b| b.view == view)
        && let Some(now) = painter.ctx().input(|i| i.pointer.hover_pos())
    {
        let r = Rect::from_two_pos(b.from, now);
        painter.rect_filled(r, 0.0, theme::select().gamma_multiply(0.12));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, theme::select()), egui::StrokeKind::Inside);
    }
    // The pen: the handle being pulled and the line to the pointer.
    if let Some(pen) = &app.spline.pen
        && let Some(press) = pen.press.as_ref().filter(|p| p.view == view)
        && let Some(now) = painter.ctx().input(|i| i.pointer.hover_pos())
        && press.at.distance(now) > HANDLE_DRAG
    {
        painter.line_segment([press.at, now], Stroke::new(1.0, theme::accent()));
        painter.circle_filled(now, 3.0, theme::accent());
        let mirrored = press.at + (press.at - now);
        painter.circle_filled(mirrored, 3.0, theme::accent().gamma_multiply(0.7));
    }
}
