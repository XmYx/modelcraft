//! Brushes that add geometry while sculpting (`Command::SculptInsert`, `Command::SculptTube`).
//!
//! The Insert Part tool stands a copy of a part on the surface where it is clicked, its up
//! direction along the surface normal; dragging from that point sizes it. The Tube tool lays a
//! tube along a stroke drawn over the surface, as thick as the brush (thinner with less pen
//! pressure). Both follow the brush's symmetry and make one undo step.
//!
//! Without a pointer: Insert Part by Numbers places the part where the middle of the active view
//! meets the surface (or at the last picked point), and Tube along Selected Spline lays the tube
//! along a spline object.

use egui::{Pos2, Rect, RichText, Stroke};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::sculpt::insert::{MAX_TUBE_POINTS, MAX_TUBE_SEGMENTS, MIN_TUBE_SEGMENTS, PartShape, Placement, TubeSpec};
use modelcraft_engine::sculpt_insert::InsertPart;

use crate::app::ModelApp;
use crate::theme;

pub fn shape_label(s: PartShape) -> String {
    match s {
        PartShape::Sphere => tl!("Sphere"),
        PartShape::Cube => tl!("Cube"),
        PartShape::Cylinder => tl!("Cylinder"),
        PartShape::Torus => tl!("Torus"),
        PartShape::Ring => tl!("Ring"),
    }
}

/// Where Insert Part by Numbers puts the part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum At {
    /// Where the middle of the active view meets the surface.
    #[default]
    ViewCentre,
    /// The point last clicked on the surface with the Insert Part or Tube tool.
    Picked,
}

/// Insert Part by Numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dialog {
    pub at: At,
    focused: bool,
}

/// An Insert Part drag: where it began on the surface, and the size the drag gives.
struct Drag {
    view: usize,
    start: Pos2,
    point: Vec3,
    normal: Vec3,
    /// Object units per screen pixel at the point.
    per_px: f32,
    size: Option<f32>,
}

/// A tube stroke being drawn.
struct Draw {
    view: usize,
    object: ObjectId,
    points: Vec<Vec3>,
    pressure: Vec<f32>,
    radius: f32,
}

pub struct State {
    pub part: InsertPart,
    /// The part's size (the side of the box it fits), in the object's units.
    pub size: f32,
    /// Turn about the surface normal, in degrees.
    pub turn: f32,
    /// How far the part's centre sits above the surface, in sizes.
    pub lift: f32,
    /// Corners around a tube, and whether its ends are closed.
    pub segments: u32,
    pub caps: bool,
    /// The radius of a tube along a spline, in the object's units.
    pub spline_radius: f32,
    /// The last point clicked on the surface and the normal there (object space).
    pub picked: Option<(Vec3, Vec3)>,
    pub dialog: Option<Dialog>,
    drag: Option<Drag>,
    draw: Option<Draw>,
}

impl Default for State {
    fn default() -> Self {
        State {
            part: InsertPart::Builtin(PartShape::Sphere),
            size: 0.3,
            turn: 0.0,
            lift: 0.0,
            segments: 12,
            caps: true,
            spline_radius: 0.05,
            picked: None,
            dialog: None,
            drag: None,
            draw: None,
        }
    }
}

impl State {
    /// Whether a tube stroke is being drawn.
    pub fn drawing(&self) -> bool {
        self.draw.is_some()
    }
    /// Whether an insert drag or a tube stroke is in progress.
    pub fn drag_or_draw(&self) -> bool {
        self.drag.is_some() || self.draw.is_some()
    }
}

fn named(ui: &egui::Ui, r: &egui::Response, label: String) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(label));
}

/// The mesh objects a part can be copied from (not the one being sculpted).
pub fn mesh_parts(app: &ModelApp) -> Vec<(ObjectId, String)> {
    let me = app.doc.sculpt.as_ref().map(|s| s.id);
    app.doc
        .scene
        .objects()
        .iter()
        .filter(|o| Some(o.id) != me && matches!(o.kind, ObjectKind::Mesh { .. } | ObjectKind::SmoothCage { .. }) && !app.doc.scene.is_cage_input(o.id))
        .map(|o| (o.id, o.name.clone()))
        .collect()
}

