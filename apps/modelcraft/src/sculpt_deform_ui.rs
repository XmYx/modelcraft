//! Deform while sculpting: bend, twist, taper, shear, bulge or squash the whole mesh being
//! sculpted, held back by the mask (`Command::SculptDeform`).
//!
//! With the Deform tool, a sideways drag in the viewport sets the amount: the mesh follows the
//! pointer as a preview, and letting go commits one undo step (Esc while dragging puts it back).
//! Deform by Numbers does the same from the keyboard, with the amount typed in.

use egui::{Pos2, Rect, RichText};
use glam::Vec3;
use modelcraft_engine::Command;
use modelcraft_engine::ops::deform::Deformer;
use modelcraft_engine::sculpt::StrokeUndo;

use crate::app::ModelApp;
use crate::theme;

/// The deform's axis follows the screen's up direction in the active view.
pub const AXIS_VIEW: usize = 3;

/// What the deform does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bend,
    Twist,
    Taper,
    Shear,
    Bulge,
    Squash,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Bend, Kind::Twist, Kind::Taper, Kind::Shear, Kind::Bulge, Kind::Squash];

    pub fn label(self) -> String {
        match self {
            Kind::Bend => tl!("Bend"),
            Kind::Twist => tl!("Twist"),
            Kind::Taper => tl!("Taper"),
            Kind::Shear => tl!("Shear"),
            Kind::Bulge => tl!("Bulge"),
            Kind::Squash => tl!("Squash or Stretch"),
        }
    }

    /// Whether the amount is an angle in degrees (else a factor).
    pub fn is_angle(self) -> bool {
        matches!(self, Kind::Bend | Kind::Twist)
    }

    pub fn deformer(self, amount: f32) -> Deformer {
        match self {
            Kind::Bend => Deformer::Bend { angle: amount },
            Kind::Twist => Deformer::Twist { angle: amount },
            Kind::Taper => Deformer::Taper { amount },
            Kind::Shear => Deformer::Shear { x: amount, z: 0.0 },
            Kind::Bulge => Deformer::Bulge { amount },
            Kind::Squash => Deformer::Squash { amount },
        }
    }

    /// How much a pixel of sideways drag adds.
    fn per_pixel(self) -> f32 {
        if self.is_angle() { 0.5 } else { 0.005 }
    }

    /// The amount as the status bar shows it.
    pub fn amount_text(self, amount: f32) -> String {
        if self.is_angle() { format!("{amount:.0}°") } else { format!("{amount:.2}") }
    }
}

/// Deform by Numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dialog {
    focused: bool,
}

/// A drag of the Deform tool in progress.
struct Drag {
    view: usize,
    start: Pos2,
    axis: Vec3,
    amount: f32,
    /// What the preview moved, to put back.
    preview: StrokeUndo,
}

pub struct State {
    pub kind: Kind,
    /// The amount Deform by Numbers applies.
    pub amount: f32,
    /// 0, 1, 2 for the object's X, Y, Z, or [`AXIS_VIEW`].
    pub axis: usize,
    pub dialog: Option<Dialog>,
    drag: Option<Drag>,
}

impl Default for State {
    fn default() -> Self {
        State { kind: Kind::Bend, amount: 45.0, axis: 1, dialog: None, drag: None }
    }
}

