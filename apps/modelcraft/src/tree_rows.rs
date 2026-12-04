//! The scene tree's rows: which rows show under closed parents, range selection, the toggle
//! columns with their header and the sweep that sets one column over many rows as one undo step,
//! the disclosure arrow and the layer stripe.
//!
//! The rows stay ModelCraft's own (`object_manager::tree`) rather than craft-ui's `List`. This is
//! an API gap in craft-libs (house rule 16), read at ModelCraft's pin 092a2c6: `ListRow::part_drag`
//! makes a trailing part that drags "a handle on the row: a click on it is a click on the row and
//! reports no `RowEvent::Trailing`, and it is no focus stop". The tag column needs tags that are
//! pressed, focused and dragged, so a move to `List` first needs a trailing part that is all
//! three upstream.

use std::collections::HashSet;

use egui::Color32;
use modelcraft_engine::Command;
use modelcraft_engine::scene::{Object, ObjectId};

use crate::app::ModelApp;
use crate::theme;

/// The width of a toggle cell and its header picture.
pub const CELL: f32 = 14.0;
/// The width of the layer stripe at the start of a row.
const STRIPE: f32 = 3.0;

/// A toggle column before the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Visible,
    Locked,
    Template,
    Render,
}

/// The toggle columns, in their order on the row.
pub const COLUMNS: [Column; 4] = [Column::Visible, Column::Locked, Column::Template, Column::Render];

impl Column {
    /// The column's name: the header's accessible name.
    pub fn label(self) -> String {
        match self {
            Column::Visible => tl!("Visible"),
            Column::Locked => tl!("Locked"),
            Column::Template => tl!("Reference only"),
            Column::Render => tl!("In renders"),
        }
    }

    /// The header's accessible name: the column's name, told apart from the controls of the same
    /// name elsewhere (the Basic page's "In renders" switch).
    pub fn header_name(self) -> String {
        crate::tlf!("{column} column", column = self.label())
    }

    /// What the column switches, for the header's and the cells' tooltips.
    pub fn tip(self) -> String {
        match self {
            Column::Visible => tl!("Visible: shown in the views. Drag down the column to set many rows."),
            Column::Locked => tl!("Locked: kept from edits. Drag down the column to set many rows."),
            Column::Template => tl!("Reference only: drawn, but not picked in the views. Drag down the column to set many rows."),
            Column::Render => tl!("In renders: drawn by the renderer. Drag down the column to set many rows."),
        }
    }

    /// A row's cell name, as screen readers and the tests read it.
    pub fn cell_name(self, name: &str) -> String {
        match self {
            Column::Visible => crate::tlf!("Visible: {name}", name = name),
            Column::Locked => crate::tlf!("Locked: {name}", name = name),
            Column::Template => crate::tlf!("Reference only: {name}", name = name),
            Column::Render => crate::tlf!("In renders: {name}", name = name),
        }
    }

    /// The value the column shows for `o`.
    pub fn value(self, o: &Object) -> bool {
        match self {
            Column::Visible => o.visible,
            Column::Locked => o.locked,
            Column::Template => o.template,
            Column::Render => !o.tags.iter().any(|t| t.hides_from_renders()),
        }
    }

    /// Draws the column's picture in `r`, filled when `on`.
    pub fn draw(self, p: &egui::Painter, r: egui::Rect, on: bool, col: Color32) {
        match self {
            Column::Visible => crate::object_manager::eye(p, r, on, col),
            Column::Locked => crate::object_manager::padlock(p, r, on, col),
            Column::Template => crate::object_manager::template_mark(p, r, on, col),
            Column::Render => crate::object_manager::render_mark(p, r, on, col),
        }
    }
}

/// A drag down a toggle column: every row it crosses takes `value`, as one undo step.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub column: Column,
    pub value: bool,
    pub ids: Vec<ObjectId>,
}