fn part_label(app: &ModelApp, p: InsertPart) -> String {
    match p {
        InsertPart::Builtin(s) => shape_label(s),
        InsertPart::Object { object } => app.doc.scene.get(object).map(|o| o.name.clone()).unwrap_or_else(|| tl!("Sphere")),
    }
}

/// The part to insert: the chosen one, or a sphere when its object is gone.
fn current_part(app: &ModelApp) -> InsertPart {
    match app.sculpt_groups.insert.part {
        InsertPart::Object { object } if app.doc.scene.get(object).is_none() => InsertPart::Builtin(PartShape::Sphere),
        p => p,
    }
}

/// The surface under a screen point of view `view`: the point and the normal facing the
/// viewer, in the sculpted object's space, and object units per pixel there.
fn surface_at(app: &ModelApp, view: usize, rect: Rect, at: Pos2) -> Option<(Vec3, Vec3, f32)> {
    let s = app.doc.sculpt.as_ref()?;
    let cam = app.views.get(view)?.camera;
    let w = app.doc.scene.world_matrix(s.id);
    let ray = crate::viewport::world_ray(&cam, rect, at).transformed(w.inverse());
    let (_, p, t) = s.mesh.raycast(ray.origin, ray.dir)?;
    let tri = s.mesh.triangles().get(t as usize)?;
    let q = |i: u32| s.mesh.positions.get(i as usize).copied().unwrap_or_default();
    let mut n = (q(tri[1]) - q(tri[0])).cross(q(tri[2]) - q(tri[0])).try_normalize()?;
    if n.dot(ray.dir) > 0.0 {
        n = -n;
    }
    let scale = w.to_scale_rotation_translation().0.abs().max_element().max(1e-6);
    let per_px = cam.world_per_pixel(w.transform_point3(p), rect.height()) / scale;
    Some((p, n, per_px))
}

/// Insert the chosen part at `point` (object space). Returns whether a step was made.
pub fn insert_at(app: &mut ModelApp, point: Vec3, normal: Vec3, size: f32) -> bool {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else { return false };
    let st = &app.sculpt_groups.insert;
    let place = Placement { point, normal, size, turn: st.turn, lift: st.lift };
    let part = current_part(app);
    let before = app.doc.undo.len();
    let ok = app.run(Command::SculptInsert { id, part, place, symmetry: app.brush.symmetry });
    if ok {
        app.status = crate::tlf!("Inserted {part}", part = part_label(app, part));
    }
    ok && app.doc.undo.len() > before
}

fn tube_from(app: &mut ModelApp, points: Vec<Vec3>, pressure: Vec<f32>, radius: f32) -> bool {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else { return false };
    let st = &app.sculpt_groups.insert;
    let tube = TubeSpec { points, pressure, radius, segments: st.segments, caps: st.caps };
    let before = app.doc.undo.len();
    let ok = app.run(Command::SculptTube { id, tube, symmetry: app.brush.symmetry });
    ok && app.doc.undo.len() > before
}

/// Insert Part by Numbers: at the middle of the active view, or at the last picked point.
pub fn insert_by_numbers(app: &mut ModelApp, at: At) -> bool {
    let size = app.sculpt_groups.insert.size;
    let spot = match at {
        At::Picked => app.sculpt_groups.insert.picked,
        At::ViewCentre => {
            let i = app.active_view;
            let rect = crate::sculpt_groups_ui::view_rect(app, i);
            rect.and_then(|r| surface_at(app, i, r, r.center())).map(|(p, n, _)| (p, n))
        }
    };
    match spot {
        Some((p, n)) => insert_at(app, p, n, size),
        None => {
            app.status = match at {
                At::Picked => tl!("Click the surface with the Insert Part or Tube tool first"),
                At::ViewCentre => tl!("The middle of the view does not meet the surface"),
            };
            false
        }
    }
}

