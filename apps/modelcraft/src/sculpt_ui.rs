//! Sculpt panel sections that go beyond the brush itself: the stroke options, radial copies,
//! presets, surface detail, detail levels and shape layers.

use egui::RichText;
use modelcraft_engine::sculpt::StrokeMode;
use modelcraft_engine::sculpt::preset::{self, BrushPreset};
use modelcraft_engine::{Command, ShapeOp};

use crate::actions::Action;
use crate::app::ModelApp;
use crate::theme;

fn name(ui: &egui::Ui, resp: &egui::Response, label: String) {
    ui.ctx().accesskit_node_builder(resp.id, |n| n.set_label(label));
}

pub fn alpha_label(a: modelcraft_engine::sculpt::Alpha) -> String {
    use modelcraft_engine::sculpt::Alpha;
    match a {
        Alpha::Dots => crate::tl!("Dots"),
        Alpha::Scales => crate::tl!("Scales"),
        Alpha::Cracks => crate::tl!("Cracks"),
        Alpha::Weave => crate::tl!("Weave"),
        Alpha::Pores => crate::tl!("Pores"),
        Alpha::Star => crate::tl!("Star"),
        Alpha::Stripes => crate::tl!("Stripes"),
        Alpha::Hex => crate::tl!("Honeycomb"),
    }
}

fn stroke_label(m: StrokeMode) -> String {
    match m {
        StrokeMode::Spaced => crate::tl!("Spaced"),
        StrokeMode::Dots => crate::tl!("Dots"),
        StrokeMode::Spray { .. } => crate::tl!("Spray"),
        StrokeMode::Trail { .. } => crate::tl!("Trail"),
        StrokeMode::Drag => crate::tl!("Drag out"),
        StrokeMode::Curve => crate::tl!("Curve"),
    }
}

/// Brush options beyond falloff and stamp, in the Stroke section: hard core, stroke mode and
/// spacing, topology, stamp turn.
pub fn stroke_options(app: &mut ModelApp, ui: &mut egui::Ui) {
    egui::Grid::new("brush-more").num_columns(2).show(ui, |ui| {
        ui.label(crate::tl!("Hardness"));
        let r = ui
            .add(egui::Slider::new(&mut app.brush.hardness, 0.0..=1.0))
            .on_hover_text(crate::tl!("How much of the radius keeps full strength before the falloff begins"));
        name(ui, &r, crate::tl!("Brush hardness"));
        ui.end_row();
        ui.label(crate::tl!("Stroke"));
        let r = egui::ComboBox::from_id_salt("stroke-mode").selected_text(stroke_label(app.brush.stroke)).show_ui(ui, |ui| {
            for m in [
                StrokeMode::Spaced,
                StrokeMode::Dots,
                StrokeMode::Spray { scatter: 1.0 },
                StrokeMode::Trail { leash: 1.5 },
                StrokeMode::Drag,
                StrokeMode::Curve,
            ] {
                let on = std::mem::discriminant(&app.brush.stroke) == std::mem::discriminant(&m);
                if ui.selectable_label(on, stroke_label(m)).clicked() {
                    app.brush.stroke = m;
                }
            }
        });
        name(ui, &r.response, crate::tl!("Stroke"));
        ui.end_row();
        match &mut app.brush.stroke {
            StrokeMode::Spray { scatter } => {
                ui.label(crate::tl!("Scatter"));
                let r = ui.add(egui::Slider::new(scatter, 0.0..=5.0));
                name(ui, &r, crate::tl!("Spray scatter"));
                ui.end_row();
            }
            StrokeMode::Trail { leash } => {
                ui.label(crate::tl!("Leash"));
                let r = ui.add(egui::Slider::new(leash, 0.0..=10.0));
                name(ui, &r, crate::tl!("Trail leash"));
                ui.end_row();
            }
            _ => {}
        }
        if !matches!(app.brush.stroke, StrokeMode::Drag | StrokeMode::Dots) {
            ui.label(crate::tl!("Spacing"));
            let r = ui.add(egui::Slider::new(&mut app.brush.spacing, 0.02..=2.0));
            name(ui, &r, crate::tl!("Dab spacing"));
            ui.end_row();
        }
        ui.label(crate::tl!("Topology"));
        ui.vertical(|ui| crate::sculpt_topo_ui::row(app, ui));
        ui.end_row();
        if let Some(turn) = app.brush.stamp.turn_mut() {
            ui.label(crate::tl!("Stamp turn"));
            let mut deg = turn.to_degrees();
            let r = ui.add(egui::Slider::new(&mut deg, -180.0..=180.0).suffix("°"));
            name(ui, &r, crate::tl!("Stamp turn"));
            *turn = deg.to_radians();
            ui.end_row();
        }
    });
}