/// The commands that give every object of `sweep` the sweep's value; objects that have it already
/// are left alone.
pub fn sweep_commands(app: &ModelApp, sweep: &Sweep) -> Vec<Command> {
    let scene = &app.doc.scene;
    let changing: Vec<ObjectId> = sweep.ids.iter().copied().filter(|id| scene.get(*id).is_some_and(|o| sweep.column.value(o) != sweep.value)).collect();
    if changing.is_empty() {
        return Vec::new();
    }
    match sweep.column {
        Column::Visible => changing.iter().map(|id| Command::SetVisible { id: *id, visible: sweep.value }).collect(),
        Column::Locked => vec![Command::SetLocked { ids: changing, locked: sweep.value }],
        Column::Template => vec![Command::SetTemplate { ids: changing, template: sweep.value }],
        Column::Render => changing.iter().filter_map(|id| crate::organize_ui::in_renders_command(app, *id, sweep.value)).collect(),
    }
}

/// Runs a sweep (or a single press, a sweep of one row) as one undo step.
pub fn apply_sweep(app: &mut ModelApp, sweep: &Sweep) {
    let mut commands = sweep_commands(app, sweep);
    match commands.len() {
        0 => {}
        1 => {
            if let Some(c) = commands.pop() {
                app.run(c);
            }
        }
        n => {
            let label = format!("{} on {n} objects", sweep.column.label());
            app.run(Command::Batch { label: Some(label), commands });
        }
    }
}

/// One shown row of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: ObjectId,
    pub depth: usize,
    /// The object has children (shown or not).
    pub parent: bool,
    /// Its children show.
    pub open: bool,
}

/// The rows to show: the objects of `order` (the scene's tree order of id and depth) that `keep`
/// holds, leaving out those under a closed parent. While searching every match shows, so closed
/// parents open for it.
pub fn shown(order: &[(ObjectId, usize)], keep: &HashSet<ObjectId>, closed: &HashSet<ObjectId>, searching: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    // The depth of the closed row whose subtree is being skipped.
    let mut skip_below: Option<usize> = None;
    for (i, (id, depth)) in order.iter().enumerate() {
        if let Some(d) = skip_below {
            if *depth > d {
                continue;
            }
            skip_below = None;
        }
        let parent = order.get(i + 1).is_some_and(|(_, next)| next > depth);
        let open = searching || !closed.contains(id);
        if parent && !open {
            skip_below = Some(*depth);
        }
        if keep.contains(id) {
            rows.push(Row { id: *id, depth: *depth, parent, open });
        }
    }
    rows
}

/// The rows from `anchor` to `to` in shown order, with `to` last (it becomes the active object).
/// Only `to` when the anchor is not shown.
pub fn range(rows: &[ObjectId], anchor: ObjectId, to: ObjectId) -> Vec<ObjectId> {
    let (Some(a), Some(b)) = (rows.iter().position(|r| *r == anchor), rows.iter().position(|r| *r == to)) else {
        return vec![to];
    };
    if a <= b { rows[a..=b].to_vec() } else { rows[b..=a].iter().rev().copied().collect() }
}

/// Opens (`open`) or closes `id`, or with `branch` every object of its subtree.
pub fn set_open(app: &mut ModelApp, id: ObjectId, open: bool, branch: bool) {
    let ids = if branch { app.doc.scene.subtree(id) } else { vec![id] };
    for i in ids {
        if open {
            app.objects.closed.remove(&i);
        } else {
            app.objects.closed.insert(i);
        }
    }
}

/// Opens every parent above `id`, so its row shows.
pub fn reveal(app: &mut ModelApp, id: ObjectId) {
    let mut cur = app.doc.scene.get(id).and_then(|o| o.parent);
    let mut guard = 0;
    while let Some(p) = cur {
        if guard > 128 {
            break;
        }
        guard += 1;
        app.objects.closed.remove(&p);
        cur = app.doc.scene.get(p).and_then(|o| o.parent);
    }
}

/// Where a row dropped on another lands: before it, after it (as siblings), or under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Before,
    After,
    Under,
}