/// Tube along Selected Spline: the first spline in the selection, in the sculpted object's space.
pub fn tube_along_spline(app: &mut ModelApp) -> bool {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else { return false };
    let Some(spline) = app.selection.iter().copied().find(|s| app.doc.scene.is_spline(*s)) else {
        app.status = tl!("Select a spline object first");
        return false;
    };
    let Some(eval) = app.doc.eval.spline(&app.doc.scene, spline) else { return false };
    let Some(line) = eval.lines.iter().find(|l| l.points.len() >= 2) else {
        app.status = tl!("The spline has no line to follow");
        return false;
    };
    let to_object = app.doc.scene.world_matrix(id).inverse() * app.doc.scene.world_matrix(spline);
    let mut points: Vec<Vec3> = line.points.iter().map(|p| to_object.transform_point3(*p)).collect();
    if line.closed
        && let Some(first) = points.first().copied()
    {
        points.push(first);
    }
    if points.len() > MAX_TUBE_POINTS {
        // Keep evenly spread points, and the last one.
        let step = points.len().div_ceil(MAX_TUBE_POINTS - 1);
        let last = points.last().copied();
        points = points.into_iter().step_by(step).collect();
        points.extend(last);
    }
    let radius = app.sculpt_groups.insert.spline_radius;
    if tube_from(app, points, Vec::new(), radius) {
        app.status = tl!("Tube along the spline");
        true
    } else {
        false
    }
}