/// Radial copies of every dab, in the Symmetry section.
pub fn radial(app: &mut ModelApp, ui: &mut egui::Ui) {
    egui::Grid::new("brush-radial").num_columns(2).show(ui, |ui| {
        ui.label(crate::tl!("Radial copies"));
        ui.horizontal(|ui| {
            let mut n = u32::from(app.brush.symmetry.radial.max(1));
            let r = ui
                .add(egui::DragValue::new(&mut n).speed(0.1).range(1..=u32::from(modelcraft_engine::sculpt::brush::MAX_RADIAL)))
                .on_hover_text(crate::tl!("Repeat every dab this many times around an axis of the object (1: off)"));
            name(ui, &r, crate::tl!("Radial copies"));
            app.brush.symmetry.radial = if n <= 1 { 0 } else { n.min(255) as u8 };
            let axes = ["X", "Y", "Z"];
            let now = axes.get(app.brush.symmetry.radial_axis as usize).copied().unwrap_or("Y");
            let r = egui::ComboBox::from_id_salt("radial-axis").width(36.0).selected_text(now).show_ui(ui, |ui| {
                for (k, axis) in axes.iter().enumerate() {
                    ui.selectable_value(&mut app.brush.symmetry.radial_axis, k as u8, *axis);
                }
            });
            name(ui, &r.response, crate::tl!("Radial axis"));
        });
        ui.end_row();
    });
}

/// The built-in and saved brush presets, with the save and remove buttons (the Presets section).
pub fn presets(app: &mut ModelApp, ui: &mut egui::Ui) {
    let builtin = preset::builtin();
    let mut pick: Option<BrushPreset> = None;
    let mut remove: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        for p in &builtin {
            let r = ui.button(crate::tl!(p.name.as_str()));
            name(ui, &r, crate::tlf!("{name}, brush preset", name = crate::tl!(p.name.as_str())));
            if r.clicked() {
                pick = Some(p.clone());
            }
        }
        for (i, p) in app.user_presets.iter().enumerate() {
            let r = ui.button(&p.name).on_hover_text(crate::tl!("Your preset. Right-click or press Delete to remove it."));
            name(ui, &r, crate::tlf!("{name}, your brush preset", name = p.name));
            if r.clicked() {
                pick = Some(p.clone());
            }
            if r.secondary_clicked() || (r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Delete))) {
                remove = Some(i);
            }
        }
    });
    if let Some(p) = pick {
        app.brush = p.apply(&app.brush);
        app.status = crate::tlf!("{name} preset", name = p.name);
    }
    if let Some(i) = remove {
        let gone = app.user_presets.remove(i);
        app.store_prefs();
        app.status = crate::tlf!("Removed the preset {name}", name = gone.name);
    }
    ui.horizontal(|ui| {
        let key = ui.scope_id().with("preset-name");
        let mut text = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(110.0).hint_text(crate::tl!("Preset name")));
        name(ui, &r, crate::tl!("Preset name"));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let save = ui.button(crate::tl!("Save Preset")).on_hover_text(crate::tl!("Keep the current brush under this name"));
        if (save.clicked() || enter) && !text.trim().is_empty() {
            let p = BrushPreset::new(&text, &app.brush);
            let label = p.name.clone();
            app.status = if preset::upsert(&mut app.user_presets, p) {
                app.store_prefs();
                text.clear();
                crate::tlf!("Saved the preset {name}", name = label)
            } else {
                crate::tl!("The preset list is full")
            };
        }
        ui.data_mut(|d| d.insert_temp(key, text));
    });
}

/// Live detail size the app starts with, as a share of the brush radius.
const LIVE_DETAIL_SHARE: f32 = 0.15;
/// Cells along the longest side of the object for a new even remesh.
const REMESH_CELLS: f32 = 96.0;

