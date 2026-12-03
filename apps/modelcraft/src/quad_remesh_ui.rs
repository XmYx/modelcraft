//! Quad Remesh: rebuild the selected mesh (or the one being sculpted) as a new object of quads
//! whose edge loops follow its shape, its creases and the selected guide edges.
//!
//! The window is opened from the Mesh menu (Polygons and Normals), the Sculpt menu and the
//! command palette. It takes the focus on its first field, names every field, runs on Enter
//! (Shift+Enter while a field has the focus) and closes with Escape. It runs one
//! [`Command::QuadRemesh`], so one undo step removes the new object. In the Sculpt workspace
//! sculpting moves on to the new object.

use modelcraft_engine::Command;
use modelcraft_engine::ops::quad_remesh::{QuadRemeshOptions, report_of};
use modelcraft_engine::scene::{ObjectId, ObjectKind};

use crate::app::{ModelApp, SelectMode};
use crate::panels::set_name;
use crate::sim_ui::check;

/// What the Quad Remesh window is set to.
#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    /// The object remeshed.
    pub source: ObjectId,
    /// Aim for a face count (`faces`) rather than an edge length.
    pub by_count: bool,
    pub faces: u32,
    pub edge_length: f32,
    pub crease_angle: f32,
    /// Make the edge loops follow the selected edges.
    pub guides: bool,
    pub symmetry: bool,
    /// The selected edges when the window opened (edge mode on the source).
    pub guide_edges: Vec<u32>,
    focus_pending: bool,
}

/// The mesh Quad Remesh works on: the one being sculpted, else the selected mesh.
fn source(app: &ModelApp) -> Option<ObjectId> {
    if let Some(s) = &app.doc.sculpt {
        return Some(s.id);
    }
    app.active().filter(|id| matches!(app.doc.scene.get(*id).map(|o| &o.kind), Some(ObjectKind::Mesh { .. } | ObjectKind::SmoothCage { .. })))
}

/// Open the window for the mesh being sculpted or the selected mesh.
pub fn open(app: &mut ModelApp) {
    let Some(id) = source(app) else {
        app.status = tl!("Select a mesh to remesh first");
        return;
    };
    // Sculpting carries on after the remesh: bring the sculpt into the scene first.
    app.doc.sync_sculpt();
    let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
    let defaults = QuadRemeshOptions::default();
    // A typed edge length starts at what the default face count would give.
    let (tris, _) = mesh.triangulate();
    let area: f32 = tris
        .iter()
        .map(|t| {
            let p = |i: u32| mesh.positions().get(i as usize).copied().unwrap_or_default();
            (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5
        })
        .sum();
    let edge_length = (area / defaults.target_faces as f32).sqrt();
    let guide_edges: Vec<u32> =
        if app.mode == SelectMode::Edge && app.edit_target() == Some(id) { app.components.iter().copied().collect() } else { Vec::new() };
    app.quad_remesh = Some(Dialog {
        source: id,
        by_count: true,
        faces: defaults.target_faces,
        edge_length: if edge_length.is_finite() && edge_length > 0.0 { edge_length } else { 0.1 },
        crease_angle: defaults.crease_angle,
        guides: !guide_edges.is_empty(),
        symmetry: false,
        guide_edges,
        focus_pending: true,
    });
    app.status = tl!("Quad Remesh: set the density, then Remesh (Enter); Escape closes");
}

impl Dialog {
    /// The command the window runs.
    pub fn command(&self) -> Command {
        Command::QuadRemesh {
            id: self.source,
            target_faces: if self.by_count { self.faces } else { 0 },
            edge_length: self.edge_length,
            crease_angle: self.crease_angle,
            guides: if self.guides { self.guide_edges.clone() } else { Vec::new() },
            symmetry: self.symmetry,
        }
    }
}

/// The Quad Remesh window (drawn every frame while it is open).
pub fn window(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut w) = app.quad_remesh.take() else { return };
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.status = tl!("Quad Remesh closed");
        return;
    }
    let (mut go, mut cancel) = (false, false);
    egui::Window::new(tl!("Quad Remesh")).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_TOP, [-12.0, 60.0]).show(ctx, |ui| {
        ui.label(tl!("Rebuilds the surface as a new object of quads that follow its shape."));
        let mut fields = Vec::new();
        check(ui, &mut w.by_count, tl!("Aim for a face count"));
        egui::Grid::new("quad-remesh-grid").num_columns(2).show(ui, |ui| {
            if w.by_count {
                ui.label(tl!("Target faces"));
                let r = ui.add(
                    egui::DragValue::new(&mut w.faces)
                        .speed(10.0)
                        .range(modelcraft_engine::ops::quad_remesh::MIN_TARGET_FACES..=modelcraft_engine::ops::quad_remesh::MAX_TARGET_FACES),
                );
                set_name(ui, &r, tl!("Target faces"));
                fields.push(r);
            } else {
                ui.label(tl!("Edge length"));
                let r = ui.add(egui::DragValue::new(&mut w.edge_length).speed(0.001).range(0.000_01..=100_000.0).max_decimals(5));
                set_name(ui, &r, tl!("Edge length"));
                fields.push(r);
            }
            ui.end_row();
            ui.label(tl!("Crease angle"));
            let r = ui.add(egui::DragValue::new(&mut w.crease_angle).speed(0.5).range(0.0..=180.0).suffix("°"));
            set_name(ui, &r, tl!("Crease angle"));
            fields.push(r);
            ui.end_row();
        });
        let guides = crate::tlf!("Follow the selected edges ({count})", count = w.guide_edges.len());
        ui.add_enabled_ui(!w.guide_edges.is_empty(), |ui| check(ui, &mut w.guides, guides));
        check(ui, &mut w.symmetry, tl!("Mirror-symmetric across X"));
        if w.focus_pending
            && let Some(first) = fields.first()
        {
            first.request_focus();
            w.focus_pending = false;
        }
        ui.horizontal(|ui| {
            let r = ui.button(tl!("Remesh"));
            set_name(ui, &r, tl!("Remesh"));
            go |= r.clicked();
            cancel |= ui.button(tl!("Cancel")).clicked();
        });
        let typed = fields.iter().any(|r| r.lost_focus());
        let nothing_focused = ui.ctx().memory(|m| m.focused()).is_none();
        go |= ui.input(|i| i.key_pressed(egui::Key::Enter) && (i.modifiers.shift || (nothing_focused && !typed)));
    });
    if cancel {
        app.status = tl!("Quad Remesh closed");
        return;
    }
    if go && app.run(w.command()) {
        if let Some(id) = app.selection.first().copied() {
            // In the Sculpt workspace sculpting carries on on the new object.
            app.select_only(id);
            let mesh = app.doc.eval.evaluate(&app.doc.scene, id).mesh;
            let r = report_of(&mesh);
            app.status =
                crate::tlf!("Quad Remesh: {faces} faces, {percent}% quads, as a new object", faces = r.faces, percent = format!("{:.0}", r.quad_percent()));
        }
        return;
    }
    app.quad_remesh = Some(w);
}
