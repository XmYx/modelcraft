//! The Scene panel as an object manager: the object tree with a search field, drag-and-drop
//! reparenting (and Move Under in the row menu for the keyboard), visibility, lock and template
//! toggles per row, selection sets, and the commands that act on many objects at once (copy and
//! paste attributes, lock, template). Edits of many objects are one undo step (`Command::Batch`).

use egui::{Color32, RichText};
use modelcraft_engine::Command;
use modelcraft_engine::scene::{Material, ObjectId, Tag, Transform};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    CopyAttributes,
    PasteAttributes,
    ToggleLock,
    ToggleTemplate,
    SaveSelectionSet,
    MoveUp,
    MoveDown,
    MoveOut,
    MoveUnderPrevious,
}

pub const ALL: &[Op] = &[
    Op::CopyAttributes,
    Op::PasteAttributes,
    Op::ToggleLock,
    Op::ToggleTemplate,
    Op::SaveSelectionSet,
    Op::MoveUp,
    Op::MoveDown,
    Op::MoveOut,
    Op::MoveUnderPrevious,
];

/// The scene tree's keyboard moves, in the row menu's order.
pub const MOVES: [Op; 4] = [Op::MoveUp, Op::MoveDown, Op::MoveOut, Op::MoveUnderPrevious];

impl Op {
    pub fn label(self) -> String {
        match self {
            Op::CopyAttributes => tl!("Copy Attributes"),
            Op::PasteAttributes => tl!("Paste Attributes"),
            Op::ToggleLock => tl!("Lock or Unlock"),
            Op::ToggleTemplate => tl!("Reference Only On or Off"),
            Op::SaveSelectionSet => tl!("Save Selection as Set"),
            Op::MoveUp => tl!("Move Up"),
            Op::MoveDown => tl!("Move Down"),
            Op::MoveOut => tl!("Move Out"),
            Op::MoveUnderPrevious => tl!("Move Under Previous"),
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Op::CopyAttributes => "edit.copy_attributes",
            Op::PasteAttributes => "edit.paste_attributes",
            Op::ToggleLock => "edit.lock",
            Op::ToggleTemplate => "edit.template",
            Op::SaveSelectionSet => "select.save_set",
            Op::MoveUp => "edit.tree_move_up",
            Op::MoveDown => "edit.tree_move_down",
            Op::MoveOut => "edit.tree_move_out",
            Op::MoveUnderPrevious => "edit.tree_move_under_previous",
        }
    }
    /// The tree moves' keys, taken only while a row of the Scene panel has the focus (Alt with
    /// the arrows also nudges keys in the Key Sheet and Curve Editor, so it is not bound app-wide).
    pub fn tree_key(self) -> Option<(egui::Key, &'static str)> {
        Some(match self {
            Op::MoveUp => (egui::Key::ArrowUp, "Alt+Up"),
            Op::MoveDown => (egui::Key::ArrowDown, "Alt+Down"),
            Op::MoveOut => (egui::Key::ArrowLeft, "Alt+Left"),
            Op::MoveUnderPrevious => (egui::Key::ArrowRight, "Alt+Right"),
            _ => return None,
        })
    }
}

/// Attributes copied from one object, pasted onto others.
#[derive(Clone, Debug)]
pub struct Copied {
    pub transform: Transform,
    pub material: Material,
    pub visible: bool,
}

#[derive(Default)]
pub struct State {
    /// The tree's search text.
    pub filter: String,
    pub copied: Option<Copied>,
    /// The name typed for a new selection set.
    pub set_name: String,
    /// The kinds of object the tree leaves out (bits of [`crate::tree_menu::Kind`]).
    pub hidden_kinds: u16,
    /// The parents whose children the tree hides (everything starts open; kept for the session).
    pub closed: std::collections::HashSet<ObjectId>,
    /// Where a Shift range starts: the row last clicked or moved to without Shift.
    pub anchor: Option<ObjectId>,
    /// A drag down a toggle column in progress.
    pub sweep: Option<crate::tree_rows::Sweep>,
    /// The row whose name field has had its focus given (the rename runs in the row).
    pub editing: Option<ObjectId>,
    /// The last plain click on a name: a second, slower click on the same row starts the rename.
    pub last_click: Option<(ObjectId, f64)>,
    /// The pass the tree was last drawn in: while it shows, Rename edits in the row, not a window.
    pub tree_pass: u64,
}

/// The selected objects that exist, in selection order.
fn selected(app: &ModelApp) -> Vec<ObjectId> {
    app.selection.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect()
}