/// The live-detail edge length for a stroke with this radius (None: off, or not possible on
/// this object right now; the status bar then says why).
pub fn live_detail_edge(app: &mut ModelApp, radius: f32) -> Option<f32> {
    let share = app.brush.live_detail?;
    let id = app.doc.sculpt.as_ref().map(|s| s.id)?;
    if let Some(why) = app.doc.live_detail_blocked(id) {
        app.status = crate::tlf!("Live detail is off for this stroke: {reason}", reason = crate::tl!(why));
        return None;
    }
    Some(share.clamp(0.02, 1.0) * radius)
}

pub fn toggle_live_detail(app: &mut ModelApp) {
    app.brush.live_detail = if app.brush.live_detail.is_some() { None } else { Some(LIVE_DETAIL_SHARE) };
    app.status =
        if app.brush.live_detail.is_some() { crate::tl!("Live detail on: strokes add triangles under the brush") } else { crate::tl!("Live detail off") };
}

/// Add an even-remesh step to the object being sculpted (or the selected mesh) and carry on
/// sculpting on the result.
pub fn even_remesh(app: &mut ModelApp) {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id).or_else(|| app.active_mesh()) else {
        app.status = crate::tl!("Select a mesh first");
        return;
    };
    let sculpting = app.doc.sculpt.is_some();
    app.doc.sync_sculpt();
    let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
    let (lo, hi) = mesh.bounds();
    let cell = ((hi - lo).max_element() / REMESH_CELLS).max(modelcraft_engine::ops::remesh::min_cell(&mesh));
    if let Err(e) = modelcraft_engine::ops::remesh::even_remesh(&mesh, cell) {
        app.status = crate::tlf!("{action} failed: {error}", action = Action::EvenRemesh.label(), error = e);
        return;
    }
    if sculpting {
        let _ = app.doc.execute(Command::EndSculpt);
    }
    app.run(Command::AddStep { id, op: modelcraft_engine::scene::StepOp::EvenRemesh { cell } });
    if sculpting {
        app.begin_sculpt();
    }
    app.status = crate::tlf!("Even remesh: {count} quads", count = app.doc.eval.evaluate(&app.doc.scene, id).mesh.face_count());
}

/// Fill every hole of the object being sculpted (or the selected mesh) as a history step, and
/// carry on sculpting on the result. Says so when there is nothing to fill.
pub fn close_holes(app: &mut ModelApp) {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id).or_else(|| app.active_mesh()) else {
        app.status = crate::tl!("Select a mesh first");
        return;
    };
    let sculpting = app.doc.sculpt.is_some();
    app.doc.sync_sculpt();
    let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
    match modelcraft_engine::ops::holes::close_holes(&mesh, 0) {
        Err(e) => app.status = crate::tlf!("{action} failed: {error}", action = Action::CloseHoles.label(), error = e),
        Ok((_, n)) if n.filled == 0 => app.status = crate::tl!("The mesh has no holes"),
        Ok((_, n)) => {
            // The step and the sculpt layer sculpting resumes on undo together.
            let label = Action::CloseHoles.label();
            app.doc.begin_group(&label);
            if sculpting {
                let _ = app.doc.execute(Command::EndSculpt);
            }
            app.run(Command::AddStep { id, op: modelcraft_engine::scene::StepOp::CloseHoles { max_edges: 0 } });
            if sculpting {
                app.begin_sculpt();
            }
            app.doc.end_group(false);
            app.status = crate::tlf!("Close holes: {count} filled", count = n.filled);
        }
    }
}

/// Live detail, detail levels and shape layers of the object being sculpted, each in its own
/// section (nothing outside a session).
pub fn layers(app: &mut ModelApp, ui: &mut egui::Ui) {
    let Some(id) = app.doc.sculpt.as_ref().map(|s| s.id) else { return };
    // No sync here: the panel reads the layer's level and shape layers, which strokes do not
    // change. Syncing every frame copied the whole mesh into the scene during a stroke and made
    // everything that evaluates the object rebuild it (64 ms a frame at 2 M triangles).
    crate::panels::section(ui, "sculpt-surface", crate::tl!("Surface Detail"), |ui| surface_detail(app, ui, id));
    let Some(layer) = app.doc.sculpt_layer(id).cloned() else { return };
    crate::panels::section(ui, "sculpt-levels", crate::tl!("Detail Levels"), |ui| detail_levels(app, ui, id, &layer));
    crate::panels::section(ui, "sculpt-shapes", crate::tl!("Shape Layers"), |ui| shape_layers(app, ui, id, &layer));
}