/// The spot under the pointer at height `y` over a row's `rect`: its top and bottom quarters are
/// the gaps between rows.
pub fn drop_spot(rect: egui::Rect, y: f32) -> Spot {
    let edge = rect.height() * 0.25;
    if y < rect.top() + edge {
        Spot::Before
    } else if y > rect.bottom() - edge {
        Spot::After
    } else {
        Spot::Under
    }
}

/// The drop mark: a line in the gap before or after the row, or a ring around it.
pub fn drop_mark(ui: &egui::Ui, rect: egui::Rect, spot: Spot) {
    let stroke = egui::Stroke::new(2.0, theme::accent());
    let line = |y: f32| ui.painter().line_segment([egui::pos2(rect.left() - 4.0, y), egui::pos2(ui.max_rect().right(), y)], stroke);
    match spot {
        Spot::Before => {
            line(rect.top() - 1.0);
        }
        Spot::After => {
            line(rect.bottom() + 1.0);
        }
        Spot::Under => {
            ui.painter().rect_stroke(rect.expand(1.0), 2.0, egui::Stroke::new(1.5, theme::accent()), egui::StrokeKind::Outside);
        }
    }
}

/// The siblings of `id` (the children of its parent, or the top-level objects), in tree order.
fn siblings(app: &ModelApp, parent: Option<ObjectId>) -> Vec<ObjectId> {
    match parent {
        Some(p) => app.doc.scene.children(p),
        None => app.doc.scene.roots(),
    }
}

/// The command that drops `dragged` at `spot` of the row of `target`.
pub fn place_command(app: &ModelApp, dragged: ObjectId, target: ObjectId, spot: Spot) -> Command {
    if spot == Spot::Under {
        return Command::PlaceInTree { id: dragged, parent: Some(target), index: usize::MAX };
    }
    let parent = app.doc.scene.get(target).and_then(|o| o.parent);
    let others: Vec<ObjectId> = siblings(app, parent).into_iter().filter(|s| *s != dragged).collect();
    let at = others.iter().position(|s| *s == target).unwrap_or(others.len());
    let index = if spot == Spot::After { at + 1 } else { at };
    Command::PlaceInTree { id: dragged, parent, index }
}

/// The command a tree move (Move Up, Down, Out, Under Previous) runs on `id`, or why it cannot.
pub fn move_command(app: &ModelApp, id: ObjectId, op: crate::object_manager::Op) -> Result<Command, String> {
    use crate::object_manager::Op;
    let Some(o) = app.doc.scene.get(id) else { return Err(tl!("Select an object to move")) };
    let parent = o.parent;
    let sibs = siblings(app, parent);
    let at = sibs.iter().position(|s| *s == id).unwrap_or(0);
    match op {
        Op::MoveUp if at == 0 => Err(crate::tlf!("{name} is already first", name = o.name)),
        Op::MoveUp => Ok(Command::PlaceInTree { id, parent, index: at - 1 }),
        Op::MoveDown if at + 1 >= sibs.len() => Err(crate::tlf!("{name} is already last", name = o.name)),
        Op::MoveDown => Ok(Command::PlaceInTree { id, parent, index: at + 1 }),
        Op::MoveOut => {
            let Some(p) = parent else { return Err(crate::tlf!("{name} is already at the top level", name = o.name)) };
            let grand = app.doc.scene.get(p).and_then(|q| q.parent);
            let after = siblings(app, grand).iter().position(|s| *s == p).map_or(usize::MAX, |i| i + 1);
            Ok(Command::PlaceInTree { id, parent: grand, index: after })
        }
        Op::MoveUnderPrevious => match at.checked_sub(1).and_then(|i| sibs.get(i)) {
            Some(prev) => Ok(Command::PlaceInTree { id, parent: Some(*prev), index: usize::MAX }),
            None => Err(crate::tlf!("{name} has no object before it to go under", name = o.name)),
        },
        _ => Err(String::new()),
    }
}

