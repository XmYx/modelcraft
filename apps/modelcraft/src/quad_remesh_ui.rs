//! Quad Remesh: rebuild the selected mesh (or the one being sculpted) as a new object of quads
//! whose edge loops follow its shape, its creases, the selected guide edges and the spline
//! objects picked in the window, with smaller or larger faces where the sculpt mask or the
//! vertex colours say.
//!
//! The window is opened from the Mesh menu (Polygons and Normals), the Sculpt menu and the
//! command palette. It takes the focus on its first field, names every field, runs on Enter
//! (Shift+Enter while a field has the focus) and closes with Escape. The remesh runs on a worker
//! thread (the pattern of Bake Maps): a named progress bar shows how far it is, and Stop or
//! Escape stops it. The finished result is handed to the document and applied as one
//! [`Command::QuadRemesh`] on the UI thread, so one undo step removes the new object and a
//! replay of the journal computes the same mesh. In the Sculpt workspace sculpting moves on to
//! the new object.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use egui::RichText;
use modelcraft_engine::ops::quad_remesh::{DensitySource, DensitySpec, MAX_DENSITY_RANGE, QuadRemeshOptions, QuadReport, quad_remesh_with, report_of};
use modelcraft_engine::ops::{OpError, PolyMesh};
use modelcraft_engine::quad_remesh::MAX_GUIDE_SPLINES;
use modelcraft_engine::scene::{ObjectId, ObjectKind};
use modelcraft_engine::{Command, QuadRemeshJob};

use crate::app::{ModelApp, SelectMode};
use crate::panels::set_name;
use crate::sim_ui::check;
use crate::theme;

/// A spline object the edge loops may follow.
#[derive(Clone, Debug, PartialEq)]
pub struct SplineGuide {
    pub id: ObjectId,
    pub name: String,
    pub follow: bool,
}

type Finished = Result<(PolyMesh, QuadReport), OpError>;

/// A remesh running on the worker thread.
#[derive(Debug)]
pub struct Running {
    cancel: Arc<AtomicBool>,
    /// Thousandths done.
    progress: Arc<AtomicU32>,
    rx: Mutex<Receiver<Finished>>,
    handle: Option<JoinHandle<()>>,
    job: QuadRemeshJob,
    cmd: Command,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// What the Quad Remesh window is set to.
#[derive(Debug)]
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
    /// Smaller and larger faces by region.
    pub density: bool,
    /// Where the density comes from: the sculpt mask or the vertex colours.
    pub density_source: DensitySource,
    pub density_strength: f32,
    /// Largest size factor (faces from `1 / range` to `range` times the base edge length).
    pub density_range: f32,
    pub density_invert: bool,
    /// The spline objects of the scene; the checked ones are followed.
    pub splines: Vec<SplineGuide>,
    job: Option<Running>,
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
    if app.quad_remesh.as_ref().is_some_and(Dialog::busy) {
        app.status = tl!("A quad remesh is already running");
        return;
    }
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
    // Spline objects selected when the window opens are followed from the start.
    let splines: Vec<SplineGuide> = app
        .doc
        .scene
        .objects()
        .iter()
        .filter(|o| matches!(o.kind, ObjectKind::Spline { .. }))
        .take(MAX_GUIDE_SPLINES)
        .map(|o| SplineGuide { id: o.id, name: o.name.clone(), follow: app.selection.contains(&o.id) })
        .collect();
    // Vertex colours and no sculpt mask: start on the colours.
    let has_mask = app.doc.sculpt_layer(id).is_some_and(|l| l.mask.iter().any(|m| *m > 0.0));
    let density_source = if mesh.has_colors() && !has_mask { DensitySource::VertexColor } else { DensitySource::Mask };
    app.quad_remesh = Some(Dialog {
        source: id,
        by_count: true,
        faces: defaults.target_faces,
        edge_length: if edge_length.is_finite() && edge_length > 0.0 { edge_length } else { 0.1 },
        crease_angle: defaults.crease_angle,
        guides: !guide_edges.is_empty(),
        symmetry: false,
        guide_edges,
        density: false,
        density_source,
        density_strength: 1.0,
        density_range: 2.0,
        density_invert: false,
        splines,
        job: None,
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
            density: self.density.then(|| DensitySpec {
                source: self.density_source,
                weights: Vec::new(),
                strength: self.density_strength,
                invert: self.density_invert,
                range: self.density_range,
            }),
            guide_splines: self.splines.iter().filter(|s| s.follow).map(|s| s.id).collect(),
        }
    }