fn surface_detail(app: &mut ModelApp, ui: &mut egui::Ui, id: modelcraft_engine::scene::ObjectId) {
    let ctx = ui.ctx().clone();
    let mut on = app.brush.live_detail.is_some();
    let tip = format!("{} ({})", crate::tl!("Strokes split the triangles under the brush down to the detail size"), Action::LiveDetail.shortcut_text(app));
    if ui.checkbox(&mut on, Action::LiveDetail.label()).on_hover_text(tip).changed() {
        app.act(&ctx, Action::LiveDetail);
    }
    if let Some(share) = &mut app.brush.live_detail {
        ui.horizontal(|ui| {
            ui.label(crate::tl!("Detail size"));
            let mut pct = *share * 100.0;
            let r = ui
                .add(egui::DragValue::new(&mut pct).speed(0.5).range(2.0..=100.0).suffix(" %").max_decimals(0))
                .on_hover_text(crate::tl!("Longest edge left under the brush, as a share of the brush radius"));
            name(ui, &r, crate::tl!("Detail size"));
            if r.changed() {
                *share = pct / 100.0;
            }
        });
        let tip = crate::tl!("Strokes also merge edges much shorter than the detail size and turn edges to even out the triangles");
        ui.checkbox(&mut app.brush.live_collapse, crate::tl!("Collapse short edges")).on_hover_text(tip);
        if let Some(why) = app.doc.live_detail_blocked(id) {
            ui.label(RichText::new(crate::tl!(why)).color(theme::text_dim()).small());
            // Detail levels: one action away from working.
            if app.doc.sculpt_layer(id).is_some_and(|l| l.level != 0 || !l.finer.is_empty()) {
                let tip = crate::tl!("Keep the detail level shown as the mesh being sculpted and drop the others");
                if ui.button(Action::DetailFlatten.label()).on_hover_text(tip).clicked() {
                    app.act(&ctx, Action::DetailFlatten);
                }
            }
        }
    }
    if ui.button(Action::EvenRemesh.label()).on_hover_text(crate::tl!("Rebuild the surface as even quads (closed meshes; keeps the volume)")).clicked() {
        app.act(&ctx, Action::EvenRemesh);
    }
    if ui.button(Action::CloseHoles.label()).on_hover_text(crate::tl!("Fill every hole so the mesh is closed")).clicked() {
        app.act(&ctx, Action::CloseHoles);
    }
}