/// The Insert Part and Tube tools' pointer input in view `i`. Always takes the pointer.
pub fn viewport_input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, i: usize, rect: Rect, tube: bool) -> bool {
    let pointer = resp.interact_pointer_pos();
    let nav = crate::viewport::is_nav(app, ui);
    let start = resp.drag_started_by(egui::PointerButton::Primary) || (resp.clicked_by(egui::PointerButton::Primary) && !tube);
    if start
        && !nav
        && app.sculpt_groups.insert.drag.is_none()
        && app.sculpt_groups.insert.draw.is_none()
        && let Some(at) = pointer
    {
        let at = if resp.clicked() { at } else { at - resp.drag_delta() };
        match surface_at(app, i, rect, at) {
            Some((p, n, per_px)) => {
                app.sculpt_groups.insert.picked = Some((p, n));
                let object = app.doc.sculpt.as_ref().map(|s| s.id).unwrap_or_default();
                let st = &mut app.sculpt_groups.insert;
                if tube {
                    let radius = (app.brush_px * per_px).max(1e-6);
                    st.draw = Some(Draw { view: i, object, points: vec![p], pressure: vec![crate::viewport::pressure(ui)], radius });
                } else {
                    st.drag = Some(Drag { view: i, start: at, point: p, normal: n, per_px, size: None });
                }
            }
            None => app.status = tl!("Start on the surface"),
        }
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let Some(at) = pointer
    {
        if let Some(d) = app.sculpt_groups.insert.drag.as_mut().filter(|d| d.view == i) {
            let px = at.distance(d.start);
            if px >= 4.0 {
                d.size = Some(2.0 * px * d.per_px);
            }
        }
        let hit = app.sculpt_groups.insert.draw.as_ref().filter(|d| d.view == i).and_then(|_| surface_at(app, i, rect, at));
        if let (Some((p, _, _)), Some(d)) = (hit, app.sculpt_groups.insert.draw.as_mut()) {
            let far = d.points.last().is_none_or(|q| q.distance(p) >= d.radius * 0.25);
            if far && d.points.len() < MAX_TUBE_POINTS {
                d.points.push(p);
                d.pressure.push(crate::viewport::pressure(ui));
            }
        }
    }
    let released = resp.drag_stopped() || resp.clicked() || !ui.input(|inp| inp.pointer.primary_down());
    if released {
        if let Some(d) = app.sculpt_groups.insert.drag.take_if(|d| d.view == i) {
            let size = d.size.unwrap_or(app.sculpt_groups.insert.size);
            if d.size.is_some() {
                app.sculpt_groups.insert.size = size;
            }
            insert_at(app, d.point, d.normal, size);
        }
        if let Some(d) = app.sculpt_groups.insert.draw.take_if(|d| d.view == i) {
            let pressure = if d.pressure.iter().all(|p| *p >= 1.0) { Vec::new() } else { d.pressure };
            let current = app.doc.sculpt.as_ref().map(|s| s.id);
            if current == Some(d.object) && d.points.len() >= 2 {
                if tube_from(app, d.points, pressure, d.radius) {
                    app.status = tl!("Tube");
                }
            } else {
                app.status = tl!("Draw a longer stroke over the surface for a tube");
            }
        }
    }
    true
}

/// Drop a drag or a tube stroke in progress. Returns whether there was one.
pub fn cancel(app: &mut ModelApp) -> bool {
    let st = &mut app.sculpt_groups.insert;
    let had = st.drag.take().is_some() | st.draw.take().is_some();
    if had {
        app.status = tl!("Cancelled");
    }
    had
}

/// The tube stroke being drawn, the size an insert drag gives, and the tube's brush circle.
pub fn overlay(app: &ModelApp, painter: &egui::Painter, i: usize, tube: bool) {
    let Some(view) = app.views.get(i) else { return };
    let rect = painter.clip_rect();
    let line = Stroke::new(1.5, theme::accent());
    let st = &app.sculpt_groups.insert;
    if let Some(d) = st.draw.as_ref().filter(|d| d.view == i) {
        let w = app.doc.scene.world_matrix(d.object);
        let pts: Vec<Pos2> = d.points.iter().filter_map(|p| crate::viewport::to_screen(&view.camera, rect, w.transform_point3(*p))).collect();
        if pts.len() > 1 {
            painter.add(egui::Shape::line(pts, line));
        }
    }
    if let Some(d) = st.drag.as_ref().filter(|d| d.view == i) {
        let r = d.size.map_or(4.0, |s| s / d.per_px * 0.5);
        painter.circle_stroke(d.start, r, line);
    }
    if tube
        && !st.drawing()
        && let Some(at) = painter.ctx().pointer_hover_pos().filter(|p| rect.contains(*p))
    {
        painter.circle_stroke(at, app.brush_px, Stroke::new(1.0, theme::accent()));
    }
}

/// The Sculpt panel's settings for the two tools.
pub fn panel(app: &mut ModelApp, ui: &mut egui::Ui, tube: bool) {
    let hint = if tube {
        tl!("Draw over the surface: a tube follows the stroke, as thick as the brush. The brush's symmetry makes copies.")
    } else {
        tl!("Click the surface to stand a part on it, or drag from the point to size it. The brush's symmetry makes copies.")
    };
    ui.label(RichText::new(hint).color(theme::text_dim()).small());
    if tube {
        tube_settings(app, ui);
    } else {
        part_settings(app, ui);
    }
}

/// Part, size, turn and lift. Returns the first control's response.
fn part_settings(app: &mut ModelApp, ui: &mut egui::Ui) -> egui::Response {
    let parts = mesh_parts(app);
    let current = current_part(app);
    let mut chosen = None;
    let first = egui::ComboBox::from_label(tl!("Part")).selected_text(part_label(app, current)).show_ui(ui, |ui| {
        for s in PartShape::ALL {
            let p = InsertPart::Builtin(s);
            if ui.selectable_label(current == p, shape_label(s)).clicked() {
                chosen = Some(p);
            }
        }
        for (id, name) in &parts {
            let p = InsertPart::Object { object: *id };
            if ui.selectable_label(current == p, name).clicked() {
                chosen = Some(p);
            }
        }
    });
    named(ui, &first.response, tl!("Part"));
    let st = &mut app.sculpt_groups.insert;
    if let Some(p) = chosen {
        st.part = p;
    }
    egui::Grid::new("insert-part").num_columns(2).show(ui, |ui| {
        ui.label(tl!("Size"));
        let r = ui.add(egui::DragValue::new(&mut st.size).speed(0.005).range(0.0001..=10_000.0).max_decimals(4));
        named(ui, &r, tl!("Part size"));
        ui.end_row();
        ui.label(tl!("Turn"));
        let r = ui.add(egui::DragValue::new(&mut st.turn).speed(1.0).range(-360.0..=360.0).suffix("°").max_decimals(1));
        named(ui, &r, tl!("Part turn"));
        ui.end_row();
        ui.label(tl!("Lift"));
        let r = ui
            .add(egui::DragValue::new(&mut st.lift).speed(0.01).range(-1.0..=1.0).max_decimals(2))
            .on_hover_text(tl!("How far the part's middle sits above the surface, in sizes: 0 half sunk in, 0.5 resting on it"));
        named(ui, &r, tl!("Part lift"));
        ui.end_row();
    });
    first.response
}

fn tube_settings(app: &mut ModelApp, ui: &mut egui::Ui) {
    let st = &mut app.sculpt_groups.insert;
    egui::Grid::new("insert-tube").num_columns(2).show(ui, |ui| {
        ui.label(tl!("Segments"));
        let r = ui.add(egui::DragValue::new(&mut st.segments).speed(0.1).range(MIN_TUBE_SEGMENTS..=MAX_TUBE_SEGMENTS));
        named(ui, &r, tl!("Tube segments"));
        ui.end_row();
        ui.label(tl!("Spline radius"));
        let r = ui
            .add(egui::DragValue::new(&mut st.spline_radius).speed(0.002).range(0.0001..=10_000.0).max_decimals(4))
            .on_hover_text(tl!("The radius of Tube along Selected Spline; a drawn tube takes the brush size"));
        named(ui, &r, tl!("Tube radius along a spline"));
        ui.end_row();
    });
    ui.checkbox(&mut st.caps, tl!("Closed ends"));
}

/// Insert Part by Numbers.
pub fn dialog(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut d) = app.sculpt_groups.insert.dialog else { return };
    let mut open = true;
    let mut run = false;
    let picked = app.sculpt_groups.insert.picked.is_some();
    egui::Window::new(tl!("Insert Part by Numbers")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            ui.label(tl!("Stands the part on the surface, its up direction along the surface normal."));
            let first = part_settings(app, ui);
            if !d.focused {
                d.focused = true;
                first.request_focus();
            }
            ui.horizontal(|ui| {
                ui.label(tl!("Place at"));
                let r = ui.radio_value(&mut d.at, At::ViewCentre, tl!("Middle of the view"));
                named(ui, &r, tl!("Middle of the view"));
                let r = ui.add_enabled(picked, egui::RadioButton::new(d.at == At::Picked, tl!("Last picked point")));
                named(ui, &r, tl!("Last picked point"));
                if r.clicked() {
                    d.at = At::Picked;
                }
            });
            if ui.button(tl!("Insert")).clicked() {
                run = true;
            }
        },
    );
    if run {
        if insert_by_numbers(app, d.at) {
            crate::sculpt_groups_ui::close_dialogs(app, ctx);
        } else {
            app.sculpt_groups.insert.dialog = Some(d);
        }
        return;
    }
    if open {
        app.sculpt_groups.insert.dialog = Some(d);
    } else {
        crate::sculpt_groups_ui::close_dialogs(app, ctx);
    }
}

/// The Sculpt menu's entries for this module.
pub fn menu(app: &mut ModelApp, ui: &mut egui::Ui) {
    use crate::sculpt_groups_ui::{RegionTool, SculptAction};
    let ctx = ui.ctx().clone();
    ui.menu_button(tl!("Add Geometry"), |ui| {
        for a in [SculptAction::Tool(RegionTool::InsertPart), SculptAction::Tool(RegionTool::Tube), SculptAction::InsertDialog, SculptAction::TubeAlongSpline] {
            let a = crate::actions::Action::Sculpt(a);
            let b = egui::Button::new(a.label()).shortcut_text(a.shortcut_text(app));
            if ui.add(b).clicked() {
                app.act(&ctx, a);
                ui.close();
            }
        }
    });
}