pub fn run(app: &mut ModelApp, op: Op) {
    let sel = selected(app);
    match op {
        Op::CopyAttributes => {
            let Some(o) = app.active().and_then(|id| app.doc.scene.get(id)) else {
                app.status = tl!("Select an object to copy from");
                return;
            };
            app.objects.copied = Some(Copied { transform: o.transform, material: o.material.clone(), visible: o.visible });
            app.status = crate::tlf!("Copied the attributes of {name}", name = o.name);
        }
        Op::PasteAttributes => {
            let Some(c) = app.objects.copied.clone() else {
                app.status = tl!("Copy attributes first");
                return;
            };
            if sel.is_empty() {
                app.status = tl!("Select objects to paste onto");
                return;
            }
            let mut commands = Vec::new();
            for id in &sel {
                commands.push(Command::SetTransform { id: *id, transform: c.transform });
                commands.push(Command::SetMaterial { id: *id, material: c.material.clone() });
                commands.push(Command::SetVisible { id: *id, visible: c.visible });
            }
            let label = format!("Paste attributes to {} objects", sel.len());
            app.run(Command::Batch { label: Some(label), commands });
        }
        Op::ToggleLock | Op::ToggleTemplate => {
            if sel.is_empty() {
                app.status = tl!("Select objects first");
                return;
            }
            let all = |f: fn(&modelcraft_engine::scene::Object) -> bool| sel.iter().all(|id| app.doc.scene.get(*id).is_some_and(f));
            if op == Op::ToggleLock {
                let locked = !all(|o| o.locked);
                app.run(Command::SetLocked { ids: sel, locked });
            } else {
                let template = !all(|o| o.template);
                app.run(Command::SetTemplate { ids: sel, template });
            }
        }
        Op::MoveUp | Op::MoveDown | Op::MoveOut | Op::MoveUnderPrevious => {
            let Some(id) = app.active() else {
                app.status = tl!("Select an object to move");
                return;
            };
            match crate::tree_rows::move_command(app, id, op) {
                Ok(c) => {
                    if app.run(c) {
                        crate::tree_rows::reveal(app, id);
                        app.tree_focus = Some(id);
                    }
                }
                Err(why) => app.status = why,
            }
        }
        Op::SaveSelectionSet => {
            let name = if app.objects.set_name.trim().is_empty() {
                crate::tlf!("Set {n}", n = app.doc.scene.sets.len() + 1)
            } else {
                app.objects.set_name.trim().to_string()
            };
            if app.run(Command::AddSelectionSet { name, ids: sel }) {
                app.objects.set_name.clear();
            }
        }
    }
}

/// The commands that apply one object's edit to every selected object: the change from `before`
/// to `after` (a move, a rotation, a scale factor), so each keeps its own placement.
pub fn transform_batch(app: &ModelApp, active: ObjectId, before: Transform, after: Transform) -> Command {
    let others: Vec<ObjectId> = selected(app).into_iter().filter(|id| *id != active).collect();
    if others.is_empty() {
        return Command::SetTransform { id: active, transform: after };
    }
    let dt = after.translation - before.translation;
    let dr = after.rotation * before.rotation.inverse();
    let ds = (after.scale / before.scale.max(glam::Vec3::splat(1e-6))).max(glam::Vec3::splat(1e-6));
    let mut commands = vec![Command::SetTransform { id: active, transform: after }];
    for id in &others {
        let Some(o) = app.doc.scene.get(*id) else { continue };
        if o.locked {
            continue;
        }
        let mut t = o.transform;
        t.translation += dt;
        t.rotation = (dr * t.rotation).normalize();
        t.scale *= ds;
        commands.push(Command::SetTransform { id: *id, transform: t.sanitized() });
    }
    Command::Batch { label: Some(format!("Transform {} objects", commands.len())), commands }
}

/// The material edit on every selected object.
pub fn material_batch(app: &ModelApp, active: ObjectId, material: Material) -> Command {
    let ids: Vec<ObjectId> = selected(app).into_iter().filter(|id| app.doc.scene.get(*id).is_some_and(|o| !o.locked) || *id == active).collect();
    if ids.len() <= 1 {
        return Command::SetMaterial { id: active, material };
    }
    let commands: Vec<Command> = ids.iter().map(|id| Command::SetMaterial { id: *id, material: material.clone() }).collect();
    Command::Batch { label: Some(format!("Material on {} objects", commands.len())), commands }
}

/// A small switch drawn by `draw`. It also senses a drag, so a drag down a column sweeps it.
fn toggle(ui: &mut egui::Ui, on: bool, name: String, draw: impl FnOnce(&egui::Painter, egui::Rect, bool, Color32)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(crate::tree_rows::CELL, crate::tree_rows::CELL), egui::Sense::click_and_drag());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name));
    let col = if resp.hovered() || resp.has_focus() { Color32::WHITE } else { theme::text_dim() };
    draw(ui.painter(), rect, on, col);
    resp
}