/// The detail levels as a small list, a row per level with the current one marked (Enter or a
/// click on another row steps there, one level a step), then the level commands and the morph
/// target.
fn detail_levels(app: &mut ModelApp, ui: &mut egui::Ui, id: modelcraft_engine::scene::ObjectId, layer: &modelcraft_engine::scene::SculptLayer) {
    let ctx = ui.ctx().clone();
    let triangles = app.doc.sculpt.as_ref().map(|s| s.mesh.live_triangle_count()).unwrap_or(0);
    let top = layer.level as usize + layer.finer.len();
    let mut go: Option<usize> = None;
    crate::panels::list(ui, "sculpt-level-list", top + 1, |ui, row| {
        let current = row == layer.level as usize;
        let text = if current {
            crate::tlf!("Level {level}, {triangles} triangles", level = row, triangles = triangles)
        } else if row > layer.level as usize {
            crate::tlf!("Level {level}, kept", level = row)
        } else {
            crate::tlf!("Level {level}", level = row)
        };
        if crate::panels::list_row(ui, current, text).clicked() && !current {
            go = Some(row);
        }
    });
    if let Some(target) = go {
        // One level a step, as the Up and Down commands go; the first refusal stops and says why.
        let here = layer.level as usize;
        let a = if target > here { Action::DetailUp } else { Action::DetailDown };
        for _ in 0..target.abs_diff(here) {
            let before = app.doc.sculpt_layer(id).map(|l| l.level);
            app.act(&ctx, a);
            if app.doc.sculpt_layer(id).map(|l| l.level) == before {
                break;
            }
        }
    }
    if !layer.finer.is_empty() {
        ui.label(RichText::new(crate::tlf!("{count} finer levels kept", count = layer.finer.len())).color(theme::text_dim()).small());
    }
    ui.horizontal_wrapped(|ui| {
        for a in [Action::DetailDown, Action::DetailUp, Action::DetailReconstruct] {
            let tip = format!("{} ({})", a.label(), a.shortcut_text(app));
            if ui.button(a.label()).on_hover_text(tip).clicked() {
                app.act(&ctx, a);
            }
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new(crate::tl!("Morph target")).strong());
    let stored = layer.morph.len() == layer.positions.len() && !layer.morph.is_empty();
    ui.label(
        RichText::new(if stored { crate::tl!("Stored: the Restore brush brings the surface back to it") } else { crate::tl!("None stored") })
            .color(theme::text_dim())
            .small(),
    );
    ui.horizontal_wrapped(|ui| {
        use modelcraft_engine::MorphOp;
        for (op, on) in [(MorphOp::Store, true), (MorphOp::Clear, stored), (MorphOp::Switch, stored)] {
            let a = Action::Morph(op);
            if ui.add_enabled(on, egui::Button::new(a.label())).clicked() {
                app.act(&ctx, a);
            }
        }
    });
}

/// The shape layers as a small list: a row for the base sculpt and one per layer, its switch
/// marking the one strokes go into, then its strength, Merge and Remove.
fn shape_layers(app: &mut ModelApp, ui: &mut egui::Ui, id: modelcraft_engine::scene::ObjectId, layer: &modelcraft_engine::scene::SculptLayer) {
    let ctx = ui.ctx().clone();
    if ui.button(Action::ShapeAdd.label()).clicked() {
        app.act(&ctx, Action::ShapeAdd);
    }
    if layer.shapes.is_empty() {
        ui.label(RichText::new(crate::tl!("No shape layers: Add Shape Layer records strokes into one.")).color(theme::text_dim()).small());
        return;
    }
    let mut op: Option<ShapeOp> = None;
    let rows = layer.shapes.len() + 1;
    crate::panels::list(ui, "sculpt-shape-list", rows, |ui, row| {
        if row == 0 {
            let r = ui.radio(layer.active_shape.is_none(), crate::tl!("Base sculpt")).on_hover_text(crate::tl!("Strokes change the sculpt itself"));
            if r.clicked() {
                op = Some(ShapeOp::Select { index: None });
            }
            return;
        }
        let i = (row - 1) as u32;
        let Some(sh) = layer.shapes.get(row - 1) else { return };
        ui.horizontal(|ui| {
            let r = ui.radio(layer.active_shape == Some(i), &sh.name).on_hover_text(crate::tl!("Record strokes into this shape layer"));
            name(ui, &r, crate::tlf!("{name}, shape layer", name = sh.name));
            if r.clicked() {
                op = Some(ShapeOp::Select { index: Some(i) });
            }
            // The value commits once, when the drag or the typing ends: one undo step per edit.
            let key = ui.scope_id().with(("shape-strength", id.0, i));
            let mut v = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(sh.strength);
            let r = ui.add(egui::DragValue::new(&mut v).speed(0.01).range(-1.0..=1.0).max_decimals(2));
            name(ui, &r, crate::tlf!("Strength of {name}", name = sh.name));
            if r.changed() && r.dragged() {
                ui.data_mut(|d| d.insert_temp(key, v));
            } else if r.drag_stopped() || r.changed() {
                ui.data_mut(|d| d.remove::<f32>(key));
                if v != sh.strength {
                    op = Some(ShapeOp::Strength { index: i, strength: v });
                }
            }
            let r = ui.small_button(crate::tl!("Merge")).on_hover_text(crate::tl!("Keep the shape and drop the layer"));
            name(ui, &r, crate::tlf!("Merge {name}", name = sh.name));
            if r.clicked() {
                op = Some(ShapeOp::Merge { index: i });
            }
            let r = ui.small_button(crate::tl!("Remove")).on_hover_text(crate::tl!("Remove the layer and its shape"));
            name(ui, &r, crate::tlf!("Remove {name}", name = sh.name));
            if r.clicked() {
                op = Some(ShapeOp::Remove { index: i });
            }
        });
    });
    if let Some(op) = op {
        app.run(Command::SculptShape { id, op });
    }
}