/// The layer stripe at the start of a row: the layer's colour, or nothing off a layer.
pub fn stripe(ui: &mut egui::Ui, layer: Option<[f32; 3]>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(STRIPE, CELL), egui::Sense::hover());
    if let Some(c) = layer {
        let fill = Color32::from_rgb((c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8);
        ui.painter().rect_filled(rect, 1.0, fill);
    }
}

/// The header above the rows: the toggle columns' pictures, each named and with its tooltip, over
/// their cells.
pub fn header(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        stripe(ui, None);
        for column in COLUMNS {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(CELL, CELL), egui::Sense::hover());
            let label = column.header_name();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColumnHeader, true, &label));
            let resp = resp.on_hover_text(column.tip());
            let col = if resp.hovered() { theme::text() } else { theme::text_dim() };
            column.draw(ui.painter(), rect, true, col);
        }
        ui.label(egui::RichText::new(tl!("Name")).small().color(theme::text_dim()));
    });
}

/// The disclosure arrow of a parent row (pointing down when open), or the room for one on a row
/// without children. `Some(shift)` when it was pressed, with whether Shift was held.
pub fn disclosure(ui: &mut egui::Ui, row: &Row, name: &str) -> Option<bool> {
    if !row.parent {
        ui.allocate_exact_size(egui::vec2(CELL - 4.0, CELL), egui::Sense::hover());
        return None;
    }
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(CELL - 4.0, CELL), egui::Sense::click());
    let label = if row.open { crate::tlf!("Collapse {name}", name = name) } else { crate::tlf!("Expand {name}", name = name) };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let resp = resp.on_hover_text(tl!("Show or hide what is under it (Left, Right). Shift-click for the whole branch."));
    let col = if resp.hovered() || resp.has_focus() { theme::text() } else { theme::text_dim() };
    let c = rect.center();
    let pts = if row.open {
        vec![c + egui::vec2(-3.5, -1.5), c + egui::vec2(3.5, -1.5), c + egui::vec2(0.0, 2.5)]
    } else {
        vec![c + egui::vec2(-1.5, -3.5), c + egui::vec2(2.5, 0.0), c + egui::vec2(-1.5, 3.5)]
    };
    ui.painter().add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, 2.0, egui::Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
    }
    resp.clicked().then(|| ui.input(|i| i.modifiers.shift))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: u64) -> Vec<ObjectId> {
        (1..=n).map(ObjectId).collect()
    }

    #[test]
    fn a_closed_parent_hides_its_subtree_and_a_search_opens_it() {
        let i = ids(5);
        // 1 ─ 2 ─ 3, and 4 at the top level with 5 under it.
        let order = vec![(i[0], 0), (i[1], 1), (i[2], 2), (i[3], 0), (i[4], 1)];
        let keep: HashSet<ObjectId> = i.iter().copied().collect();
        let all = shown(&order, &keep, &HashSet::new(), false);
        assert_eq!(all.len(), 5);
        assert!(all[0].parent && all[0].open && !all[2].parent);
        let closed: HashSet<ObjectId> = [i[1]].into_iter().collect();
        let rows: Vec<ObjectId> = shown(&order, &keep, &closed, false).iter().map(|r| r.id).collect();
        assert_eq!(rows, vec![i[0], i[1], i[3], i[4]], "3 is under the closed 2");
        assert!(!shown(&order, &keep, &closed, false)[1].open);
        let rows: Vec<ObjectId> = shown(&order, &keep, &closed, true).iter().map(|r| r.id).collect();
        assert_eq!(rows.len(), 5, "a search shows every match");
    }

    #[test]
    fn a_range_runs_from_the_anchor_to_the_row_and_ends_on_it() {
        let i = ids(4);
        assert_eq!(range(&i, i[1], i[3]), vec![i[1], i[2], i[3]]);
        assert_eq!(range(&i, i[3], i[1]), vec![i[3], i[2], i[1]]);
        assert_eq!(range(&i, ObjectId(99), i[2]), vec![i[2]]);
    }
}