pub(crate) fn eye(p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
    if on {
        p.circle_filled(r.center(), 3.5, col);
    } else {
        p.circle_stroke(r.center(), 3.5, egui::Stroke::new(1.0, col));
    }
}

/// Two linked rings: a constraint, filled when it is on.
fn link_mark(p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
    let c = r.center();
    let s = egui::Stroke::new(1.0, col);
    for d in [-2.2, 2.2] {
        let at = c + egui::vec2(d, -d * 0.6);
        p.circle_stroke(at, 3.0, s);
        if on {
            p.circle_filled(at, 1.2, col);
        }
    }
}

/// A small padlock: a shackle over a body, filled when locked.
pub(crate) fn padlock(p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
    let c = r.center();
    let body = egui::Rect::from_center_size(c + egui::vec2(0.0, 2.0), egui::vec2(8.0, 6.0));
    if on {
        p.rect_filled(body, 1.0, col);
    } else {
        p.rect_stroke(body, 1.0, egui::Stroke::new(1.0, col), egui::StrokeKind::Inside);
    }
    let top = body.top();
    let pts = vec![egui::pos2(c.x - 2.5, top), egui::pos2(c.x - 2.5, top - 3.0), egui::pos2(c.x + 2.5, top - 3.0), egui::pos2(c.x + 2.5, top)];
    p.add(egui::Shape::line(pts, egui::Stroke::new(1.0, col)));
}

/// A dashed square: drawn for reference only.
pub(crate) fn template_mark(p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
    let s = r.shrink(3.0);
    if on {
        for (a, b) in [(s.left_top(), s.right_top()), (s.right_top(), s.right_bottom()), (s.right_bottom(), s.left_bottom()), (s.left_bottom(), s.left_top())] {
            p.extend(egui::Shape::dashed_line(&[a, b], egui::Stroke::new(1.0, col), 2.0, 2.0));
        }
    } else {
        p.circle_filled(s.center(), 1.0, col);
    }
}

/// A small camera: drawn filled when the object goes into renders.
pub(crate) fn render_mark(p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
    let body = egui::Rect::from_center_size(r.center() + egui::vec2(-1.0, 0.0), egui::vec2(8.0, 6.0));
    let lens = vec![egui::pos2(body.right(), body.center().y - 1.0), egui::pos2(body.right() + 3.0, body.top()), egui::pos2(body.right() + 3.0, body.bottom())];
    if on {
        p.rect_filled(body, 1.0, col);
        p.add(egui::Shape::convex_polygon(lens, col, egui::Stroke::NONE));
    } else {
        p.rect_stroke(body, 1.0, egui::Stroke::new(1.0, col), egui::StrokeKind::Inside);
        p.add(egui::Shape::closed_line(lens, egui::Stroke::new(1.0, col)));
    }
}

/// A material being dragged from one row's swatch onto another row.
#[derive(Clone, Copy)]
struct MaterialDrag(ObjectId);