impl State {
    /// Whether a drag preview is showing.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

fn axis_label(axis: usize) -> String {
    match axis {
        0 => "X".into(),
        1 => "Y".into(),
        2 => "Z".into(),
        _ => tl!("View"),
    }
}

/// The deform axis in the sculpted object's space, for view `view` when it follows the view.
pub fn axis_vector(app: &ModelApp, axis: usize, view: usize) -> Option<Vec3> {
    let id = app.doc.sculpt.as_ref()?.id;
    match axis {
        0..=2 => [Vec3::X, Vec3::Y, Vec3::Z].get(axis).copied(),
        _ => {
            let forward = -app.views.get(view)?.camera.back();
            let right = forward.cross(Vec3::Y).try_normalize()?;
            let up = right.cross(forward);
            app.doc.scene.world_matrix(id).inverse().transform_vector3(up).try_normalize()
        }
    }
}

/// Run the deform as a command (one undo step). Returns whether it ran.
pub fn apply(app: &mut ModelApp, kind: Kind, amount: f32, axis: Vec3) -> bool {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else { return false };
    let before = app.doc.undo.len();
    if !app.run(Command::SculptDeform { id, deformer: kind.deformer(amount), axis: Some(axis), center: None }) {
        return false;
    }
    app.status = if app.doc.undo.len() == before {
        tl!("Nothing moved: the mask holds every vertex, or the amount is zero")
    } else {
        crate::tlf!("{kind}: {amount}", kind = kind.label(), amount = kind.amount_text(amount))
    };
    true
}

/// Put back what the drag preview moved.
fn revert(app: &mut ModelApp) {
    if let Some(d) = &mut app.sculpt_groups.deform.drag
        && let Some(s) = &mut app.doc.sculpt
    {
        let u = std::mem::take(&mut d.preview);
        s.mesh.apply_undo(&u, false);
    }
}

/// Show the mesh deformed by `amount` (from the positions before the drag).
fn preview(app: &mut ModelApp, amount: f32) {
    revert(app);
    let kind = app.sculpt_groups.deform.kind;
    let Some(d) = &mut app.sculpt_groups.deform.drag else { return };
    let Some(s) = &mut app.doc.sculpt else { return };
    d.amount = amount;
    let Some(frame) = modelcraft_engine::sculpt_deform::frame(d.axis, s.mesh.bounds_center()) else { return };
    let targets = modelcraft_engine::sculpt_deform::targets(&s.mesh.positions, &kind.deformer(amount), frame);
    d.preview = s.mesh.move_to(&targets);
    app.status = crate::tlf!("{kind}: {amount} (Esc puts it back)", kind = kind.label(), amount = kind.amount_text(amount));
}

/// Drop a drag preview without applying it. Returns whether there was one.
pub fn cancel(app: &mut ModelApp) -> bool {
    if app.sculpt_groups.deform.drag.is_none() {
        return false;
    }
    revert(app);
    app.sculpt_groups.deform.drag = None;
    app.status = tl!("Deform cancelled");
    true
}

/// The Deform tool's drag in view `i`. Always takes the pointer while the tool is chosen.
pub fn viewport_input(app: &mut ModelApp, ui: &egui::Ui, resp: &egui::Response, i: usize, _rect: Rect) -> bool {
    let pointer = resp.interact_pointer_pos();
    if resp.drag_started_by(egui::PointerButton::Primary)
        && !crate::viewport::is_nav(app, ui)
        && app.sculpt_groups.deform.drag.is_none()
        && let Some(at) = pointer
    {
        match axis_vector(app, app.sculpt_groups.deform.axis, i) {
            Some(axis) => {
                app.sculpt_groups.deform.drag = Some(Drag { view: i, start: at - resp.drag_delta(), axis, amount: 0.0, preview: StrokeUndo::default() })
            }
            None => app.status = tl!("The view looks straight along the axis; choose X, Y or Z"),
        }
    }
    let Some((view, start, amount)) = app.sculpt_groups.deform.drag.as_ref().map(|d| (d.view, d.start, d.amount)) else { return true };
    if view != i {
        return true;
    }
    if resp.dragged_by(egui::PointerButton::Primary)
        && let Some(at) = pointer
    {
        let kind = app.sculpt_groups.deform.kind;
        let now = (at.x - start.x) * kind.per_pixel();
        if now != amount && now.is_finite() {
            preview(app, now);
        }
    }
    if resp.drag_stopped() || !ui.input(|inp| inp.pointer.primary_down()) {
        revert(app);
        if let Some(d) = app.sculpt_groups.deform.drag.take()
            && d.amount != 0.0
        {
            apply(app, app.sculpt_groups.deform.kind, d.amount, d.axis);
        }
    }
    true
}

/// The Sculpt panel's settings for the Deform tool.
pub fn panel(app: &mut ModelApp, ui: &mut egui::Ui) {
    ui.label(
        RichText::new(tl!(
            "Drag sideways in the view: to the right deforms one way, to the left the other. Esc while dragging puts it back. The mask holds vertices."
        ))
        .color(theme::text_dim())
        .small(),
    );
    settings(app, ui, false);
}

fn named(ui: &egui::Ui, r: &egui::Response, label: String) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(label));
}

/// Kind and axis (and the amount in the dialog). Returns the first control's response.
fn settings(app: &mut ModelApp, ui: &mut egui::Ui, amount: bool) -> egui::Response {
    let st = &mut app.sculpt_groups.deform;
    let mut chosen = None;
    let first = egui::ComboBox::from_label(tl!("Deform")).selected_text(st.kind.label()).show_ui(ui, |ui| {
        for k in Kind::ALL {
            if ui.selectable_label(st.kind == k, k.label()).clicked() {
                chosen = Some(k);
            }
        }
    });
    named(ui, &first.response, tl!("Deform"));
    if let Some(k) = chosen
        && k != st.kind
    {
        st.kind = k;
        st.amount = if k.is_angle() { 45.0 } else { 0.5 };
    }
    if amount {
        ui.horizontal(|ui| {
            ui.label(tl!("Amount"));
            let v = egui::DragValue::new(&mut st.amount).max_decimals(2);
            let v = if st.kind.is_angle() { v.speed(0.5).range(-720.0..=720.0).suffix("°") } else { v.speed(0.01).range(-10.0..=10.0) };
            let r = ui.add(v);
            named(ui, &r, tl!("Amount"));
        });
    }
    ui.horizontal(|ui| {
        ui.label(tl!("Axis"));
        for a in 0..=AXIS_VIEW {
            let label = axis_label(a);
            let r = ui.radio_value(&mut st.axis, a, label.as_str());
            named(ui, &r, crate::tlf!("{axis} axis of the deform", axis = label));
        }
    });
    first.response
}

/// Deform by Numbers.
pub fn dialog(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut d) = app.sculpt_groups.deform.dialog else { return };
    let mut open = true;
    let mut run = false;
    egui::Window::new(tl!("Deform by Numbers")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            ui.label(tl!("Deforms the whole mesh over its box along the axis; the mask holds vertices."));
            let first = settings(app, ui, true);
            if !d.focused {
                d.focused = true;
                first.request_focus();
            }
            if ui.button(tl!("Apply")).clicked() {
                run = true;
            }
        },
    );
    if run {
        let (kind, amount, axis) = (app.sculpt_groups.deform.kind, app.sculpt_groups.deform.amount, app.sculpt_groups.deform.axis);
        match axis_vector(app, axis, app.active_view) {
            Some(v) => {
                apply(app, kind, amount, v);
                crate::sculpt_groups_ui::close_dialogs(app, ctx);
            }
            None => {
                app.status = tl!("The view looks straight along the axis; choose X, Y or Z");
                app.sculpt_groups.deform.dialog = Some(d);
            }
        }
        return;
    }
    if open {
        app.sculpt_groups.deform.dialog = Some(d);
    } else {
        crate::sculpt_groups_ui::close_dialogs(app, ctx);
    }
}