    /// A remesh is running.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The share done (0..1) while a remesh runs.
    pub fn progress(&self) -> Option<f32> {
        self.job.as_ref().map(|j| j.progress.load(Ordering::Relaxed) as f32 / 1000.0)
    }

    /// Ask the running remesh to stop (it stops at its next check, between smoothing sweeps).
    pub fn stop(&self) {
        if let Some(j) = &self.job {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Start the remesh of the window's settings on a worker thread. True when the window is done
/// (no worker could be started and the remesh ran here instead).
fn start(app: &mut ModelApp, w: &mut Dialog, ctx: &egui::Context) -> bool {
    let cmd = w.command();
    let job = match app.doc.quad_remesh_job(&cmd) {
        Ok(j) => j,
        Err(e) => {
            app.status = crate::tlf!("Quad remesh failed: {error}", error = e);
            return false;
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let progress = Arc::new(AtomicU32::new(0));
    let (tx, rx) = channel::<Finished>();
    let (c, p, mesh, options, repaint) = (cancel.clone(), progress.clone(), job.mesh.clone(), job.options.clone(), ctx.clone());
    let spawned = std::thread::Builder::new().name("quad-remesh".into()).spawn(move || {
        // The window polls (and redraws the bar) every 100 ms; only the end asks for a frame.
        let mut report = |f: f32| {
            p.store((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
            !c.load(Ordering::Relaxed)
        };
        let _ = tx.send(quad_remesh_with(&mesh, &options, &mut report));
        repaint.request_repaint();
    });
    match spawned {
        Ok(handle) => {
            w.job = Some(Running { cancel, progress, rx: Mutex::new(rx), handle: Some(handle), job, cmd });
            app.status = tl!("Quad Remesh: working… Stop or Escape stops it");
            false
        }
        // No worker: remesh here, in one go.
        Err(_) => {
            let done = app.run(cmd);
            if done {
                finished(app, None);
            }
            done
        }
    }
}

/// After the command ran: select the new object and say what it is.
fn finished(app: &mut ModelApp, report: Option<QuadReport>) {
    if let Some(id) = app.selection.first().copied() {
        // In the Sculpt workspace sculpting carries on on the new object.
        app.select_only(id);
        let r = report.unwrap_or_else(|| report_of(&app.doc.eval.evaluate(&app.doc.scene, id).mesh));
        app.status =
            crate::tlf!("Quad Remesh: {faces} faces, {percent}% quads, as a new object", faces = r.faces, percent = format!("{:.0}", r.quad_percent()));
    }
}

/// Take a finished run and apply it as the command. True when the window is done.
fn poll(app: &mut ModelApp, w: &mut Dialog, ctx: &egui::Context) -> bool {
    let msg = {
        let Some(j) = &w.job else { return false };
        let rx = j.rx.lock().unwrap_or_else(|p| p.into_inner());
        match rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(OpError::Cancelled)),
        }
    };
    let Some(result) = msg else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return false;
    };
    let Some(running) = w.job.take() else { return false };
    let (cmd, job) = (running.cmd.clone(), running.job.clone());
    drop(running);
    match result {
        Ok((mesh, report)) => {
            app.doc.ready_quad_remesh(job, mesh);
            let done = app.run(cmd);
            if done {
                finished(app, Some(report));
            }
            done
        }
        Err(OpError::Cancelled) => {
            app.status = tl!("Quad Remesh stopped; nothing was made");
            false
        }
        Err(e) => {
            app.status = crate::tlf!("Quad remesh failed: {error}", error = e);
            false
        }
    }
}

/// The density settings: a check box, then the source, strength, range and invert.
fn density_ui(ui: &mut egui::Ui, w: &mut Dialog, fields: &mut Vec<egui::Response>) {
    check(ui, &mut w.density, tl!("Face size by region"));
    ui.add_enabled_ui(w.density, |ui| {
        ui.horizontal(|ui| {
            for (source, name) in [(DensitySource::Mask, tl!("Density from the sculpt mask")), (DensitySource::VertexColor, tl!("Density from vertex colours"))]
            {
                let r = ui.radio_value(&mut w.density_source, source, name.clone());
                set_name(ui, &r, name);
            }
        });
        egui::Grid::new("quad-remesh-density").num_columns(2).show(ui, |ui| {
            ui.label(tl!("Density strength"));
            let r = ui.add(egui::DragValue::new(&mut w.density_strength).speed(0.01).range(0.0..=1.0).max_decimals(2));
            set_name(ui, &r, tl!("Density strength"));
            fields.push(r);
            ui.end_row();
            ui.label(tl!("Density range"));
            let r = ui.add(egui::DragValue::new(&mut w.density_range).speed(0.01).range(1.0..=MAX_DENSITY_RANGE).max_decimals(2).suffix("×"));
            set_name(ui, &r, tl!("Density range"));
            fields.push(r);
            ui.end_row();
        });
        check(ui, &mut w.density_invert, tl!("Invert density"));
        ui.label(
            RichText::new(tl!("Masked or light regions get smaller faces; the range is the largest size change either way.")).color(theme::text_dim()).small(),
        );
    });
}

/// The spline objects to follow, one check box each.
fn splines_ui(ui: &mut egui::Ui, w: &mut Dialog) {
    ui.label(tl!("Follow splines"));
    if w.splines.is_empty() {
        ui.label(RichText::new(tl!("No spline objects in the scene")).color(theme::text_dim()).small());
        return;
    }
    egui::ScrollArea::vertical().id_salt("quad-remesh-splines").max_height(120.0).show(ui, |ui| {
        for s in &mut w.splines {
            check(ui, &mut s.follow, crate::tlf!("Follow {name}", name = s.name));
        }
    });
}

/// The Quad Remesh window (drawn every frame while it is open).
pub fn window(app: &mut ModelApp, ctx: &egui::Context) {
    let Some(mut w) = app.quad_remesh.take() else { return };
    if poll(app, &mut w, ctx) {
        return;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if w.busy() {
            w.stop();
            app.status = tl!("Stopping the quad remesh…");
            app.quad_remesh = Some(w);
        } else {
            app.status = tl!("Quad Remesh closed");
        }
        return;
    }
    let busy = w.busy();
    let (mut go, mut cancel, mut stop) = (false, false, false);
    egui::Window::new(tl!("Quad Remesh")).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_TOP, [-12.0, 60.0]).show(ctx, |ui| {
        ui.label(tl!("Rebuilds the surface as a new object of quads that follow its shape."));
        let mut fields = Vec::new();
        ui.add_enabled_ui(!busy, |ui| {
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
            ui.separator();
            density_ui(ui, &mut w, &mut fields);
            ui.separator();
            splines_ui(ui, &mut w);
        });
        if w.focus_pending
            && let Some(first) = fields.first()
        {
            first.request_focus();
            w.focus_pending = false;
        }
        if let Some(fraction) = w.progress() {
            let bar = ui.add(egui::ProgressBar::new(fraction).show_percentage());
            let text = crate::tlf!("Quad Remesh progress: {percent}%", percent = format!("{:.0}", fraction * 100.0));
            bar.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, text.clone()));
            ui.ctx().accesskit_node_builder(bar.id, |n| n.set_numeric_value(f64::from(fraction * 100.0)));
        }
        ui.horizontal(|ui| {
            let r = ui.add_enabled(!busy, egui::Button::new(tl!("Remesh")));
            set_name(ui, &r, tl!("Remesh"));
            go |= r.clicked();
            if busy {
                let r = ui.button(tl!("Stop"));
                set_name(ui, &r, tl!("Stop"));
                stop |= r.clicked();
            } else {
                cancel |= ui.button(tl!("Cancel")).clicked();
            }
        });
        let typed = fields.iter().any(|r| r.lost_focus());
        let nothing_focused = ui.ctx().memory(|m| m.focused()).is_none();
        go |= !busy && ui.input(|i| i.key_pressed(egui::Key::Enter) && (i.modifiers.shift || (nothing_focused && !typed)));
    });
    if cancel {
        app.status = tl!("Quad Remesh closed");
        return;
    }
    if stop {
        w.stop();
        app.status = tl!("Stopping the quad remesh…");
    }
    if go && !w.busy() && start(app, &mut w, ctx) {
        return;
    }
    app.quad_remesh = Some(w);
}
