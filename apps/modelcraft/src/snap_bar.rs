//! The main toolbar's Axes, Pivot and Snap items: two compact menu buttons (the gizmo's axes and
//! what rotate and scale turn around) and the Snap toggle with a popover of its options (the
//! steps, snapping to geometry, Measure). Everything here is also a command in the palette and in
//! View ▸ Snapping and Axes ([`crate::snap_ui`]).

use craft_ui::primitives::IconSpec;

use crate::actions::Action;
use crate::app::{ModelApp, Workspace};
use crate::snap_ui::{GizmoSpace, Op, PivotMode};
use crate::toolbar::Item;

fn svg(name: &'static str) -> IconSpec<'static> {
    IconSpec::svg(craft_behavior::IconId::new(name))
}

/// One radio row of a menu that runs `op`, checked when it is on.
fn radio(app: &mut ModelApp, ui: &mut egui::Ui, op: Op) {
    let on = crate::snap_ui::is_on(app, op);
    let label = match op {
        Op::Space(s) => s.label(),
        Op::Pivot(p) => p.label(),
        other => other.label(),
    };
    if ui.radio(on, label).clicked() {
        crate::snap_ui::run(app, op);
        ui.close();
    }
}

/// The short name of an axes choice, shown beside the Axes button.
fn space_short(s: GizmoSpace) -> String {
    match s {
        GizmoSpace::World => tl!("World"),
        GizmoSpace::Local => tl!("Local"),
        GizmoSpace::Parent => tl!("Parent"),
        GizmoSpace::Normal => tl!("Normal"),
    }
}

/// The short name of a pivot mode, shown beside the Pivot button.
fn pivot_short(p: PivotMode) -> String {
    match p {
        PivotMode::ActiveObject => tl!("Active"),
        PivotMode::SelectionCentre => tl!("Centre"),
        PivotMode::EachOwn => tl!("Own"),
    }
}

/// The Axes, Pivot and Snap items, in sections 1 and 2 of the toolbar.
pub fn items<'a>(app: &ModelApp) -> Vec<Item<'a>> {
    let space = app.snaps.space.label();
    let pivot = app.snaps.pivot.label();
    let axes = Item::menu("axes", crate::glyphs::spec(crate::glyphs::Glyph::Axes), tl!("Axes"), crate::tlf!("Axes: {space}", space = space), |app, ui| {
        for s in GizmoSpace::ALL {
            radio(app, ui, Op::Space(s));
        }
    })
    .value(space_short(app.snaps.space))
    .section(1);
    let pivots = Item::menu("pivot", crate::glyphs::spec(crate::glyphs::Glyph::Pivot), tl!("Pivot"), crate::tlf!("Pivot: {mode}", mode = pivot), |app, ui| {
        for p in PivotMode::ALL {
            radio(app, ui, Op::Pivot(p));
        }
        ui.label(egui::RichText::new(tl!("What rotate and scale turn around when several objects are selected")).color(crate::theme::text_dim()).small());
    })
    .value(pivot_short(app.snaps.pivot))
    .section(1)
    .disabled((app.mode != crate::app::SelectMode::Object).then(|| tl!("Components turn around the centre of the selection")));
    let snap_tip = crate::tool_rail::with_key(app, Action::ToggleSnap.label(), Action::ToggleSnap);
    let snap_off = (app.workspace == Workspace::Sculpt).then(|| tl!("Snapping applies to the transform tools"));
    let snap = crate::action_icons::spec(Action::ToggleSnap).unwrap_or_else(|| svg("snap"));
    let toggle = Item::tool(Action::ToggleSnap, snap, tl!("Snap"), snap_tip, app.snap).section(2).disabled(snap_off);
    let options =
        Item::popover("snap-options", svg("chevron_down"), tl!("Snap Options"), tl!("Snapping steps, snapping to geometry and Measure"), popover).section(2);
    vec![axes, pivots, toggle, options]
}

/// The Snap popover: the steps (the same values as Preferences ▸ Snapping), snapping to
/// vertices, edges and surfaces, and Measure.
fn popover(app: &mut ModelApp, ui: &mut egui::Ui) {
    let mut on = app.snap;
    if ui.checkbox(&mut on, tl!("Snap to Steps")).changed() {
        app.snap = on;
    }
    let u = app.unit;
    let (mut mv, mut rot, mut sc) = app.snap_steps;
    let mut mv_shown = mv * u.per_metre();
    egui::Grid::new("snap-steps").num_columns(2).show(ui, |ui| {
        ui.label(tl!("Move step"));
        let r = ui.add(egui::DragValue::new(&mut mv_shown).range(0.0001..=100_000.0).speed(0.01).suffix(u.suffix()));
        crate::panels::set_name(ui, &r, tl!("Move step"));
        if r.changed() {
            mv = mv_shown / u.per_metre();
        }
        ui.end_row();
        ui.label(tl!("Rotate step"));
        let r = ui.add(egui::DragValue::new(&mut rot).range(0.01..=180.0).speed(0.5).suffix("°"));
        crate::panels::set_name(ui, &r, tl!("Rotate step"));
        ui.end_row();
        ui.label(tl!("Scale step"));
        let r = ui.add(egui::DragValue::new(&mut sc).range(0.001..=10.0).speed(0.01));
        crate::panels::set_name(ui, &r, tl!("Scale step"));
        ui.end_row();
    });
    if (mv, rot, sc) != app.snap_steps && mv > 0.0 && rot > 0.0 && sc > 0.0 {
        app.snap_steps = (mv, rot, sc);
    }
    ui.separator();
    for op in [Op::SnapVertices, Op::SnapEdges, Op::SnapSurfaces] {
        let mut on = crate::snap_ui::is_on(app, op);
        if ui.checkbox(&mut on, op.label()).changed() {
            crate::snap_ui::run(app, op);
        }
    }
    ui.separator();
    let measuring = app.snaps.measuring;
    if ui.add(egui::Button::selectable(measuring, Op::Measure.label())).clicked() {
        crate::snap_ui::run(app, Op::Measure);
    }
    if ui.add_enabled(app.snaps.measurement.a.is_some(), egui::Button::new(Op::ClearMeasure.label())).clicked() {
        crate::snap_ui::run(app, Op::ClearMeasure);
    }
}