/// The tag column of a row: one small mark per tag, then the material's swatch. The swatch can be
/// dragged onto another row to copy the material (Copy and Paste Attributes do the same from the
/// keyboard).
fn tag_column(ui: &mut egui::Ui, o: &modelcraft_engine::scene::Object) {
    for t in o.tags.iter().take(8) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
        let label = crate::tlf!("{tag} tag", tag = crate::organize_ui::tag_label(t.kind()));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
        let resp = resp.on_hover_text(label);
        let col = if resp.hovered() { Color32::WHITE } else { theme::text_dim() };
        let p = ui.painter();
        let c = rect.center();
        let s = egui::Stroke::new(1.0, col);
        match t {
            Tag::Display { .. } => {
                p.rect_stroke(egui::Rect::from_center_size(c - egui::vec2(0.0, 1.0), egui::vec2(9.0, 6.0)), 1.0, s, egui::StrokeKind::Inside);
                p.line_segment([c + egui::vec2(-2.0, 4.0), c + egui::vec2(2.0, 4.0)], s);
            }
            Tag::Render { .. } => render_mark(p, rect, false, col),
            Tag::Protection { .. } => {
                let pts =
                    vec![c + egui::vec2(-4.0, -4.0), c + egui::vec2(4.0, -4.0), c + egui::vec2(3.0, 2.0), c + egui::vec2(0.0, 5.0), c + egui::vec2(-3.0, 2.0)];
                p.add(egui::Shape::closed_line(pts, s));
            }
            Tag::LookAt { .. } => {
                p.circle_stroke(c, 4.5, s);
                p.circle_filled(c, 1.5, col);
            }
            // Four dots: stored selections.
            Tag::Selection { .. } => {
                for (dx, dy) in [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
                    p.circle_filled(c + egui::vec2(dx, dy), 1.3, col);
                }
            }
            // A curve meeting a corner: smooth up to an angle.
            Tag::Smoothing { .. } => {
                p.line_segment([c + egui::vec2(-4.0, 4.0), c + egui::vec2(4.0, 4.0)], s);
                p.add(egui::epaint::QuadraticBezierShape::from_points_stroke(
                    [c + egui::vec2(-4.0, 4.0), c + egui::vec2(-4.0, -4.0), c + egui::vec2(4.0, -4.0)],
                    false,
                    Color32::TRANSPARENT,
                    s,
                ));
            }
        }
    }
    let [r, g, b, _] = o.material.base_color;
    let fill = Color32::from_rgb((r.clamp(0.0, 1.0) * 255.0) as u8, (g.clamp(0.0, 1.0) * 255.0) as u8, (b.clamp(0.0, 1.0) * 255.0) as u8);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::drag());
    let label = crate::tlf!("Material of {name}", name = o.name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    let resp = resp.on_hover_text(tl!("Drag onto another object to give it this material"));
    resp.dnd_set_drag_payload(MaterialDrag(o.id));
    ui.painter().circle_filled(rect.center(), 5.0, fill);
    ui.painter().circle_stroke(rect.center(), 5.0, egui::Stroke::new(1.0, theme::text_dim()));
}

/// Rows shown for a search: matches and their ancestors (so a match keeps its place).
fn shown_rows(app: &ModelApp, order: &[(ObjectId, usize)]) -> std::collections::HashSet<ObjectId> {
    let needle = app.objects.filter.trim().to_lowercase();
    let scene = &app.doc.scene;
    let mut keep = std::collections::HashSet::new();
    for (id, _) in order {
        let Some(o) = scene.get(*id) else { continue };
        let matches = needle.is_empty() || o.name.to_lowercase().contains(&needle) || tl!(o.kind.type_name()).to_lowercase().contains(&needle);
        if matches && crate::tree_menu::kind_shown(app, o) {
            let mut cur = Some(*id);
            let mut guard = 0;
            while let Some(c) = cur {
                if !keep.insert(c) || guard > 128 {
                    break;
                }
                guard += 1;
                cur = scene.get(c).and_then(|o| o.parent);
            }
        }
    }
    keep
}

/// A key pressed on a focused row.
#[derive(Clone, Copy)]
enum Nav {
    /// Up or Down, with Shift to extend the range.
    Step(i32, bool),
    /// Left: close the row, or go to its parent.
    Left,
    /// Right: open the row, or go to its first child.
    Right,
    /// Alt with an arrow: a tree move of the row.
    Move(Op),
}

/// The name field of a row being renamed. Enter or a click elsewhere keeps the name, Escape drops
/// it; either way the row takes the focus back.
fn rename_field(app: &mut ModelApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some((_, text)) = app.rename.as_mut() else { return };
    let r = ui.add(egui::TextEdit::singleline(text).desired_width((ui.available_width() - 8.0).clamp(60.0, 180.0)));
    crate::panels::set_name(ui, &r, tl!("New name"));
    if app.objects.editing != Some(id) {
        app.objects.editing = Some(id);
        r.request_focus();
    }
    if r.lost_focus() {
        let cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let name = app.rename.take().map(|(_, n)| n.trim().to_string()).unwrap_or_default();
        app.objects.editing = None;
        app.tree_focus = Some(id);
        let old = app.doc.scene.get(id).map(|o| o.name.clone()).unwrap_or_default();
        if !cancel && !name.is_empty() && name != old {
            app.run(Command::Rename { id, name });
        }
    }
}

pub fn tree(app: &mut ModelApp, ui: &mut egui::Ui) {
    crate::tree_menu::menu_row(app, ui);
    let ctx = ui.ctx().clone();
    app.objects.tree_pass = ctx.cumulative_pass_nr();
    let order = app.doc.scene.tree_order();
    if order.is_empty() {
        ui.label(RichText::new(tl!("The scene is empty. Add a shape from the Create menu or the command palette.")).color(theme::text_dim()));
        return;
    }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.objects.filter).hint_text(tl!("Search objects")).desired_width(ui.available_width() - 24.0));
        ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(tl!("Search objects")));
        if !app.objects.filter.is_empty() && ui.small_button("×").on_hover_text(tl!("Clear the search")).clicked() {
            app.objects.filter.clear();
        }
    });
    // A rename edits in its row, so the row must show.
    match app.rename.as_ref().map(|(id, _)| *id) {
        Some(id) => crate::tree_rows::reveal(app, id),
        None => app.objects.editing = None,
    }
    let keep = shown_rows(app, &order);
    if keep.is_empty() {
        ui.label(RichText::new(tl!("No object matches the search.")).color(theme::text_dim()));
    }
    crate::tree_rows::header(ui);
    let tree_id = ui.make_persistent_id("scene-tree");
    let searching = !app.objects.filter.trim().is_empty();
    let rows = crate::tree_rows::shown(&order, &keep, &app.objects.closed, searching);
    if let Some((id, _)) = &app.rename
        && !rows.iter().any(|r| r.id == *id)
    {
        // Hidden by the search: clear it so the row (and its name field) shows next pass.
        app.objects.filter.clear();
    }
    let row_ids: Vec<ObjectId> = rows.iter().map(|r| r.id).collect();
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let mut nav: Option<(usize, Nav)> = None;
    let mut press: Option<crate::tree_rows::Sweep> = None;
    let mut sweep_start: Option<crate::tree_rows::Sweep> = None;
    let mut open_row: Option<(ObjectId, bool, bool)> = None;
    let mut copy_material: Option<(ObjectId, ObjectId)> = None;
    let mut reparent: Option<(ObjectId, Option<ObjectId>)> = None;
    let mut place: Option<Command> = None;
    let mut toggle_constraint: Option<(u32, bool)> = None;
    for (index, row) in rows.iter().enumerate() {
        let id = &row.id;
        let depth = row.depth;
        let Some(o) = app.doc.scene.get(*id).cloned() else { continue };
        // The object's constraints, shown as tags after its other marks.
        let constraints: Vec<(u32, String, String, bool)> =
            app.doc.scene.constraints.of(*id).take(8).map(|c| (c.id, c.name.clone(), crate::constraint_ui::kind_label(&c.kind), c.enabled)).collect();
        let layer = app.doc.scene.layer_of(*id).map(|l| (l.name.clone(), l.color));
        let selected = app.selection.contains(id);
        let name = o.name.clone();
        ui.horizontal(|ui| {
            crate::tree_rows::stripe(ui, layer.as_ref().map(|(_, c)| *c));
            for column in crate::tree_rows::COLUMNS {
                let current = column.value(&o);
                let shown = match &app.objects.sweep {
                    Some(s) if s.column == column && s.ids.contains(id) => s.value,
                    _ => current,
                };
                let r = toggle(ui, shown, column.cell_name(&name), |p, r, on, c| column.draw(p, r, on, c)).on_hover_text(column.tip());
                if r.drag_started() {
                    sweep_start = Some(crate::tree_rows::Sweep { column, value: !current, ids: vec![*id] });
                } else if r.clicked() {
                    press = Some(crate::tree_rows::Sweep { column, value: !current, ids: vec![*id] });
                }
                // A sweep in this column takes every row the pointer crosses.
                if let Some(s) = app.objects.sweep.as_mut()
                    && s.column == column
                    && pointer.is_some_and(|p| r.rect.y_range().contains(p.y))
                    && !s.ids.contains(id)
                {
                    s.ids.push(*id);
                }
            }
            ui.add_space(depth as f32 * 12.0);
            if let Some(branch) = crate::tree_rows::disclosure(ui, row, &name) {
                open_row = Some((*id, !row.open, branch));
            }
            crate::panels::kind_badge(ui, &o);
            if matches!(&app.rename, Some((rid, _)) if rid == id) {
                rename_field(app, ui, *id);
                return;
            }
            let mut text = RichText::new(&name);
            if !o.visible || o.template {
                text = text.color(theme::text_dim());
            }
            if o.template {
                text = text.italics();
            }
            let r = ui.add(egui::Button::selectable(selected, text).frame_when_inactive(false).sense(egui::Sense::click_and_drag()));
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_role(egui::accesskit::Role::TreeItem);
                n.set_label(name.clone());
                n.set_level(depth + 1);
                n.set_selected(selected);
                if row.parent {
                    n.set_expanded(row.open);
                }
                if let Some((layer, _)) = &layer {
                    n.set_description(crate::tlf!("Layer {name}", name = layer));
                }
            });
            // Drag a row onto another to put it under that one.
            r.dnd_set_drag_payload(*id);
            // A material swatch dropped here (checked first: a release takes the payload whatever
            // its type).
            if r.dnd_hover_payload::<MaterialDrag>().is_some()
                && let Some(m) = r.dnd_release_payload::<MaterialDrag>()
                && m.0 != *id
            {
                copy_material = Some((m.0, *id));
            }
            let spot = pointer.map(|p| crate::tree_rows::drop_spot(r.rect, p.y)).unwrap_or(crate::tree_rows::Spot::Under);
            if let Some(dragged) = r.dnd_release_payload::<ObjectId>()
                && *dragged != *id
            {
                place = Some(crate::tree_rows::place_command(app, *dragged, *id, spot));
            }
            if r.dnd_hover_payload::<MaterialDrag>().is_some_and(|m| m.0 != *id) {
                ui.painter().rect_stroke(r.rect.expand(1.0), 2.0, egui::Stroke::new(1.5, theme::accent()), egui::StrokeKind::Outside);
            }
            if r.dnd_hover_payload::<ObjectId>().is_some_and(|d| *d != *id) {
                crate::tree_rows::drop_mark(ui, r.rect, spot);
            }
            if r.clicked() {
                let mods = ui.input(|i| i.modifiers);
                let now = ui.input(|i| i.time);
                if mods.shift {
                    let anchor = app.objects.anchor.unwrap_or(*id);
                    app.selection = crate::tree_rows::range(&row_ids, anchor, *id);
                    app.components.clear();
                } else if mods.command {
                    if let Some(p) = app.selection.iter().position(|s| s == id) {
                        app.selection.remove(p);
                    } else {
                        app.selection.push(*id);
                    }
                    app.objects.anchor = Some(*id);
                } else {
                    // A second, slower click on the one selected row names it in place.
                    let slow = app.objects.last_click.is_some_and(|(at, t)| at == *id && (0.6..3.0).contains(&(now - t)));
                    if slow && app.selection == [*id] {
                        app.rename = Some((*id, name.clone()));
                        app.objects.last_click = None;
                    } else {
                        app.select_only(*id);
                        app.objects.last_click = Some((*id, now));
                    }
                    app.objects.anchor = Some(*id);
                }
            }
            if r.double_clicked() {
                app.rename = Some((*id, name.clone()));
                app.objects.last_click = None;
            }
            if app.tree_focus == Some(*id) {
                r.request_focus();
                app.tree_focus = None;
            }
            if r.has_focus() {
                // Take the arrows so egui's own focus navigation does not move focus elsewhere.
                let key = |i: &mut egui::InputState, m: egui::Modifiers, k: egui::Key| i.consume_key(m, k);
                let pressed = ui.input_mut(|i| {
                    // egui ignores extra Shift and Alt when matching, so the Alt and Shift keys go
                    // first.
                    if let Some(op) = MOVES.into_iter().find(|op| op.tree_key().is_some_and(|(k, _)| key(i, egui::Modifiers::ALT, k))) {
                        Some(Nav::Move(op))
                    } else if key(i, egui::Modifiers::SHIFT, egui::Key::ArrowUp) {
                        Some(Nav::Step(-1, true))
                    } else if key(i, egui::Modifiers::SHIFT, egui::Key::ArrowDown) {
                        Some(Nav::Step(1, true))
                    } else if key(i, egui::Modifiers::NONE, egui::Key::ArrowUp) {
                        Some(Nav::Step(-1, false))
                    } else if key(i, egui::Modifiers::NONE, egui::Key::ArrowDown) {
                        Some(Nav::Step(1, false))
                    } else if key(i, egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                        Some(Nav::Left)
                    } else if key(i, egui::Modifiers::NONE, egui::Key::ArrowRight) {
                        Some(Nav::Right)
                    } else {
                        None
                    }
                });
                if let Some(k) = pressed {
                    nav = Some((index, k));
                }
            }
            // A right click or the Menu key on a row that is not selected selects it first, so the
            // menu acts on the row it was opened on.
            let req = crate::context_menu::requested(ui, &r);
            if req != crate::context_menu::Request::None && !app.selection.contains(id) {
                app.select_only(*id);
            }
            crate::context_menu::show(ui, &r, req, |ui| {
                if ui.button(Action::Rename.label()).clicked() {
                    app.rename = Some((*id, name.clone()));
                    ui.close();
                }
                ui.menu_button(tl!("Move Under"), |ui| {
                    if ui.button(tl!("Top Level")).clicked() {
                        reparent = Some((*id, None));
                        ui.close();
                    }
                    for (other, _) in &order {
                        if other == id {
                            continue;
                        }
                        let n = app.doc.scene.get(*other).map(|o| o.name.clone()).unwrap_or_default();
                        if ui.button(n).clicked() {
                            reparent = Some((*id, Some(*other)));
                            ui.close();
                        }
                    }
                });
                for op in MOVES {
                    let chord = op.tree_key().map(|(_, text)| text).unwrap_or_default();
                    if ui.add(egui::Button::new(op.label()).shortcut_text(chord)).clicked() {
                        app.select_only(*id);
                        run(app, op);
                        ui.close();
                    }
                }
                if ui.button(if o.locked { tl!("Unlock") } else { tl!("Lock") }).clicked() {
                    press = Some(crate::tree_rows::Sweep { column: crate::tree_rows::Column::Locked, value: !o.locked, ids: vec![*id] });
                    ui.close();
                }
                if ui.button(if o.template { tl!("Reference Only Off") } else { tl!("Reference Only On") }).clicked() {
                    press = Some(crate::tree_rows::Sweep { column: crate::tree_rows::Column::Template, value: !o.template, ids: vec![*id] });
                    ui.close();
                }
                if ui.button(Action::Duplicate.label()).clicked() {
                    app.selection = vec![*id];
                    app.act(&ctx, Action::Duplicate);
                    ui.close();
                }
                if ui.button(Action::Delete.label()).clicked() {
                    app.selection = vec![*id];
                    app.act(&ctx, Action::Delete);
                    ui.close();
                }
                // Everything else that applies to the selected objects, as in the viewport's menu.
                ui.separator();
                let more: Vec<_> = crate::view_menu::object_groups(app).into_iter().skip(1).collect();
                crate::view_menu::fill(app, ui, more);
            });
            ui.memory_mut(|m| m.data.insert_temp(tree_id.with(index), r.id));
            tag_column(ui, &o);
            for (cid, cname, kind, on) in &constraints {
                let r = toggle(ui, *on, crate::tlf!("{kind} constraint {constraint}: {name}", kind = kind, constraint = cname, name = name), link_mark);
                let r = r.on_hover_text(crate::tlf!(
                    "{kind} constraint {constraint}: click to switch it on or off; edit it in Properties",
                    kind = kind,
                    constraint = cname
                ));
                if r.clicked() {
                    toggle_constraint = Some((*cid, !*on));
                }
            }
        });
    }
    // Dropping below the rows puts the object at the top level.
    let (rest, drop) = ui.allocate_at_least(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
    if let Some(dragged) = drop.dnd_release_payload::<ObjectId>() {
        reparent = Some((*dragged, None));
    } else if drop.dnd_hover_payload::<ObjectId>().is_some() {
        ui.painter().text(rest.left_center(), egui::Align2::LEFT_CENTER, tl!("Drop here for the top level"), egui::FontId::proportional(11.0), theme::accent());
    }
    // A column sweep starts on a drag and lands, as one undo step, when the button comes up.
    if let Some(s) = sweep_start {
        app.objects.sweep = Some(s);
    } else if !ui.input(|i| i.pointer.primary_down())
        && let Some(s) = app.objects.sweep.take()
    {
        crate::tree_rows::apply_sweep(app, &s);
    }
    if let Some(s) = press {
        crate::tree_rows::apply_sweep(app, &s);
    }
    if let Some((id, open, branch)) = open_row {
        crate::tree_rows::set_open(app, id, open, branch);
    }
    if let Some((index, key)) = nav {
        let focus_row = |app: &mut ModelApp, ui: &egui::Ui, at: usize, extend: bool| {
            let Some(row) = rows.get(at) else { return };
            if extend {
                let anchor = app.objects.anchor.unwrap_or(rows[index].id);
                app.selection = crate::tree_rows::range(&row_ids, anchor, row.id);
                app.components.clear();
            } else {
                app.select_only(row.id);
                app.objects.anchor = Some(row.id);
            }
            app.tree_focus = Some(row.id);
            if let Some(wid) = ui.memory(|m| m.data.get_temp::<egui::Id>(tree_id.with(at))) {
                ui.memory_mut(|m| m.request_focus(wid));
            }
        };
        let row = rows[index];
        match key {
            Nav::Move(op) => {
                if !app.selection.contains(&row.id) {
                    app.select_only(row.id);
                }
                run(app, op);
            }
            Nav::Step(dir, extend) => {
                let next = (index as i32 + dir).clamp(0, rows.len() as i32 - 1) as usize;
                focus_row(app, ui, next, extend);
            }
            // egui moves the focus on an arrow key too; the row takes it back.
            Nav::Left if row.parent && row.open => {
                crate::tree_rows::set_open(app, row.id, false, false);
                app.tree_focus = Some(row.id);
            }
            Nav::Left => {
                let parent = app.doc.scene.get(row.id).and_then(|o| o.parent);
                if let Some(at) = parent.and_then(|p| rows.iter().position(|r| r.id == p)) {
                    focus_row(app, ui, at, false);
                }
            }
            Nav::Right if row.parent && !row.open => {
                crate::tree_rows::set_open(app, row.id, true, false);
                app.tree_focus = Some(row.id);
            }
            Nav::Right => {
                if rows.get(index + 1).is_some_and(|next| next.depth > row.depth) {
                    focus_row(app, ui, index + 1, false);
                }
            }
        }
    }
    if let Some((id, on)) = toggle_constraint {
        app.run(Command::Rig(modelcraft_engine::RigCommand::SetConstraint {
            id,
            weight: None,
            enabled: Some(on),
            name: None,
            source_weights: None,
            solver: None,
            iterations: None,
            pole: None,
        }));
    }
    if let Some((from, to)) = copy_material
        && let Some(material) = app.doc.scene.get(from).map(|o| o.material.clone())
    {
        app.run(Command::SetMaterial { id: to, material });
    }
    if let Some((id, parent)) = reparent {
        app.run(Command::Reparent { id, parent });
    }
    if let Some(c) = place {
        app.run(c);
    }
    selection_sets(app, ui);
}

fn selection_sets(app: &mut ModelApp, ui: &mut egui::Ui) {
    egui::CollapsingHeader::new(tl!("Selection Sets")).default_open(!app.doc.scene.sets.is_empty()).show(ui, |ui| {
        let sets = app.doc.scene.sets.clone();
        let mut remove = None;
        for (i, s) in sets.iter().enumerate() {
            ui.horizontal(|ui| {
                let r = ui.button(crate::tlf!("{name} ({count})", name = s.name, count = s.ids.len()));
                ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(crate::tlf!("Select set {name}", name = s.name)));
                if r.clicked() {
                    app.selection = s.ids.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect();
                    app.status = crate::tlf!("Selected the set {name}", name = s.name);
                }
                crate::context_menu::attach(ui, &r, |ui| {
                    if ui.button(tl!("Select")).clicked() {
                        app.selection = s.ids.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()).collect();
                        app.status = crate::tlf!("Selected the set {name}", name = s.name);
                        ui.close();
                    }
                    if ui.button(tl!("Add to Selection")).clicked() {
                        for id in s.ids.iter().copied().filter(|id| app.doc.scene.get(*id).is_some()) {
                            if !app.selection.contains(&id) {
                                app.selection.push(id);
                            }
                        }
                        app.status = crate::tlf!("Added the set {name} to the selection", name = s.name);
                        ui.close();
                    }
                    if ui.button(tl!("Remove Set")).clicked() {
                        remove = Some(i);
                        ui.close();
                    }
                });
                let x = ui.small_button("×");
                ui.ctx().accesskit_node_builder(x.id, |n| n.set_label(crate::tlf!("Remove set {name}", name = s.name)));
                if x.clicked() {
                    remove = Some(i);
                }
            });
        }
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut app.objects.set_name).hint_text(tl!("Set name")).desired_width(120.0));
            ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(tl!("Set name")));
            if ui.button(Op::SaveSelectionSet.label()).clicked() {
                run(app, Op::SaveSelectionSet);
            }
        });
        if let Some(index) = remove {
            app.run(Command::RemoveSelectionSet { index });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    #[test]
    fn multi_edit_applies_the_change_not_the_value() {
        let ctx = egui::Context::default();
        let mut app = ModelApp::with_context(&ctx, crate::args::Cli::default());
        let mut ids = Vec::new();
        for (k, x) in [("cube", 0.0), ("sphere", 3.0)] {
            let id = app.doc.execute(Command::AddPrimitive { kind: k.into(), name: None, parent: None }).unwrap().created[0];
            let t = Transform { translation: Vec3::new(x, 0.0, 0.0), ..Default::default() };
            app.doc.execute(Command::SetTransform { id, transform: t }).unwrap();
            ids.push(id);
        }
        app.selection = ids.clone();
        let before = app.doc.scene.get(ids[1]).unwrap().transform;
        let mut after = before;
        after.translation.y += 2.0;
        after.rotation = Quat::from_rotation_y(0.5);
        after.scale = Vec3::splat(2.0);
        let c = transform_batch(&app, ids[1], before, after);
        app.doc.execute(c).unwrap();
        let a = app.doc.scene.get(ids[0]).unwrap().transform;
        assert!((a.translation - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-5, "{:?}", a.translation);
        assert!((a.scale - Vec3::splat(2.0)).length() < 1e-5);
        assert!(a.rotation.angle_between(Quat::from_rotation_y(0.5)) < 1e-4);
        assert_eq!(app.doc.undo.labels().last().map(String::as_str), Some("Transform 2 objects"));
    }
}
